//! Item stack translation between Java and Bedrock.
//!
//! Java 1.20.5+ stores stacks as `{ id, count, components }`; older worlds use
//! `{ id, Count, tag }`. Bedrock stores `{ Name, Count, Damage?, tag? }`. Both
//! shapes are read, and the translator normalises to one in-memory stack before
//! writing the target shape.

use std::collections::BTreeMap;

use bedrock_nbt::NbtTag;
use indexmap::IndexMap;

use crate::mapping::enchantments::{enchantment_id, enchantment_name};
use crate::mapping::potions::{potion_id, potion_name};
use crate::nbt::{NbtExt, TagValue, compound, empty_compound, tag_list, tag_string};

/// Edition-independent item stack.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemStack {
    /// Full item identifier (`minecraft:stone`).
    pub id: String,
    /// Stack size.
    pub count: i32,
    /// Enchantments as `(Java enchantment id, level)`.
    pub enchantments: Vec<(String, i16)>,
    /// Damage value (`Damage` / `minecraft:damage`).
    pub damage: Option<i32>,
    /// Custom name as plain text.
    pub custom_name: Option<String>,
    /// Lore lines as plain text.
    pub lore: Vec<String>,
    /// Potion type id (`minecraft:healing`).
    pub potion: Option<String>,
    /// Unbreakable flag.
    pub unbreakable: bool,
    /// Remaining Bedrock `tag` payload fields that have no Java component equivalent.
    pub extra: IndexMap<String, NbtTag>,
}

impl ItemStack {
    /// True when this stack represents air and should be omitted.
    #[must_use]
    pub fn is_air(&self) -> bool {
        self.id.is_empty() || self.id == "minecraft:air"
    }
}

/// Java → Bedrock item id aliases that differ between editions.
const ITEM_ALIASES: &[(&str, &str)] = &[
    ("minecraft:cactus_green", "minecraft:green_dye"),
    ("minecraft:dandelion_yellow", "minecraft:yellow_dye"),
    ("minecraft:rose_red", "minecraft:red_dye"),
    ("minecraft:debug_stick", "minecraft:stick"),
    ("minecraft:furnace_minecart", "minecraft:minecart"),
    ("minecraft:glow_item_frame", "minecraft:glow_frame"),
    ("minecraft:item_frame", "minecraft:frame"),
    ("minecraft:knowledge_book", "minecraft:book"),
    ("minecraft:nether_brick", "minecraft:netherbrick"),
    ("minecraft:spectral_arrow", "minecraft:arrow"),
    ("minecraft:tipped_arrow", "minecraft:arrow"),
    ("minecraft:zombified_piglin_spawn_egg", "minecraft:zombie_pigman_spawn_egg"),
    ("minecraft:pottery_shard_archer", "minecraft:archer_pottery_sherd"),
    ("minecraft:pottery_shard_arms_up", "minecraft:arms_up_pottery_sherd"),
    ("minecraft:pottery_shard_blade", "minecraft:blade_pottery_sherd"),
    ("minecraft:pottery_shard_brewer", "minecraft:brewer_pottery_sherd"),
    ("minecraft:pottery_shard_burn", "minecraft:burn_pottery_sherd"),
    ("minecraft:pottery_shard_danger", "minecraft:danger_pottery_sherd"),
    ("minecraft:pottery_shard_explorer", "minecraft:explorer_pottery_sherd"),
    ("minecraft:pottery_shard_friend", "minecraft:friend_pottery_sherd"),
    ("minecraft:pottery_shard_heart", "minecraft:heart_pottery_sherd"),
    ("minecraft:pottery_shard_heartbreak", "minecraft:heartbreak_pottery_sherd"),
    ("minecraft:pottery_shard_howl", "minecraft:howl_pottery_sherd"),
    ("minecraft:pottery_shard_miner", "minecraft:miner_pottery_sherd"),
    ("minecraft:pottery_shard_mourner", "minecraft:mourner_pottery_sherd"),
    ("minecraft:pottery_shard_plenty", "minecraft:plenty_pottery_sherd"),
    ("minecraft:pottery_shard_prize", "minecraft:prize_pottery_sherd"),
    ("minecraft:pottery_shard_sheaf", "minecraft:sheaf_pottery_sherd"),
    ("minecraft:pottery_shard_shelter", "minecraft:shelter_pottery_sherd"),
    ("minecraft:pottery_shard_skull", "minecraft:skull_pottery_sherd"),
    ("minecraft:pottery_shard_snort", "minecraft:snort_pottery_sherd"),
];

