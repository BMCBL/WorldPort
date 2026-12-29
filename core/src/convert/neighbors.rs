//! Neighbour-dependent Java block states.
//!
//! Bedrock stores far less about a block's surroundings than Java does. A fence,
//! a glass pane or a set of iron bars carries no connection properties at all
//! there - the client derives them - stairs keep a direction but not Java's
//! `shape`, and a chest keeps a facing but not `type`. A per-block mapping
//! therefore cannot reproduce them: they have to be recomputed from the blocks
//! around each position.
//!
//! This module works on one section at a time. That covers every horizontal
//! neighbour, because a section is a full 16x16 footprint; the only positions it
//! cannot answer are the ones whose neighbour lies in the adjacent chunk. Those
//! keep the plain default rather than a guess.
//!
//! Only connections between blocks of the same family are derived here. Java also
//! connects a fence or a pane to any sturdy face, which needs a full-cube table
//! this crate does not carry yet; approximating it would attach fences to signs
//! and torches, which is worse than leaving them unattached.

use std::collections::BTreeMap;

use bedrock_nbt::NbtTag;
use indexmap::IndexMap;

use crate::nbt::NbtExt;

/// One section's block grid: the Java palette plus one index per cell.
pub struct SectionGrid<'a> {
    /// Palette entries; index 0 is air.
    pub palette: &'a mut Vec<NbtTag>,
    /// Indexed as `(local_y << 8) | (z << 4) | x`, matching the writer.
    pub indices: &'a mut [u16],
}

/// What a position holds, as far as connection rules care.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Class {
    Air,
    Fence,
    FenceGate,
    Pane,
    Wall,
    Stairs,
    Chest,
    Other,
}

impl Class {
    fn of(name: &str) -> Self {
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        if matches!(short, "air" | "cave_air" | "void_air") {
            return Self::Air;
        }
        if short.ends_with("_fence") {
            return Self::Fence;
        }
        if short.ends_with("_fence_gate") {
            return Self::FenceGate;
        }
        if short.ends_with("_wall") {
            return Self::Wall;
        }
        if short.ends_with("_stairs") {
            return Self::Stairs;
        }
        if short == "glass_pane"
            || short.ends_with("_glass_pane")
            || short == "iron_bars"
            || short.ends_with("_bars")
        {
            return Self::Pane;
        }
        if matches!(short, "chest" | "trapped_chest") {
            return Self::Chest;
        }
        Self::Other
    }

    fn accepts_fence(self) -> bool {
        matches!(self, Self::Fence | Self::FenceGate)
    }

    fn accepts_pane(self) -> bool {
        matches!(self, Self::Pane)
    }

    fn accepts_wall(self) -> bool {
        matches!(self, Self::Wall)
    }
}

/// Horizontal directions with the property name each one drives.
const DIRECTIONS: [(isize, isize, &str); 4] = [
    (0, -1, "north"),
    (1, 0, "east"),
    (0, 1, "south"),
    (-1, 0, "west"),
];

/// A palette entry reduced to what the rules need.
#[derive(Clone, Copy)]
struct Cell {
    class: Class,
    facing: Option<&'static str>,
    half: Option<bool>, // true=top; false=bottom
}

/// Rewrites neighbour-dependent states in one section.
///
/// Returns the number of cells whose state changed, so the caller can tell
/// whether the pass did anything at all.
pub fn apply(grid: SectionGrid<'_>) -> usize {
    apply_with_stairs(grid, false)
}

/// Old Bedrock palettes omit corner state; only those sections need inference.
pub(crate) fn apply_with_stairs(grid: SectionGrid<'_>, derive_stairs: bool) -> usize {
    let SectionGrid { palette, indices } = grid;
    if palette.len() <= 1 {
        return 0;
    }
    let resolved: Vec<Cell> = palette
        .iter()
        .map(|entry| {
            let name = entry.get_str("Name").unwrap_or("minecraft:air");
            Cell {
                class: Class::of(name),
                facing: entry
                    .get("Properties")
                    .and_then(|properties| properties.get_str("facing"))
                    .and_then(intern_facing),
                half: entry
                    .get("Properties")
                    .and_then(|p| p.get_str("half"))
                    .and_then(|half| match half {
                        "top" => Some(true),
                        "bottom" => Some(false),
                        _ => None,
                    }),
            }
        })
        .collect();
    // Nothing to do when the section holds none of the affected families.
    if !resolved.iter().any(|cell| {
        matches!(cell.class, Class::Fence | Class::Pane)
            || (derive_stairs && cell.class == Class::Stairs)
    }) {
        return 0;
    }

    // Read every position against the *original* grid, then apply: appending a
    // derived palette entry while the scan is running would make a neighbour that
    // already got its own entry look like "no block", so a row of fences would be
    // derived correctly at one end and disconnected at the other.
    //
    // Reading the original state is also what the rules want: the only properties
    // consulted are a block's class and its facing, neither of which this pass
    // changes.
    let grid_view = Grid {
        indices,
        resolved: &resolved,
    };
    let mut updates: Vec<(usize, NbtTag)> = Vec::new();
    for x in 0..16_usize {
        for z in 0..16_usize {
            for y in 0..16_usize {
                let slot = (y << 8) | (z << 4) | x;
                let index = usize::from(indices[slot]);
                let Some(cell) = resolved.get(index).copied() else {
                    continue;
                };
                let Some(derived) = derive(cell.class, x, z, y, &grid_view, derive_stairs) else {
                    continue;
                };
                if derived.is_empty() {
                    continue;
                }
                // Clone the block's own state and overwrite only the derived
                // properties: everything else (half, waterlogged, its facing)
                // must survive untouched.
                let Some(mut entry) = palette
                    .get(index)
                    .and_then(|entry| entry.as_compound())
                    .cloned()
                else {
                    continue;
                };
                let mut properties = match entry.shift_remove("Properties") {
                    Some(NbtTag::Compound(properties)) => properties,
                    _ => IndexMap::new(),
                };
                for (key, value) in derived {
                    properties.insert(key, value);
                }
                entry.insert("Properties".to_string(), NbtTag::Compound(properties));
                updates.push((slot, NbtTag::Compound(entry)));
            }
        }
    }

    let mut changed = 0_usize;
    for (slot, wanted) in updates {
        let Some(slot_index) = find_or_insert(palette, &wanted) else {
            continue;
        };
        if indices[slot] != slot_index {
            indices[slot] = slot_index;
            changed += 1;
        }
    }
    changed
}

struct Grid<'a> {
    indices: &'a [u16],
    resolved: &'a [Cell],
}

impl Grid<'_> {
    fn cell(&self, x: isize, z: isize, y: usize) -> Option<Cell> {
        if !(0..16).contains(&x) || !(0..16).contains(&z) || y >= 16 {
            return None;
        }
        let slot = (y << 8) | ((z as usize) << 4) | x as usize;
        let index = usize::from(*self.indices.get(slot)?);
        self.resolved.get(index).copied()
    }

    fn stair_facing(&self, x: isize, z: isize, y: usize, half: bool) -> Option<&'static str> {
        let cell = self.cell(x, z, y)?;
        if cell.class == Class::Stairs && cell.half == Some(half) {
            cell.facing
        } else {
            None
        }
    }
}

/// Properties a block should have, or `None` when it is not neighbour-dependent
/// or a neighbour lies outside the section.
fn derive(
    class: Class,
    x: usize,
    z: usize,
    y: usize,
    grid: &Grid<'_>,
    derive_stairs: bool,
) -> Option<BTreeMap<String, NbtTag>> {
    // `None` means the neighbour is outside this section: that side keeps the
    // state the plain mapping produced, so an interior block is still corrected
    // instead of the whole ring being skipped.
    let connects = |dx: isize, dz: isize, want: fn(Class) -> bool| -> Option<bool> {
        let nx = x as isize + dx;
        let nz = z as isize + dz;
        if !(0..16).contains(&nx) || !(0..16).contains(&nz) {
            return None;
        }
        Some(grid.cell(nx, nz, y).is_some_and(|cell| want(cell.class)))
    };

    let mut properties = BTreeMap::new();
    match class {
        Class::Fence => {
            for (dx, dz, key) in DIRECTIONS {
                if let Some(joins) = connects(dx, dz, Class::accepts_fence) {
                    properties.insert(key.to_string(), bool_tag(joins));
                }
            }
        }
        Class::Pane => {
            for (dx, dz, key) in DIRECTIONS {
                if let Some(joins) = connects(dx, dz, Class::accepts_pane) {
                    properties.insert(key.to_string(), bool_tag(joins));
                }
            }
        }
        Class::Stairs => {
            if !derive_stairs {
                return None;
            }
            let cell = grid.cell(x as isize, z as isize, y)?;
            if let Some(shape) = stair_shape(cell.facing?, cell.half?, x, z, y, grid) {
                properties.insert("shape".to_string(), NbtTag::String(shape.to_string()));
            }
        }
        // Chest topology comes from their pair coordinates in block entities.
        Class::Chest => return None,
        // Walls keep their own connections: Bedrock stores them, so re-deriving
        // them from adjacency would overwrite `tall` with `low` and lose data.
        Class::Air | Class::Other | Class::FenceGate | Class::Wall => return None,
    }
    Some(properties)
}