/// Java item identifier → Bedrock identifier.
#[must_use]
pub fn item_to_bedrock(java: &str) -> String {
    let full = namespaced(java);
    ITEM_ALIASES
        .iter()
        .find(|(source, _)| *source == full)
        .map_or(full, |(_, target)| (*target).to_string())
}

/// Bedrock item identifier → Java identifier.
#[must_use]
pub fn item_to_java(bedrock: &str) -> String {
    let full = namespaced(bedrock);
    // The inverse of a many-to-one fallback is not an inverse mapping:
    // normal dyes, arrows, books and minecarts must stay their own item.
    let renamed = match full.as_str() {
        "minecraft:rose_red" => "minecraft:red_dye",
        "minecraft:dandelion_yellow" => "minecraft:yellow_dye",
        "minecraft:cactus_green" => "minecraft:green_dye",
        "minecraft:netherbrick" => "minecraft:nether_brick",
        "minecraft:glow_frame" => "minecraft:glow_item_frame",
        "minecraft:frame" => "minecraft:item_frame",
        "minecraft:zombie_pigman_spawn_egg" => "minecraft:zombified_piglin_spawn_egg",
        "minecraft:undyed_shulker_box" => "minecraft:shulker_box",
        "minecraft:stonebrick" => "minecraft:stone_bricks",
        "minecraft:grass" => "minecraft:grass_block",
        "minecraft:snow_layer" => "minecraft:snow",
        "minecraft:yellow_flower" => "minecraft:dandelion",
        "minecraft:hardened_clay" => "minecraft:terracotta",
        "minecraft:waterlily" => "minecraft:lily_pad",
        "minecraft:quartz_ore" => "minecraft:nether_quartz_ore",
        "minecraft:end_bricks" => "minecraft:end_stone_bricks",
        "minecraft:magma" => "minecraft:magma_block",
        "minecraft:slime" => "minecraft:slime_ball",
        "minecraft:melon_block" => "minecraft:melon",
        "minecraft:end_brick_stairs" => "minecraft:end_stone_brick_stairs",
        "minecraft:golden_rail" => "minecraft:powered_rail",
        "minecraft:empty_map" => "minecraft:map",
        "minecraft:noteblock" => "minecraft:note_block",
        "minecraft:scute" => "minecraft:turtle_scute",
        "minecraft:fence_gate" => "minecraft:oak_fence_gate",
        "minecraft:trapdoor" => "minecraft:oak_trapdoor",
        "minecraft:wooden_pressure_plate" => "minecraft:oak_pressure_plate",
        "minecraft:stonecutter_block" => "minecraft:stonecutter",
        _ => return full,
    };
    renamed.to_string()

}

fn namespaced(id: &str) -> String {
    if id.contains(':') {
        id.to_string()
    } else {
        format!("minecraft:{id}")
    }
}

/// Reads a Java item stack (new or legacy shape).
#[must_use]
pub fn read_java_item(tag: &NbtTag) -> Option<ItemStack> {
    let id = tag.get_str("id")?;
    // Non-vanilla items (mods/addons) are pruned rather than carried across.
    if id == "minecraft:air" || !crate::mapping::is_vanilla(id) {
        return None;
    }
    let count = tag
        .get_int("count")
        .or_else(|| tag.get_int("Count"))
        .unwrap_or(1);
    let mut stack = ItemStack {
        id: id.to_string(),
        count: i32::try_from(count).unwrap_or(1),
        ..ItemStack::default()
    };
    if let Some(components) = tag.get("components").and_then(NbtTag::as_compound) {
        read_components(&mut stack, components);
    }
    if let Some(legacy) = tag.get("tag").and_then(NbtTag::as_compound) {
        read_legacy_tag(&mut stack, legacy);
    }
    Some(stack)
}

/// DataVersion where item components replaced the legacy `tag` shape (1.20.5).
pub const COMPONENTS_DATA_VERSION: i32 = 3837;