/// Java stair corner shape: check equal halves, perpendicular facing, and
/// the side cell relative to the CURRENT stair (not a diagonal relative to
/// the neighboring stair). This is the vanilla connection predicate.
fn stair_shape(
    facing: &'static str,
    half: bool,
    x: usize,
    z: usize,
    y: usize,
    grid: &Grid<'_>,
) -> Option<&'static str> {
    let (x, z) = (x as isize, z as isize);
    // A chunk edge cannot answer the predicate without its neighboring chunk.
    if x == 0 || z == 0 || x == 15 || z == 15 {
        return None;
    }
    let (dx, dz) = offset_of(facing);
    if let Some(front) = grid.stair_facing(x + dx, z + dz, y, half) {
        // Outer corner: block on the opposite side of the perpendicular
        // neighbor's facing prevents forming a corner when it's our clone.
        let (fx, fz) = offset_of(front);
        if axis_of(front) != axis_of(facing)
            && grid.stair_facing(x - fx, z - fz, y, half) != Some(facing)
        {
            return Some(if front == counter_clockwise(facing) {
                "outer_left"
            } else {
                "outer_right"
            });
        }
    }
    if let Some(back) = grid.stair_facing(x - dx, z - dz, y, half) {
        let (bx, bz) = offset_of(back);
        if axis_of(back) != axis_of(facing)
            && grid.stair_facing(x + bx, z + bz, y, half) != Some(facing)
        {
            return Some(if back == counter_clockwise(facing) {
                "inner_left"
            } else {
                "inner_right"
            });
        }
    }
    Some("straight")
}

/// Corrections whose data is stored in Bedrock block entities rather than the palette.
/// Read the source coordinates, not mere proximity: rows of independent chests
/// and pairs across chunk boundaries are common in storage systems.
pub(crate) fn apply_block_entity_states(
    grid: SectionGrid<'_>,
    chunk_x: i32,
    chunk_z: i32,
    section_y: i8,
    entities: &[NbtTag],
) -> usize {
    let SectionGrid { palette, indices } = grid;
    type Pos = (i32, i32, i32);
    let position = |entity: &NbtTag| -> Option<Pos> {
        Some((
            i32::try_from(entity.get_int("x")?).ok()?,
            i32::try_from(entity.get_int("y")?).ok()?,
            i32::try_from(entity.get_int("z")?).ok()?,
        ))
    };
    let index_of = |(x, y, z): Pos| -> Option<usize> {
        if x.div_euclid(16) != chunk_x
            || z.div_euclid(16) != chunk_z
            || y.div_euclid(16) != i32::from(section_y)
        {
            return None;
        }
        Some(
            ((y.rem_euclid(16) as usize) << 8)
                | ((z.rem_euclid(16) as usize) << 4)
                | x.rem_euclid(16) as usize,
        )
    };
    let pair = |entity: &NbtTag, y: i32| -> Option<Pos> {
        Some((
            i32::try_from(entity.get_int("pairx")?).ok()?,
            y,
            i32::try_from(entity.get_int("pairz")?).ok()?,
        ))
    };
    let colors = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "light_gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ];
    let mut metadata = BTreeMap::new();
    for entity in entities {
        let Some(pos) = position(entity) else {
            continue;
        };
        if index_of(pos).is_none() {
            continue;
        }
        match entity.get_str("id") {
            Some(
                "Bed" | "minecraft:Bed" | "minecraft:bed" | "Chest" | "minecraft:Chest"
                | "minecraft:chest" | "TrappedChest" | "PistonArm",
            ) => {
                metadata.insert(pos, entity);
            }
            _ => {}
        }
    }
    if metadata.is_empty() {
        return 0;
    }
    let current =
        |pos: Pos| -> Option<&NbtTag> { palette.get(usize::from(*indices.get(index_of(pos)?)?)) };
    let mut updates = BTreeMap::new();
    for (&pos, entity) in &metadata {
        let Some(slot) = index_of(pos) else { continue };
        let Some(state) = current(pos) else { continue };
        let name = state.get_str("Name").unwrap_or("");
        let Some(props) = state.get("Properties") else {
            continue;
        };
        if matches!(name, "minecraft:piston" | "minecraft:sticky_piston")
            && entity.get_str("id") == Some("PistonArm")
        {
            let Some(state_value) = entity.get_int("State") else {
                continue;
            };
            let extended = match state_value {
                0 => false,
                2 => true,
                1 | 3 => entity
                    .get_int("NewState")
                    .map_or(state_value == 1, |s| s == 2),
                _ => continue,
            };
            let mut wanted = state.clone();
            if let Some(p) = wanted.get_mut("Properties") {
                p.set("extended", bool_tag(extended));
                updates.insert(slot, wanted);
            }
            continue;
        }
        let Some(facing) = props.get_str("facing").and_then(intern_facing) else {
            continue;
        };
        if name.ends_with("_bed")
            && matches!(
                entity.get_str("id"),
                Some("Bed" | "minecraft:Bed" | "minecraft:bed")
            )
        {
            let Some(color) = entity
                .get_int("color")
                .and_then(|v| usize::try_from(v).ok())
                .and_then(|v| colors.get(v))
            else {
                continue;
            };
            let mut wanted = state.clone();
            wanted.set("Name", NbtTag::String(format!("minecraft:{color}_bed")));
            updates.insert(slot, wanted.clone());
            // Some historical worlds only retain color on one half. Propagate
            // it to the exact opposite part when the other half has no color.
            let part = props.get_str("part");
            let (dx, dz) = offset_of(facing);
            let sign = match part {
                Some("foot") => 1,
                Some("head") => -1,
                _ => continue,
            };
            let other = (pos.0 + dx as i32 * sign, pos.1, pos.2 + dz as i32 * sign);
            if metadata
                .get(&other)
                .is_some_and(|e| e.get_int("color").is_some())
            {
                continue;
            }
            if let Some(other_state) = current(other)
                && other_state
                    .get_str("Name")
                    .is_some_and(|n| n.ends_with("_bed"))
                && other_state.get("Properties").is_some_and(|p| {
                    p.get_str("facing") == Some(facing) && p.get_str("part") != part
                })
                && let Some(other_slot) = index_of(other)
            {
                let mut wanted = other_state.clone();
                wanted.set("Name", NbtTag::String(format!("minecraft:{color}_bed")));
                updates.insert(other_slot, wanted);
            }
        } else if matches!(name, "minecraft:chest" | "minecraft:trapped_chest") {
            let Some(other) = pair(entity, pos.1) else {
                continue;
            };
            let (lx, lz) = offset_of(clockwise(facing));
            let (rx, rz) = offset_of(counter_clockwise(facing));
            let (side, other_side) = if (other.0 - pos.0, other.2 - pos.2) == (lx as i32, lz as i32)
            {
                ("left", "right")
            } else if (other.0 - pos.0, other.2 - pos.2) == (rx as i32, rz as i32) {
                ("right", "left")
            } else {
                continue;
            };
            // When the partner is in this section, verify its facing and exact
            // chest family, and reject conflicting explicit pair coordinates.
            if let Some(other_slot) = index_of(other) {
                let Some(other_state) = current(other) else {
                    continue;
                };
                if other_state.get_str("Name") != Some(name)
                    || other_state
                        .get("Properties")
                        .and_then(|p| p.get_str("facing"))
                        != Some(facing)
                    || metadata
                        .get(&other)
                        .and_then(|e| pair(e, pos.1))
                        .is_some_and(|p| p != pos)
                {
                    continue;
                }
                let mut wanted = other_state.clone();
                if let Some(p) = wanted.get_mut("Properties") {
                    p.set("type", NbtTag::String(other_side.to_string()));
                    updates.insert(other_slot, wanted);
                }
            }
            let mut wanted = state.clone();
            if let Some(p) = wanted.get_mut("Properties") {
                p.set("type", NbtTag::String(side.to_string()));
                updates.insert(slot, wanted);
            }
        }
    }
    let mut changed = 0;
    for (slot, wanted) in updates {
        if palette.get(usize::from(indices[slot])) == Some(&wanted) {
            continue;
        }
        if let Some(index) = find_or_insert(palette, &wanted) {
            indices[slot] = index;
            changed += 1;
        }
    }
    changed
}