/// Builds a Java item stack for a target DataVersion.
///
/// 1.20.5+ uses `{id, count, components}`; older versions use
/// `{id, Count, tag}`.
#[must_use]
pub fn write_java_item(stack: &ItemStack, data_version: i32) -> NbtTag {
    let mut item = IndexMap::new();
    item.insert("id".to_string(), tag_string(item_to_java(&stack.id)));
    if data_version >= COMPONENTS_DATA_VERSION {
        item.insert("count".to_string(), NbtTag::Int(stack.count.max(1)));
        let components = write_components(stack, data_version);
        if !matches!(&components, NbtTag::Compound(entries) if entries.is_empty()) {
            item.insert("components".to_string(), components);
        }
    } else {
        item.insert(
            "Count".to_string(),
            NbtTag::Byte(i8::try_from(stack.count.clamp(1, 64)).unwrap_or(1)),
        );
        let payload = write_legacy_tag(stack);
        if !matches!(&payload, NbtTag::Compound(entries) if entries.is_empty()) {
            item.insert("tag".to_string(), payload);
        }
    }
    NbtTag::Compound(item)
}

/// Legacy Java item tag (`Enchantments`, `display`, `Damage`, `Unbreakable`).
fn write_legacy_tag(stack: &ItemStack) -> NbtTag {
    let mut payload = IndexMap::new();
    if !stack.enchantments.is_empty() {
        let list: Vec<NbtTag> = stack
            .enchantments
            .iter()
            .map(|(id, level)| {
                compound([
                    ("id", tag_string(id.clone())),
                    ("lvl", NbtTag::Short(*level)),
                ])
            })
            .collect();
        payload.insert("Enchantments".to_string(), tag_list(list));
    }
    if let Some(damage) = stack.damage
        && damage != 0
    {
        payload.insert("Damage".to_string(), NbtTag::Int(damage));
    }
    if let Some(potion) = &stack.potion {
        payload.insert("Potion".to_string(), tag_string(potion.clone()));
    }
    if stack.custom_name.is_some() || !stack.lore.is_empty() {
        let mut display = IndexMap::new();
        if let Some(name) = &stack.custom_name {
            display.insert("Name".to_string(), tag_string(json_text(name)));
        }
        if !stack.lore.is_empty() {
            display.insert(
                "Lore".to_string(),
                tag_list(stack.lore.iter().map(|line| tag_string(json_text(line))).collect()),
            );
        }
        payload.insert("display".to_string(), NbtTag::Compound(display));
    }
    if stack.unbreakable {
        payload.insert("Unbreakable".to_string(), NbtTag::Byte(1));
    }
    NbtTag::Compound(payload)
}

/// Flatten selected legacy Bedrock item families. A variant is not durability.
fn legacy_bedrock_item(name: &str, damage: i64) -> Option<String> {
    let index = usize::try_from(damage).ok()?;
    let woods = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"];
    let colors = ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray",
        "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black"];
    let suffix = match name.strip_prefix("minecraft:").unwrap_or(name) {
        "leaves" => return Some(format!("minecraft:{}_leaves", woods.get(index & 3)?)),
        "leaves2" => return Some(format!("minecraft:{}_leaves", woods.get((index & 1) + 4)?)),
        "sapling" => return Some(format!("minecraft:{}_sapling", woods.get(index & 7)?)),
        "planks" => return Some(format!("minecraft:{}_planks", woods.get(index)?)),
        "wooden_slab" => return Some(format!("minecraft:{}_slab", woods.get(index & 7)?)),
        "red_flower" => return Some(namespaced(*["poppy","blue_orchid","allium","azure_bluet","red_tulip","orange_tulip","white_tulip","pink_tulip","oxeye_daisy","cornflower","lily_of_the_valley"].get(index)?)),
        "stone_block_slab" => return Some(namespaced(*["smooth_stone_slab","sandstone_slab","petrified_oak_slab","cobblestone_slab","brick_slab","stone_brick_slab","quartz_slab","nether_brick_slab"].get(index & 7)?)),
        "stone_block_slab2" => return Some(namespaced(*["red_sandstone_slab","purpur_slab","prismarine_slab","prismarine_brick_slab","dark_prismarine_slab","mossy_cobblestone_slab","smooth_sandstone_slab","red_nether_brick_slab"].get(index & 7)?)),
        "stone_block_slab3" => return Some(namespaced(*["end_stone_brick_slab","smooth_red_sandstone_slab","polished_andesite_slab","andesite_slab","diorite_slab","polished_diorite_slab","granite_slab","polished_granite_slab"].get(index & 7)?)),
        "stone_block_slab4" => return Some(namespaced(*["mossy_stone_brick_slab","smooth_quartz_slab","stone_slab","cut_sandstone_slab","cut_red_sandstone_slab"].get(index & 7)?)),
        "stonebrick" => return Some(namespaced(*["stone_bricks","mossy_stone_bricks","cracked_stone_bricks","chiseled_stone_bricks"].get(index)?)),
        "tallgrass" => return Some(namespaced(*["dead_bush","short_grass","fern"].get(index)?)),
        "double_plant" => return Some(namespaced(*["sunflower","lilac","tall_grass","large_fern","rose_bush","peony"].get(index)?)),
        "wool" => "wool",
        "carpet" => "carpet",
        "stained_glass" => "stained_glass",
        "stained_glass_pane" => "stained_glass_pane",
        "stained_hardened_clay" => "terracotta",
        "concrete" => "concrete",
        "concrete_powder" | "concretePowder" => "concrete_powder",
        "bed" => "bed",
        "banner" => return Some(format!("minecraft:{}_banner", colors.get(15usize.checked_sub(index)?)?)),
        _ => return None,
    };
    Some(format!("minecraft:{}_{suffix}", colors.get(index)?))
}