/// Verify the special collision-head facing against the actual attached base
/// where both positions lie in the section. This also resolves historical
/// vertical head encodings that disagree with the current schema.
pub(crate) fn reconcile_piston_heads(
    grid: SectionGrid<'_>,
    chunk_x: i32,
    chunk_z: i32,
    section_y: i8,
    entities: &[NbtTag],
) -> usize {
    let SectionGrid { palette, indices } = grid;
    if !palette
        .iter()
        .any(|entry| entry.get_str("Name") == Some("minecraft:piston_head"))
    {
        return 0;
    }
    let directions = [
        ("north", 0, 0, -1),
        ("south", 0, 0, 1),
        ("east", 1, 0, 0),
        ("west", -1, 0, 0),
        ("up", 0, 1, 0),
        ("down", 0, -1, 0),
    ];
    let read = |x: isize, y: isize, z: isize| -> Option<&NbtTag> {
        if !(0..16).contains(&x) || !(0..16).contains(&y) || !(0..16).contains(&z) {
            return None;
        }
        palette.get(usize::from(
            *indices.get(((y as usize) << 8) | ((z as usize) << 4) | x as usize)?,
        ))
    };
    let mut replacements = Vec::new();
    let retracted: std::collections::BTreeSet<_> = entities
        .iter()
        .filter(|entity| {
            entity.get_str("id") == Some("PistonArm")
                && matches!(entity.get_int("State"), Some(3))
                && entity.get_int("NewState").unwrap_or(0) == 0
        })
        .filter_map(|entity| {
            Some((
                entity.get_int("x")?,
                entity.get_int("y")?,
                entity.get_int("z")?,
            ))
        })
        .collect();
    for slot in 0..indices.len() {
        let Some(head) = palette.get(usize::from(indices[slot])) else {
            continue;
        };
        if head.get_str("Name") != Some("minecraft:piston_head") {
            continue;
        }
        let (x, y, z) = (
            (slot & 15) as isize,
            (slot >> 8) as isize,
            ((slot >> 4) & 15) as isize,
        );
        let candidates: Vec<_> = directions
            .iter()
            .filter_map(|&(facing, dx, dy, dz)| {
                let base = read(x - dx, y - dy, z - dz)?;
                let typ = match base.get_str("Name")? {
                    "minecraft:piston" => "normal",
                    "minecraft:sticky_piston" => "sticky",
                    _ => return None,
                };
                let p = base.get("Properties")?;
                (p.get_str("facing") == Some(facing) && p.get_str("extended") == Some("true"))
                    .then_some((facing, typ))
            })
            .collect();
        if candidates.is_empty() {
            let retracting = directions.iter().any(|&(facing, dx, dy, dz)| {
                let (bx, by, bz) = (x - dx, y - dy, z - dz);
                let world = (
                    i64::from(chunk_x) * 16 + bx as i64,
                    i64::from(section_y) * 16 + by as i64,
                    i64::from(chunk_z) * 16 + bz as i64,
                );
                retracted.contains(&world)
                    && read(bx, by, bz).is_some_and(|base| {
                        matches!(
                            base.get_str("Name"),
                            Some("minecraft:piston" | "minecraft:sticky_piston")
                        ) && base.get("Properties").and_then(|p| p.get_str("facing"))
                            == Some(facing)
                    })
            });
            if retracting {
                replacements.push((slot, palette[0].clone()));
            }
        }
        if let [(facing, typ)] = candidates.as_slice() {
            let mut wanted = head.clone();
            if let Some(p) = wanted.get_mut("Properties") {
                p.set("facing", NbtTag::String((*facing).to_string()));
                p.set("type", NbtTag::String((*typ).to_string()));
                if &wanted != head {
                    replacements.push((slot, wanted));
                }
            }
        }
    }
    let mut changed = 0;
    for (slot, wanted) in replacements {
        if let Some(index) = find_or_insert(palette, &wanted) {
            indices[slot] = index;
            changed += 1;
        }
    }
    changed
}

/// Structural payload the Java palette carries but Bedrock block states lack.
/// Keep this independent from inventory/contents so omitting payloads does not
/// change the shape or color of the converted world.
#[derive(Clone, Copy)]
pub(super) enum JavaBlockMetadata {
    Bed(u8),
    Piston {
        extended: bool,
        sticky: bool,
    },
    Chest {
        pair: Option<(isize, isize)>,
        lead: bool,
    },
}

pub(super) fn java_block_metadata(
    name: &str,
    props: &BTreeMap<String, String>,
) -> Option<JavaBlockMetadata> {
    let short = name.strip_prefix("minecraft:")?;
    if let Some(color) = short.strip_suffix("_bed") {
        let colors = [
            "white",
            "orange",
            "magenta",
            "light_blue",
            "yellow",
            "lime",
            "pink",
            "gray",
            "light_gray",
            "cyan",
            "purple",
            "blue",
            "brown",
            "green",
            "red",
            "black",
        ];
        return colors
            .iter()
            .position(|c| *c == color)
            .map(|i| JavaBlockMetadata::Bed(i as u8));
    }
    if matches!(short, "piston" | "sticky_piston") {
        return Some(JavaBlockMetadata::Piston {
            extended: props.get("extended").is_some_and(|v| v == "true"),
            sticky: short == "sticky_piston",
        });
    }
    if matches!(short, "chest" | "trapped_chest") {
        let facing = props.get("facing").and_then(|v| intern_facing(v))?;
        let typ = props.get("type").map(String::as_str).unwrap_or("single");
        let pair = match typ {
            "left" => Some(offset_of(clockwise(facing))),
            "right" => Some(offset_of(counter_clockwise(facing))),
            _ => None,
        };
        return Some(JavaBlockMetadata::Chest {
            pair,
            lead: typ == "right",
        });
    }
    None
}

pub(super) fn write_java_block_metadata(
    metadata: JavaBlockMetadata,
    x: i32,
    y: i32,
    z: i32,
    existing: Option<&mut NbtTag>,
) -> Option<NbtTag> {
    let id = match metadata {
        JavaBlockMetadata::Bed(_) => "Bed",
        JavaBlockMetadata::Piston { .. } => "PistonArm",
        JavaBlockMetadata::Chest { .. } => "Chest",
    };
    let mut created = crate::nbt::compound([
        ("id", NbtTag::String(id.to_string())),
        ("x", NbtTag::Int(x)),
        ("y", NbtTag::Int(y)),
        ("z", NbtTag::Int(z)),
        ("isMovable", NbtTag::Byte(1)),
    ]);
    let generated = existing.is_none();
    let tag = match existing {
        Some(tag) => tag,
        None => &mut created,
    };
    // For a trapped chest Bedrock uses Chest, with the distinction on the block.
    tag.set("id", NbtTag::String(id.to_string()));
    match metadata {
        JavaBlockMetadata::Bed(color) => {
            tag.set("color", NbtTag::Byte(color as i8));
        }
        JavaBlockMetadata::Piston { extended, sticky } => {
            let state = if extended { 2 } else { 0 };
            let progress = if extended { 1.0 } else { 0.0 };
            tag.set("State", NbtTag::Byte(state));
            tag.set("NewState", NbtTag::Byte(state));
            tag.set("Sticky", NbtTag::Byte(i8::from(sticky)));
            tag.set("Progress", NbtTag::Float(progress));
            tag.set("LastProgress", NbtTag::Float(progress));
        }
        JavaBlockMetadata::Chest { pair, lead } => {
            for key in ["pairx", "pairz", "pairlead"] {
                tag.remove(key);
            }
            if let Some((dx, dz)) = pair {
                tag.set("pairx", NbtTag::Int(x + dx as i32));
                tag.set("pairz", NbtTag::Int(z + dz as i32));
                tag.set("pairlead", NbtTag::Byte(i8::from(lead)));
            }
        }
    }
    generated.then_some(created)
}