/// Reads a Bedrock item stack (`{Name, Count, Damage?, tag?}`).
#[must_use]
pub fn read_bedrock_item(tag: &NbtTag) -> Option<ItemStack> {
    let name = tag.get_str("Name")?;
    if name.is_empty() || name == "minecraft:air" || name == "air" || !crate::mapping::is_vanilla(name) {
        return None;
    }
    let count = tag.get_int("Count").unwrap_or(1);
    if count <= 0 { return None; }
    let mut stack = ItemStack {
        id: name.to_string(),
        count: i32::try_from(count).unwrap_or(1),
        ..ItemStack::default()
    };
    let metadata = tag.get_int("Damage").unwrap_or(0);
    if let Some(flattened) = legacy_bedrock_item(name, metadata) {
        stack.id = flattened;
    } else if metadata != 0 {
        stack.damage = Some(i32::try_from(metadata).unwrap_or(0));
    }
    if let Some(payload) = tag.get("tag").and_then(NbtTag::as_compound) {
        if let Some(ench) = payload.get("ench") {
            stack.enchantments = read_bedrock_enchantments(ench);
        }
        if let Some(potion) = payload.get_int("PotionId").and_then(|id| u32::try_from(id).ok())
            && let Some(name) = potion_name(potion)
        {
            stack.potion = Some(name.to_string());
        }
        if let Some(display) = payload.get("display").and_then(NbtTag::as_compound) {
            if let Some(name) = display.get_str("Name") {
                stack.custom_name = Some(name.to_string());
            }
            if let Some(lore) = display.get_list("Lore") {
                stack.lore = lore
                    .iter()
                    .filter_map(|line| line.as_str_value().map(str::to_owned))
                    .collect();
            }
        }
        if payload.get_bool("Unbreakable").unwrap_or(false) {
            stack.unbreakable = true;
        }
        for (key, value) in payload {
            if !matches!(
                key.as_str(),
                "ench" | "PotionId" | "display" | "Unbreakable" | "Damage"
            ) {
                stack.extra.insert(key.clone(), value.clone());
            }
        }
    }
    Some(stack)
}

/// Builds a Bedrock item stack.
#[must_use]
pub fn write_bedrock_item(stack: &ItemStack) -> NbtTag {
    let mut item = IndexMap::new();
    item.insert("Name".to_string(), tag_string(item_to_bedrock(&stack.id)));
    item.insert(
        "Count".to_string(),
        NbtTag::Byte(i8::try_from(stack.count.clamp(0, 64)).unwrap_or(1)),
    );
    if let Some(damage) = stack.damage
        && damage != 0
    {
        item.insert(
            "Damage".to_string(),
            NbtTag::Short(i16::try_from(damage).unwrap_or(0)),
        );
    }
    let payload = write_bedrock_tag(stack);
    if !matches!(&payload, NbtTag::Compound(entries) if entries.is_empty()) {
        item.insert("tag".to_string(), payload);
    }
    NbtTag::Compound(item)
}

fn read_components(stack: &mut ItemStack, components: &IndexMap<String, NbtTag>) {
    if let Some(enchantments) = components.get("minecraft:enchantments") {
        if let Some(levels) = enchantments
            .get("levels")
            .and_then(NbtTag::as_compound)
        {
            for (id, level) in levels {
                stack
                    .enchantments
                    .push((id.clone(), i16::try_from(level.as_i64_value().unwrap_or(1)).unwrap_or(1)));
            }
        } else if let Some(list) = enchantments.get_list("levels") {
            for entry in list {
                if let (Some(id), Some(level)) = (entry.get_str("id"), entry.get_int("lvl")) {
                    stack.enchantments.push((
                        id.to_string(),
                        i16::try_from(level).unwrap_or(1),
                    ));
                }
            }
        } else if let Some(levels) = enchantments.as_compound() {
            for (id, level) in levels {
                if let Some(level) = level.as_i64_value().and_then(|n| i16::try_from(n).ok()) {
                    stack.enchantments.push((id.clone(), level));
                }
            }
        }
    }
    if let Some(damage) = components.get_int("minecraft:damage") {
        stack.damage = Some(i32::try_from(damage).unwrap_or(0));
    }
    if let Some(name) = components.get_str("minecraft:custom_name") {
        stack.custom_name = Some(plain_text(name));
    }
    if let Some(lore) = components.get_list("minecraft:lore") {
        stack.lore = lore
            .iter()
            .filter_map(|line| line.as_str_value().map(plain_text))
            .collect();
    }
    // Books: since 1.20.5 the text moved from `tag.pages` into a component, so a
    // modern book converted without this arrived in Bedrock blank. Bedrock keeps
    // the older shape (`tag.pages`/`title`/`author`), which the item's passthrough
    // payload already carries, so the component is folded into that.
    for component in [
        "minecraft:written_book_content",
        "minecraft:writable_book_content",
    ] {
        let Some(content) = components.get(component) else {
            continue;
        };
        if let Some(pages) = content.get_list("pages") {
            let lines: Vec<NbtTag> = pages
                .iter()
                .map(|page| {
                    // A page is a text component; `raw` holds it unmapped, `text`
                    // the flattened form older data used.
                    page.get_str("raw")
                        .or_else(|| page.get_str("text"))
                        .map(|text| tag_string(text.to_string()))
                        .unwrap_or_else(|| tag_string(""))
                })
                .collect();
            stack.extra.insert("pages".to_string(), tag_list(lines));
        }
        for (key, target) in [("title", "title"), ("author", "author")] {
            if let Some(value) = content.get(key) {
                let text = value
                    .get_str("raw")
                    .or_else(|| value.get_str("text"))
                    .or_else(|| value.as_str_value());
                if let Some(text) = text {
                    stack.extra.insert(target.to_string(), tag_string(text.to_string()));
                }
            }
        }
        if content.get("resolved").is_some() {
            stack
                .extra
                .insert("resolved".to_string(), NbtTag::Byte(1));
        }
    }
    if components.get("minecraft:unbreakable").is_some() {
        stack.unbreakable = true;
    }
    if let Some(potion) = components
        .get("minecraft:potion_contents")
        .and_then(|contents| contents.get_str("potion"))
    {
        stack.potion = Some(potion.to_string());
    }
}

fn read_legacy_tag(stack: &mut ItemStack, payload: &IndexMap<String, NbtTag>) {
    if let Some(list) = payload.get_list("Enchantments") {
        for entry in list {
            if let (Some(id), Some(level)) = (entry.get_str("id"), entry.get_int("lvl")) {
                stack
                    .enchantments
                    .push((id.to_string(), i16::try_from(level).unwrap_or(1)));
            }
        }
    }
    if let Some(damage) = payload.get_int("Damage") {
        stack.damage = Some(i32::try_from(damage).unwrap_or(0));
    }
    if let Some(display) = payload.get("display").and_then(NbtTag::as_compound) {
        if let Some(name) = display.get_str("Name") {
            stack.custom_name.get_or_insert_with(|| plain_text(name));
        }
        if let Some(lore) = display.get_list("Lore") {
            stack.lore = lore
                .iter()
                .filter_map(|line| line.as_str_value().map(plain_text))
                .collect();
        }
    }
    if payload.get_bool("Unbreakable").unwrap_or(false) {
        stack.unbreakable = true;
    }
    if let Some(potion) = payload.get_str("Potion") {
        stack.potion = Some(potion.to_string());
    }
}