fn clockwise(facing: &'static str) -> &'static str {
    match facing {
        "north" => "east",
        "east" => "south",
        "south" => "west",
        _ => "north",
    }
}

/// Finds an identical palette entry, or appends this one.
fn find_or_insert(palette: &mut Vec<NbtTag>, wanted: &NbtTag) -> Option<u16> {
    if let Some(index) = palette.iter().position(|entry| entry == wanted) {
        return u16::try_from(index).ok();
    }
    let index = u16::try_from(palette.len()).ok()?;
    palette.push(wanted.clone());
    Some(index)
}

fn bool_tag(value: bool) -> NbtTag {
    NbtTag::String((if value { "true" } else { "false" }).to_string())
}

fn intern_facing(value: &str) -> Option<&'static str> {
    Some(match value {
        "north" => "north",
        "east" => "east",
        "south" => "south",
        "west" => "west",
        _ => return None,
    })
}

fn offset_of(facing: &'static str) -> (isize, isize) {
    match facing {
        "north" => (0, -1),
        "south" => (0, 1),
        "east" => (1, 0),
        _ => (-1, 0),
    }
}

fn axis_of(facing: &'static str) -> &'static str {
    if facing == "east" || facing == "west" {
        "x"
    } else {
        "z"
    }
}

fn counter_clockwise(facing: &'static str) -> &'static str {
    match facing {
        "north" => "west",
        "west" => "south",
        "south" => "east",
        _ => "north",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nbt::{compound, tag_string};

    /// Builds a grid from `(cell, block name, extra properties)` placements.
    fn grid(blocks: &[(usize, &str, &[(&str, &str)])]) -> (Vec<NbtTag>, Vec<u16>) {
        let mut palette = vec![compound([("Name", tag_string("minecraft:air"))])];
        let mut indices = vec![0_u16; 4096];
        for (cell, name, properties) in blocks {
            let mut entry: Vec<(String, NbtTag)> = vec![("Name".to_string(), tag_string(*name))];
            if !properties.is_empty() {
                entry.push((
                    "Properties".to_string(),
                    NbtTag::Compound(
                        properties
                            .iter()
                            .map(|(key, value)| ((*key).to_string(), tag_string(*value)))
                            .collect(),
                    ),
                ));
            }
            let tag = NbtTag::Compound(entry.into_iter().collect());
            let index = match palette.iter().position(|existing| *existing == tag) {
                Some(index) => index,
                None => {
                    palette.push(tag);
                    palette.len() - 1
                }
            };
            indices[*cell] = u16::try_from(index).expect("palette fits");
        }
        (palette, indices)
    }

    /// Cell index in the same order the writer uses.
    const fn cell(x: usize, z: usize) -> usize {
        (z << 4) | x
    }

    fn property_at(palette: &[NbtTag], indices: &[u16], cell: usize, key: &str) -> Option<String> {
        palette[usize::from(indices[cell])]
            .get("Properties")
            .and_then(|properties| properties.get_str(key))
            .map(str::to_owned)
    }

    #[test]
    fn a_fence_line_connects_only_along_the_line() {
        let (mut palette, mut indices) = grid(&[
            (cell(4, 4), "minecraft:oak_fence", &[]),
            (cell(5, 4), "minecraft:oak_fence", &[]),
            (cell(6, 4), "minecraft:oak_fence", &[]),
        ]);
        apply(SectionGrid {
            palette: &mut palette,
            indices: &mut indices,
        });
        let middle = cell(5, 4);
        assert_eq!(
            property_at(&palette, &indices, middle, "east").as_deref(),
            Some("true")
        );
        assert_eq!(
            property_at(&palette, &indices, middle, "west").as_deref(),
            Some("true")
        );
        assert_eq!(
            property_at(&palette, &indices, middle, "north").as_deref(),
            Some("false")
        );
        assert_eq!(
            property_at(&palette, &indices, middle, "south").as_deref(),
            Some("false")
        );
        let end = cell(4, 4);
        assert_eq!(
            property_at(&palette, &indices, end, "east").as_deref(),
            Some("true")
        );
        assert_eq!(
            property_at(&palette, &indices, end, "west").as_deref(),
            Some("false")
        );
    }

    #[test]
    fn a_fence_connects_to_a_gate_but_not_to_stone() {
        let (mut palette, mut indices) = grid(&[
            (cell(4, 4), "minecraft:oak_fence", &[]),
            (cell(5, 4), "minecraft:oak_fence_gate", &[]),
            (cell(3, 4), "minecraft:stone", &[]),
        ]);
        apply(SectionGrid {
            palette: &mut palette,
            indices: &mut indices,
        });
        let fence = cell(4, 4);
        assert_eq!(
            property_at(&palette, &indices, fence, "east").as_deref(),
            Some("true")
        );
        // Java would attach the fence to stone, but that needs a full-cube
        // table; until then the connection must stay off rather than be guessed.
        assert_eq!(
            property_at(&palette, &indices, fence, "west").as_deref(),
            Some("false")
        );
    }

    #[test]
    fn panes_do_not_connect_to_fences() {
        let (mut palette, mut indices) = grid(&[
            (cell(4, 4), "minecraft:glass_pane", &[]),
            (cell(5, 4), "minecraft:oak_fence", &[]),
            (cell(3, 4), "minecraft:iron_bars", &[]),
        ]);
        apply(SectionGrid {
            palette: &mut palette,
            indices: &mut indices,
        });
        let pane = cell(4, 4);
        assert_eq!(
            property_at(&palette, &indices, pane, "east").as_deref(),
            Some("false")
        );
        assert_eq!(
            property_at(&palette, &indices, pane, "west").as_deref(),
            Some("true")
        );
    }

    #[test]
    fn walls_keep_their_own_connections_instead_of_being_re_derived() {
        // Bedrock stores wall connections accurately and the mapper translates
        // them. Recomputing them from adjacency would overwrite a `tall`
        // connection to a stone wall with `none`, so the pass must leave walls
        // completely untouched even when two of them touch.
        let (mut palette, mut indices) = grid(&[
            (
                cell(4, 4),
                "minecraft:cobblestone_wall",
                &[
                    ("north", "tall"),
                    ("east", "low"),
                    ("south", "none"),
                    ("west", "none"),
                    ("up", "true"),
                ],
            ),
            (cell(5, 4), "minecraft:mossy_cobblestone_wall", &[]),
        ]);
        let before = palette.clone();
        let changed = apply(SectionGrid {
            palette: &mut palette,
            indices: &mut indices,
        });
        assert_eq!(changed, 0);
        assert_eq!(palette, before);
    }

    #[test]
    fn explicit_stairs_corner_is_preserved_and_legacy_inference_respects_half() {
        let (mut palette, mut indices) = grid(&[
            (
                cell(5, 5),
                "minecraft:oak_stairs",
                &[
                    ("facing", "north"),
                    ("half", "bottom"),
                    ("shape", "straight"),
                ],
            ),
            (
                cell(5, 4),
                "minecraft:oak_stairs",
                &[
                    ("facing", "west"),
                    ("half", "bottom"),
                    ("shape", "straight"),
                ],
            ),
            (
                cell(8, 5),
                "minecraft:oak_stairs",
                &[
                    ("facing", "north"),
                    ("half", "bottom"),
                    ("shape", "straight"),
                ],
            ),
            (
                cell(8, 4),
                "minecraft:oak_stairs",
                &[("facing", "west"), ("half", "top"), ("shape", "straight")],
            ),
            (
                cell(10, 5),
                "minecraft:oak_stairs",
                &[
                    ("facing", "north"),
                    ("half", "bottom"),
                    ("shape", "inner_right"),
                ],
            ),
        ]);
        let before = palette.clone();
        let changed = apply(SectionGrid {
            palette: &mut palette,
            indices: &mut indices,
        });
        assert_eq!(changed, 0);
        assert_eq!(palette, before);
        apply_with_stairs(
            SectionGrid {
                palette: &mut palette,
                indices: &mut indices,
            },
            true,
        );
        assert_eq!(
            property_at(&palette, &indices, cell(5, 5), "shape").as_deref(),
            Some("outer_left")
        );
        assert_eq!(
            property_at(&palette, &indices, cell(8, 5), "shape").as_deref(),
            Some("straight")
        );
    }

    #[test]
    fn chest_pairs_use_exact_coordinates_not_adjacency() {
        let (mut palette, mut indices) = grid(&[
            (
                cell(5, 1),
                "minecraft:chest",
                &[("facing", "north"), ("type", "single")],
            ),
            (
                cell(6, 1),
                "minecraft:chest",
                &[("facing", "north"), ("type", "single")],
            ),
            (
                cell(7, 1),
                "minecraft:chest",
                &[("facing", "north"), ("type", "single")],
            ),
        ]);
        apply(SectionGrid {
            palette: &mut palette,
            indices: &mut indices,
        });
        assert_eq!(
            property_at(&palette, &indices, cell(5, 1), "type").as_deref(),
            Some("single")
        );
        let entity = compound([
            ("id", tag_string("Chest")),
            ("x", NbtTag::Int(-11)),
            ("y", NbtTag::Int(0)),
            ("z", NbtTag::Int(1)),
            ("pairx", NbtTag::Int(-10)),
            ("pairz", NbtTag::Int(1)),
        ]);
        apply_block_entity_states(
            SectionGrid {
                palette: &mut palette,
                indices: &mut indices,
            },
            -1,
            0,
            0,
            &[entity],
        );
        assert_eq!(
            property_at(&palette, &indices, cell(5, 1), "type").as_deref(),
            Some("left")
        );
        assert_eq!(
            property_at(&palette, &indices, cell(6, 1), "type").as_deref(),
            Some("right")
        );
        assert_eq!(
            property_at(&palette, &indices, cell(7, 1), "type").as_deref(),
            Some("single")
        );
    }

    #[test]
    fn bed_color_reaches_both_parts_at_negative_coordinates() {
        let (mut palette, mut indices) = grid(&[
            (
                cell(2, 1),
                "minecraft:red_bed",
                &[("facing", "south"), ("part", "foot")],
            ),
            (
                cell(2, 2),
                "minecraft:red_bed",
                &[("facing", "south"), ("part", "head")],
            ),
        ]);
        let entity = compound([
            ("id", tag_string("Bed")),
            ("x", NbtTag::Int(-14)),
            ("y", NbtTag::Int(-16)),
            ("z", NbtTag::Int(-15)),
            ("color", NbtTag::Byte(11)),
        ]);
        let changed = apply_block_entity_states(
            SectionGrid {
                palette: &mut palette,
                indices: &mut indices,
            },
            -1,
            -1,
            -1,
            &[entity],
        );
        assert_eq!(changed, 2);
        for slot in [cell(2, 1), cell(2, 2)] {
            assert_eq!(
                palette[indices[slot] as usize].get_str("Name"),
                Some("minecraft:blue_bed")
            );
        }
    }

    #[test]
    fn java_block_metadata_round_trips_cross_chunk_chest_and_bed() {
        let left_props = BTreeMap::from([
            ("facing".into(), "north".into()),
            ("type".into(), "left".into()),
        ]);
        let right_props = BTreeMap::from([
            ("facing".into(), "north".into()),
            ("type".into(), "right".into()),
        ]);
        let left = write_java_block_metadata(
            java_block_metadata("minecraft:chest", &left_props).unwrap(),
            -1,
            0,
            1,
            None,
        )
        .unwrap();
        let right = write_java_block_metadata(
            java_block_metadata("minecraft:chest", &right_props).unwrap(),
            0,
            0,
            1,
            None,
        )
        .unwrap();
        assert_eq!(left.get_int("pairx"), Some(0));
        assert_eq!(right.get_int("pairx"), Some(-1));
        assert_eq!(right.get_int("pairlead"), Some(1));
        for (chunk, x, entity, side) in [(-1, 15, left, "left"), (0, 0, right, "right")] {
            let (mut pal, mut ind) = grid(&[(
                cell(x, 1),
                "minecraft:chest",
                &[("facing", "north"), ("type", "single")],
            )]);
            apply_block_entity_states(
                SectionGrid {
                    palette: &mut pal,
                    indices: &mut ind,
                },
                chunk,
                0,
                0,
                &[entity],
            );
            assert_eq!(
                property_at(&pal, &ind, cell(x, 1), "type").as_deref(),
                Some(side)
            );
        }
        for (chunk, x, part) in [(-1, 15, "foot"), (0, 0, "head")] {
            let props = BTreeMap::from([
                ("facing".into(), "east".into()),
                ("part".into(), part.into()),
            ]);
            let entity = write_java_block_metadata(
                java_block_metadata("minecraft:blue_bed", &props).unwrap(),
                chunk * 16 + x as i32,
                0,
                2,
                None,
            )
            .unwrap();
            let (mut pal, mut ind) = grid(&[(
                cell(x, 2),
                "minecraft:red_bed",
                &[("facing", "east"), ("part", part)],
            )]);
            apply_block_entity_states(
                SectionGrid {
                    palette: &mut pal,
                    indices: &mut ind,
                },
                chunk,
                0,
                0,
                &[entity],
            );
            assert_eq!(
                pal[ind[cell(x, 2)] as usize].get_str("Name"),
                Some("minecraft:blue_bed")
            );
            assert_eq!(
                property_at(&pal, &ind, cell(x, 2), "part").as_deref(),
                Some(part)
            );
        }
    }

    #[test]
    fn unrelated_blocks_are_left_completely_alone() {
        let (mut palette, mut indices) = grid(&[(cell(1, 1), "minecraft:stone", &[])]);
        let before = palette.clone();
        let changed = apply(SectionGrid {
            palette: &mut palette,
            indices: &mut indices,
        });
        assert_eq!(changed, 0);
        assert_eq!(palette, before);
    }

    #[test]
    fn a_section_of_air_is_skipped_without_touching_the_palette() {
        let mut palette = vec![compound([("Name", tag_string("minecraft:air"))])];
        let mut indices = vec![0_u16; 4096];
        assert_eq!(
            apply(SectionGrid {
                palette: &mut palette,
                indices: &mut indices,
            }),
            0
        );
        assert_eq!(palette.len(), 1);
    }
}