fn write_components(stack: &ItemStack, data_version: i32) -> NbtTag {
    let mut components = IndexMap::new();
    if !stack.enchantments.is_empty() {
        let mut levels = IndexMap::new();
        for (id, level) in &stack.enchantments {
            levels.insert(id.clone(), NbtTag::Int(i32::from(*level)));
        }
        components.insert(
            "minecraft:enchantments".to_string(),
            if data_version >= 4318 { NbtTag::Compound(levels) } else { compound([("levels", NbtTag::Compound(levels))]) },
        );
    }
    if let Some(damage) = stack.damage
        && damage != 0
    {
        components.insert("minecraft:damage".to_string(), NbtTag::Int(damage));
    }
    // Rebuild the book component from the Bedrock-shaped payload, so a book
    // written before 1.20.5 and one written after convert to the same thing.
    if let Some(pages) = stack.extra.get_list("pages") {
        let title = stack
            .extra
            .get_str("title")
            .map(|title| compound([("raw", tag_string(title.to_string()))]));
        let author = stack.extra.get_str("author").map(str::to_string);
        let mut content = IndexMap::new();
        content.insert(
            "pages".to_string(),
            tag_list(
                pages
                    .iter()
                    .map(|page| {
                        compound([(
                            "raw",
                            tag_string(page.as_str_value().unwrap_or("").to_string()),
                        )])
                    })
                    .collect(),
            ),
        );
        if let Some(title) = title {
            content.insert("title".to_string(), title);
        }
        if let Some(author) = author {
            content.insert("author".to_string(), tag_string(author));
        }
        components.insert(
            "minecraft:written_book_content".to_string(),
            NbtTag::Compound(content),
        );
    }
    if let Some(name) = &stack.custom_name {
        components.insert(
            "minecraft:custom_name".to_string(),
            tag_string(if data_version >= 4318 { name.clone() } else { json_text(name) }),
        );
    }
    if !stack.lore.is_empty() {
        components.insert(
            "minecraft:lore".to_string(),
            tag_list(
                stack
                    .lore
                    .iter()
                    .map(|line| tag_string(if data_version >= 4318 { line.clone() } else { json_text(line) }))
                    .collect(),
            ),
        );
    }
    if stack.unbreakable {
        components.insert("minecraft:unbreakable".to_string(), empty_compound());
    }
    if let Some(potion) = &stack.potion {
        components.insert(
            "minecraft:potion_contents".to_string(),
            compound([("potion", tag_string(potion.clone()))]),
        );
    }
    NbtTag::Compound(components)
}

fn write_bedrock_tag(stack: &ItemStack) -> NbtTag {
    let mut payload = stack.extra.clone();
    if !stack.enchantments.is_empty() {
        let ench: Vec<NbtTag> = stack
            .enchantments
            .iter()
            .filter_map(|(id, level)| {
                let numeric = enchantment_id(id)?;
                Some(compound([
                    (
                        "id",
                        NbtTag::Short(i16::try_from(numeric).unwrap_or(0)),
                    ),
                    ("lvl", NbtTag::Short(*level)),
                ]))
            })
            .collect();
        payload.insert("ench".to_string(), tag_list(ench));
    }
    if let Some(potion) = &stack.potion
        && let Some(id) = potion_id(potion)
    {
        payload.insert(
            "PotionId".to_string(),
            NbtTag::Short(i16::try_from(id).unwrap_or(0)),
        );
    }
    if stack.custom_name.is_some() || !stack.lore.is_empty() {
        let mut display = IndexMap::new();
        if let Some(name) = &stack.custom_name {
            display.insert("Name".to_string(), tag_string(name.clone()));
        }
        if !stack.lore.is_empty() {
            display.insert(
                "Lore".to_string(),
                tag_list(stack.lore.iter().cloned().map(NbtTag::String).collect()),
            );
        }
        payload.insert("display".to_string(), NbtTag::Compound(display));
    }
    if stack.unbreakable {
        payload.insert("Unbreakable".to_string(), NbtTag::Byte(1));
    }
    NbtTag::Compound(payload)
}

fn read_bedrock_enchantments(tag: &NbtTag) -> Vec<(String, i16)> {
    let NbtTag::List(list) = tag else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            let id = entry
                .get_int("id")
                .and_then(|id| u16::try_from(id).ok())
                .and_then(enchantment_name)?;
            let level = entry.get_int("lvl").unwrap_or(1);
            Some((id.to_string(), i16::try_from(level).unwrap_or(1)))
        })
        .collect()
}

/// Extracts plain text from a Java JSON text component string.
#[must_use]
pub fn plain_text(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.starts_with('{') {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(trimmed)
            && let Some(text) = parsed.get("text").and_then(|text| text.as_str())
        {
            return text.to_string();
        }
        return trimmed.to_string();
    }
    if trimmed.starts_with('"')
        && let Ok(parsed) = serde_json::from_str::<String>(trimmed)
    {
        return parsed;
    }
    trimmed.to_string()
}

/// Wraps plain text into a Java JSON text component string.
#[must_use]
pub fn json_text(value: &str) -> String {
    serde_json::Value::String(value.to_string()).to_string()
}

/// Shared slot map for container block entities (identity for same-size containers).
#[must_use]
pub const fn container_slot(slot: i32) -> i32 {
    slot
}

/// Convenience for building a Java `Items` list from stacks.
#[must_use]
pub fn java_items_list(stacks: &[(i32, ItemStack)], data_version: i32) -> NbtTag {
    let entries: Vec<NbtTag> = stacks
        .iter()
        .filter(|(_, stack)| !stack.is_air())
        .map(|(slot, stack)| {
            let mut item = match write_java_item(stack, data_version) {
                NbtTag::Compound(entries) => entries,
                _ => IndexMap::new(),
            };
            item.insert("Slot".to_string(), NbtTag::Byte(*slot as i8));
            NbtTag::Compound(item)
        })
        .collect();
    tag_list(entries)
}

/// Convenience for building a Bedrock `Items` list from stacks.
#[must_use]
pub fn bedrock_items_list(stacks: &[(i32, ItemStack)]) -> NbtTag {
    let entries: Vec<NbtTag> = stacks
        .iter()
        .filter(|(_, stack)| !stack.is_air())
        .map(|(slot, stack)| {
            let mut item = match write_bedrock_item(stack) {
                NbtTag::Compound(entries) => entries,
                _ => IndexMap::new(),
            };
            item.insert("Slot".to_string(), NbtTag::Byte(*slot as i8));
            NbtTag::Compound(item)
        })
        .collect();
    tag_list(entries)
}

/// Reads a list of `(Slot, ItemStack)` from either edition's container payload.
#[must_use]
pub fn read_container_items(list: &[NbtTag], java: bool) -> Vec<(i32, ItemStack)> {
    list.iter()
        .filter_map(|entry| {
            let slot = entry.get_int("Slot").unwrap_or(0);
            let stack = if java {
                read_java_item(entry)
            } else {
                read_bedrock_item(entry)
            }?;
            Some((i32::try_from(slot).unwrap_or(0), stack))
        })
        .collect()
}

/// Groups stacks by slot for callers that need lookup by index.
#[must_use]
pub fn by_slot(stacks: Vec<(i32, ItemStack)>) -> BTreeMap<i32, ItemStack> {
    stacks.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_item_round_trips_through_bedrock() {
        let java = compound([
            ("id", tag_string("minecraft:diamond_sword")),
            ("count", NbtTag::Int(1)),
            (
                "components",
                compound([
                    (
                        "minecraft:enchantments",
                        compound([(
                            "levels",
                            compound([("minecraft:sharpness", NbtTag::Int(5))]),
                        )]),
                    ),
                    ("minecraft:damage", NbtTag::Int(12)),
                    ("minecraft:custom_name", tag_string("\"Excalibur\"")),
                ]),
            ),
        ]);
        let stack = read_java_item(&java).expect("java item");
        assert_eq!(stack.enchantments, vec![("minecraft:sharpness".to_string(), 5)]);
        assert_eq!(stack.damage, Some(12));
        assert_eq!(stack.custom_name.as_deref(), Some("Excalibur"));

        let bedrock = write_bedrock_item(&stack);
        assert_eq!(bedrock.get_str("Name"), Some("minecraft:diamond_sword"));
        let payload = bedrock.get("tag").expect("bedrock tag");
        assert_eq!(payload.get_list("ench").map(|values| values.len()), Some(1));

        let back = read_bedrock_item(&bedrock).expect("bedrock item");
        assert_eq!(back.enchantments, stack.enchantments);
        assert_eq!(back.damage, Some(12));
        assert_eq!(back.custom_name.as_deref(), Some("Excalibur"));
    }

    #[test]
    fn aliases_cover_renamed_items() {
        assert_eq!(item_to_bedrock("minecraft:pottery_shard_skull"), "minecraft:skull_pottery_sherd");
        assert_eq!(item_to_java("minecraft:skull_pottery_sherd"), "minecraft:skull_pottery_sherd");
        assert_eq!(item_to_bedrock("minecraft:apple"), "minecraft:apple");
    }

    #[test]
    fn bedrock_metadata_is_flattened_without_inventing_durability() {
        for (name, value, expected) in [("red_flower", 4, "red_tulip"), ("leaves", 1, "spruce_leaves"),
            ("sapling", 5, "dark_oak_sapling"), ("stone_block_slab4", 2, "stone_slab"),
            ("red_dye", 0, "red_dye"), ("arrow", 0, "arrow")] {
            let input = compound([("Name", tag_string(format!("minecraft:{name}"))),
                ("Damage", NbtTag::Short(value)), ("Count", NbtTag::Byte(1))]);
            let stack = read_bedrock_item(&input).unwrap();
            let output = write_java_item(&stack, 5136);
            assert_eq!(output.get_str("id"), Some(format!("minecraft:{expected}").as_str()));
            assert!(output.get("components").is_none());
        }
    }
    #[test]
    fn plain_text_extracts_json_components() {
        assert_eq!(plain_text("\"Hello\""), "Hello");
        assert_eq!(plain_text("{\"text\":\"Hi\",\"color\":\"red\"}"), "Hi");
        assert_eq!(plain_text("Plain"), "Plain");
    }

    #[test]
    fn legacy_targets_use_count_and_tag() {
        let stack = ItemStack {
            id: "minecraft:diamond_sword".to_string(),
            count: 1,
            enchantments: vec![("minecraft:sharpness".to_string(), 3)],
            custom_name: Some("Legacy".to_string()),
            ..ItemStack::default()
        };
        let legacy = write_java_item(&stack, 3700);
        assert!(legacy.get("count").is_none());
        assert_eq!(legacy.get_int("Count"), Some(1));
        let payload = legacy.get("tag").expect("legacy tag");
        assert!(payload.get_list("Enchantments").is_some());
        assert_eq!(
            payload
                .get("display")
                .and_then(|display| display.get_str("Name")),
            Some("\"Legacy\"")
        );
        let back = read_java_item(&legacy).expect("legacy read");
        assert_eq!(back.enchantments, stack.enchantments);
        assert_eq!(back.custom_name.as_deref(), Some("Legacy"));
    }

    #[test]
    fn potion_ids_round_trip() {
        let stack = ItemStack {
            id: "minecraft:potion".to_string(),
            count: 1,
            potion: Some("minecraft:healing".to_string()),
            ..ItemStack::default()
        };
        let bedrock = write_bedrock_item(&stack);
        let back = read_bedrock_item(&bedrock).expect("potion");
        assert_eq!(back.potion.as_deref(), Some("minecraft:healing"));
    }
    #[test]
    fn a_modern_written_book_keeps_its_text() {
        // Since 1.20.5 a book's text lives in a component, not `tag.pages`. Without
        // this mapping a book converted to Bedrock arrived blank, which is worse
        // than losing a colour.
        let item = compound([
            ("id", tag_string("minecraft:written_book")),
            ("count", NbtTag::Int(1)),
            (
                "components",
                compound([(
                    "minecraft:written_book_content",
                    compound([
                        (
                            "pages",
                            tag_list(vec![
                                compound([("raw", tag_string("first page"))]),
                                compound([("raw", tag_string("second page"))]),
                            ]),
                        ),
                        ("title", compound([("raw", tag_string("A Title"))])),
                        ("author", tag_string("Steve")),
                        ("resolved", NbtTag::Byte(1)),
                    ]),
                )]),
            ),
        ]);
        let stack = read_java_item(&item).expect("reads");
        let bedrock = write_bedrock_item(&stack);
        let tag = bedrock.get("tag").expect("bedrock tag");
        let pages = tag.get_list("pages").expect("pages survived");
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].as_str_value(), Some("first page"));
        assert_eq!(tag.get_str("title"), Some("A Title"));
        assert_eq!(tag.get_str("author"), Some("Steve"));

        // And back: a Java target has to receive the component, not a stray tag.
        let returned = write_java_item(&stack, 4903);
        let content = returned
            .get("components")
            .and_then(|components| components.get("minecraft:written_book_content"))
            .expect("written_book_content");
        let pages = content.get_list("pages").expect("pages");
        assert_eq!(pages.len(), 2);
        assert_eq!(
            pages[1].get("raw").and_then(|raw| raw.as_str_value()),
            Some("second page")
        );
        assert_eq!(
            content
                .get("title")
                .and_then(|title| title.get("raw"))
                .and_then(|raw| raw.as_str_value()),
            Some("A Title")
        );
    }
}