//! Player data translation.
//!
//! Bedrock keeps one `~local_player` record (plus `player_<id>` for servers);
//! Java 26.x keeps `playerdata/<uuid>.dat`. The fields overlap heavily, but
//! slot numbering (Bedrock 106 = offhand), effect ids (numeric vs namespaced)
//! and attribute-based health need translation.

use indexmap::IndexMap;

use bedrock_nbt::NbtTag;

use crate::item::{read_bedrock_item, read_java_item, write_bedrock_item, write_java_item};
use crate::nbt::{NbtExt, TagValue, compound, tag_list, tag_string};

/// Bedrock player inventory slot for the offhand.
pub const BEDROCK_OFFHAND_SLOT: i32 = 106;
/// Java player inventory slot for the offhand.
pub const JAVA_OFFHAND_SLOT: i32 = -106;

/// Java `Dimension` string for a Bedrock dimension id.
#[must_use]
pub const fn dimension_name(id: i64) -> &'static str {
    match id {
        1 => "minecraft:the_nether",
        2 => "minecraft:the_end",
        _ => "minecraft:overworld",
    }
}

/// Bedrock dimension id for a Java `Dimension` string.
#[must_use]
pub fn dimension_id(name: &str) -> i32 {
    match name.strip_prefix("minecraft:").unwrap_or(name) {
        "the_nether" => 1,
        "the_end" => 2,
        _ => 0,
    }
}

/// Converts a Bedrock player record into Java `playerdata` NBT.
#[must_use]
/// The Java UUID this converter preserved in a Bedrock player record, if any.
///
/// Callers use it so the player file name and the NBT `UUID` cannot disagree.
#[must_use]
pub fn java_uuid_of(be: &NbtTag) -> Option<[i32; 4]> {
    be.get_i32_array(JAVA_UUID_FIELD)
        .and_then(|value| <[i32; 4]>::try_from(value).ok())
}

pub fn bedrock_to_java(be: &NbtTag, uuid: [i32; 4], data_version: i32) -> NbtTag {
    // Start from the fields the Java source had and this converter does not
    // model, then overwrite with everything derived from the Bedrock record, so
    // edits made in Bedrock (position, inventory, health) still win.
    let mut out: IndexMap<String, NbtTag> = be
        .get(JAVA_RESIDUAL_FIELD)
        .and_then(|value| value.as_compound())
        .map(|fields| fields.clone())
        .unwrap_or_default();
    out.insert("DataVersion".to_string(), NbtTag::Int(data_version));
    // A UUID written by this converter wins: it is the player's real identity,
    // while `uuid` is only a hash of the Bedrock storage key.
    let uuid = java_uuid_of(be).unwrap_or(uuid);
    out.insert("UUID".to_string(), NbtTag::IntArray(uuid.to_vec()));
    if let Some(pos) = position(be) {
        out.insert("Pos".to_string(), tag_list(vec![
            NbtTag::Double(pos[0]),
            NbtTag::Double(pos[1] - f64::from(BEDROCK_PLAYER_OFFSET)),
            NbtTag::Double(pos[2]),
        ]));
    }
    if let Some(motion) = be.get_list("Motion") {
        out.insert("Motion".to_string(), double_list(motion));
    }
    if let Some(rotation) = be.get_list("Rotation") {
        out.insert("Rotation".to_string(), NbtTag::List(rotation.to_vec()));
    }
    if let Some(health) = player_health(be) {
        out.insert("Health".to_string(), NbtTag::Float(health));
    }
    if let Some(level) = be.get_int("XpLevel") {
        out.insert("XpLevel".to_string(), NbtTag::Int(level as i32));
    }
    if let Some(progress) = be.get_f64("XpProgress") {
        out.insert("XpP".to_string(), NbtTag::Float(progress as f32));
    }
    if let Some(total) = be.get_int("XpTotal") {
        out.insert("XpTotal".to_string(), NbtTag::Int(total as i32));
    }
    if let Some(food) = be.get_int("foodLevel") {
        out.insert("foodLevel".to_string(), NbtTag::Int(food as i32));
    }
    if let Some(saturation) = be.get_f64("foodSaturationLevel") {
        out.insert("foodSaturationLevel".to_string(), NbtTag::Float(saturation as f32));
    }
    if let Some(mode) = be.get_int("PlayerGameType").and_then(|id|crate::convert::settings::game_mode(id,true)) {
        out.insert("playerGameType".to_string(), NbtTag::Int(crate::convert::settings::mode_id(mode,false)));
    }
    if let Some(dimension) = be.get_int("DimensionId") {
        out.insert(
            "Dimension".to_string(),
            tag_string(dimension_name(dimension)),
        );
    }
    if let Some(slot) = be.get_int("SelectedInventorySlot") {
        out.insert("SelectedItemSlot".to_string(), NbtTag::Int(slot as i32));
    }
    if let Some(inventory) = be.get_list("Inventory") {
        out.insert(
            "Inventory".to_string(),
            java_inventory(inventory, true, data_version),
        );
    }
    if let Some(inventory) = be.get_list("EnderChestInventory") {
        out.insert(
            "EnderItems".to_string(),
            java_inventory(inventory, false, data_version),
        );
    }
    if let Some(effects) = be.get_list("ActiveEffects") {
        out.insert("active_effects".to_string(), java_effects(effects));
    }
    // Remove legacy residual fields before encoding the target schema.
    for field in ["SpawnX", "SpawnY", "SpawnZ", "SpawnForced", "SpawnAngle", "SpawnDimension", "respawn"] {
        out.shift_remove(field);
    }
    if let Some([x, y, z]) = spawn_position(be) {
        let dimension = dimension_name(be.get_int("SpawnDimension").unwrap_or(0));
        let angle = be.get_f64("SpawnAngle").unwrap_or(0.0) as f32;
        let forced = be.get_bool("SpawnForced").unwrap_or(false);
        if data_version >= 4315 {
            let mut fields = IndexMap::new();
            fields.insert("pos".into(), NbtTag::IntArray(vec![x, y, z]));
            fields.insert("dimension".into(), tag_string(dimension));
            fields.insert("forced".into(), NbtTag::Byte(i8::from(forced)));
            if data_version >= 4548 {
                fields.insert("yaw".into(), NbtTag::Float(angle));
                fields.insert("pitch".into(), NbtTag::Float(0.0));
            } else {
                fields.insert("angle".into(), NbtTag::Float(angle));
            }
            out.insert("respawn".into(), NbtTag::Compound(fields));
        } else {
            out.insert("SpawnX".into(), NbtTag::Int(x));
            out.insert("SpawnY".into(), NbtTag::Int(y));
            out.insert("SpawnZ".into(), NbtTag::Int(z));
            out.insert("SpawnAngle".into(), NbtTag::Float(angle));
            out.insert("SpawnForced".into(), NbtTag::Byte(i8::from(forced)));
            out.insert("SpawnDimension".into(), tag_string(dimension));
        }
    }
    if let Some(abilities) = be.get("abilities") {
        out.insert("abilities".to_string(), abilities.clone());
    }
    NbtTag::Compound(out)
}

/// Bedrock player field that carries the Java UUID across a conversion.
///
/// Bedrock itself has no player UUID: a local player lives under the fixed
/// `~local_player` key, and the Java side rebuilds an identity by hashing that
/// key. Without this field a roundtrip changed the player's UUID, which breaks
/// anything that references the player (advancements, map ownership, external
/// tools). Bedrock ignores unknown player fields, so this is safe to write.
pub const JAVA_UUID_FIELD: &str = "WorldPortJavaUUID";

/// Bedrock player field that carries the Java fields this converter does not map.
///
/// A Bedrock player record has no equivalent for `Air`, `Fire`, `Motion`,
/// `Brain`, `Score` and a dozen others, so a whitelist conversion silently
/// dropped them and a roundtrip produced a subtly different player. The unmapped
/// remainder travels in this field and is merged back, which makes the
/// "only the local player is converted" promise an honest one.
pub const JAVA_RESIDUAL_FIELD: &str = "WorldPortJavaResidual";

/// Java fields that are either mapped explicitly or meaningless after a
/// conversion, and therefore must not be carried as residual.
const OWNED_JAVA_FIELDS: &[&str] = &[
    "DataVersion",
    "UUID",
    "Pos",
    "Rotation",
    "Motion",
    "Health",
    "XpLevel",
    "XpP",
    "XpTotal",
    "foodLevel",
    "foodSaturationLevel",
    "Inventory",
    "EnderItems",
    "active_effects",
    "SpawnX",
    "SpawnY",
    "SpawnZ",
    "SpawnDimension",
    "SpawnAngle",
    "SpawnForced",
    "respawn",
    "Dimension",
];

/// Converts Java `playerdata` NBT into a Bedrock player record.
pub fn java_to_bedrock(je: &NbtTag) -> NbtTag {
    let mut out = IndexMap::new();
    if let Some(uuid) = je.get_i32_array("UUID") {
        out.insert(JAVA_UUID_FIELD.to_string(), NbtTag::IntArray(uuid.to_vec()));
    }
    // Everything this converter does not map travels verbatim, so a roundtrip
    // does not quietly drop vanilla state.
    if let Some(fields) = je.as_compound() {
        let residual: Vec<(String, NbtTag)> = fields
            .iter()
            .filter(|(key, _)| !OWNED_JAVA_FIELDS.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if !residual.is_empty() {
            out.insert(
                JAVA_RESIDUAL_FIELD.to_string(),
                NbtTag::Compound(residual.into_iter().collect()),
            );
        }
    }
    if let Some(pos) = position(je) {
        out.insert("Pos".to_string(), tag_list(vec![
            NbtTag::Float(pos[0] as f32),
            NbtTag::Float(pos[1] as f32 + BEDROCK_PLAYER_OFFSET),
            NbtTag::Float(pos[2] as f32),
        ]));
    }
    if let Some(motion) = je.get_list("Motion") {
        out.insert("Motion".to_string(), float_list(motion));
    }
    if let Some(rotation) = je.get_list("Rotation") {
        out.insert("Rotation".to_string(), NbtTag::List(rotation.to_vec()));
    }
    if let Some(health) = je.get_f64("Health") {
        out.insert("Health".to_string(), NbtTag::Float(health as f32));
    }
    if let Some(level) = je.get_int("XpLevel") {
        out.insert("XpLevel".to_string(), NbtTag::Int(level as i32));
    }
    if let Some(progress) = je.get_f64("XpP") {
        out.insert("XpProgress".to_string(), NbtTag::Float(progress as f32));
    }
    if let Some(total) = je.get_int("XpTotal") {
        out.insert("XpTotal".to_string(), NbtTag::Int(total as i32));
    }
    if let Some(food) = je.get_int("foodLevel") {
        out.insert("foodLevel".to_string(), NbtTag::Int(food as i32));
    }
    if let Some(saturation) = je.get_f64("foodSaturationLevel") {
        out.insert(
            "foodSaturationLevel".to_string(),
            NbtTag::Float(saturation as f32),
        );
    }
    if let Some(mode) = je.get_int("playerGameType").and_then(|id|crate::convert::settings::game_mode(id,false)) {
        out.insert("PlayerGameType".to_string(), NbtTag::Int(crate::convert::settings::mode_id(mode,true)));
    }
    if let Some(dimension) = je.get_str("Dimension") {
        out.insert(
            "DimensionId".to_string(),
            NbtTag::Int(dimension_id(dimension)),
        );
    }
    if let Some(slot) = je.get_int("SelectedItemSlot") {
        out.insert("SelectedInventorySlot".to_string(), NbtTag::Int(slot as i32));
    }
    if let Some(inventory) = je.get_list("Inventory") {
        out.insert("Inventory".to_string(), bedrock_inventory(inventory, true));
    }
    if let Some(inventory) = je.get_list("EnderItems") {
        out.insert(
            "EnderChestInventory".to_string(),
            bedrock_inventory(inventory, false),
        );
    }
    if let Some(effects) = je.get_list("active_effects") {
        out.insert("ActiveEffects".to_string(), bedrock_effects(effects));
    }
    let modern = je.get("respawn");
    let respawn_pos = modern.and_then(|spawn| spawn.get_i32_array("pos"))
        .and_then(|pos| <[i32; 3]>::try_from(pos).ok())
        .or_else(|| spawn_position(je));
    if let Some([x, y, z]) = respawn_pos {
        out.insert("SpawnX".into(), NbtTag::Int(x));
        out.insert("SpawnY".into(), NbtTag::Int(y));
        out.insert("SpawnZ".into(), NbtTag::Int(z));
        let dimension = modern.and_then(|spawn| spawn.get_str("dimension"))
            .or_else(|| je.get_str("SpawnDimension")).unwrap_or("minecraft:overworld");
        out.insert("SpawnDimension".into(), NbtTag::Int(dimension_id(dimension)));
        let angle = modern.and_then(|spawn| spawn.get_f64("yaw").or_else(|| spawn.get_f64("angle")))
            .or_else(|| je.get_f64("SpawnAngle")).unwrap_or(0.0);
        out.insert("SpawnAngle".into(), NbtTag::Float(angle as f32));
        let forced = modern.and_then(|spawn| spawn.get_bool("forced"))
            .or_else(|| je.get_bool("SpawnForced")).unwrap_or(false);
        out.insert("SpawnForced".into(), NbtTag::Byte(i8::from(forced)));
    }
    if let Some(abilities) = je.get("abilities") {
        out.insert("abilities".to_string(), abilities.clone());
    }
    NbtTag::Compound(out)
}

fn player_health(be: &NbtTag) -> Option<f32> {
    if let Some(health) = be.get_f64("Health") {
        return Some(health as f32);
    }
    let attributes = be.get_list("Attributes")?;
    for attribute in attributes {
        if attribute.get_str("Name") == Some("minecraft:health") {
            return attribute
                .get_f64("Current")
                .or_else(|| attribute.get_f64("Base"))
                .map(|value| value as f32);
        }
    }
    None
}

fn java_inventory(list: &[NbtTag], map_offhand: bool, data_version: i32) -> NbtTag {
    let entries: Vec<NbtTag> = list
        .iter()
        .filter_map(|entry| {
            let slot = entry.get_int("Slot").unwrap_or(0) as i32;
            let stack = read_bedrock_item(entry)?;
            let slot = if map_offhand && slot == BEDROCK_OFFHAND_SLOT {
                JAVA_OFFHAND_SLOT
            } else {
                slot
            };
            let mut item = match write_java_item(&stack, data_version) {
                NbtTag::Compound(entries) => entries,
                _ => IndexMap::new(),
            };
            item.insert("Slot".to_string(), NbtTag::Byte(slot as i8));
            Some(NbtTag::Compound(item))
        })
        .collect();
    tag_list(entries)
}

fn bedrock_inventory(list: &[NbtTag], map_offhand: bool) -> NbtTag {
    let entries: Vec<NbtTag> = list
        .iter()
        .filter_map(|entry| {
            let slot = entry.get_int("Slot").unwrap_or(0) as i32;
            let stack = read_java_item(entry)?;
            let slot = if map_offhand && slot == JAVA_OFFHAND_SLOT {
                BEDROCK_OFFHAND_SLOT
            } else {
                slot
            };
            let mut item = match write_bedrock_item(&stack) {
                NbtTag::Compound(entries) => entries,
                _ => IndexMap::new(),
            };
            item.insert("Slot".to_string(), NbtTag::Byte(slot as i8));
            Some(NbtTag::Compound(item))
        })
        .collect();
    tag_list(entries)
}

fn java_effects(list: &[NbtTag]) -> NbtTag {
    let entries: Vec<NbtTag> = list
        .iter()
        .filter_map(|effect| {
            let id = effect
                .get_int("Id")
                .and_then(|id| u16::try_from(id).ok())
                .and_then(crate::mapping::effects::effect_name)?;
            // Java reads a missing flag as its default, so the cosmetic flags
            // are only written when they differ. That keeps the output identical
            // whether the source spelled the defaults out or omitted them, which
            // is what makes a roundtrip comparable.
            let mut entry = IndexMap::new();
            entry.insert("id".to_string(), tag_string(id));
            entry.insert(
                "amplifier".to_string(),
                NbtTag::Int(effect.get_int("Amplifier").unwrap_or(0) as i32),
            );
            entry.insert(
                "duration".to_string(),
                NbtTag::Int(effect.get_int("Duration").unwrap_or(0) as i32),
            );
            Some(NbtTag::Compound(entry))
        })
        .collect();
    tag_list(entries)
}

fn bedrock_effects(list: &[NbtTag]) -> NbtTag {
    let entries: Vec<NbtTag> = list
        .iter()
        .filter_map(|effect| {
            let id = effect
                .get_str("id")
                .and_then(crate::mapping::effects::effect_id)?;
            Some(compound([
                ("Id", NbtTag::Byte(i8::try_from(id).unwrap_or(0))),
                (
                    "Amplifier",
                    NbtTag::Byte(effect.get_int("amplifier").unwrap_or(0) as i8),
                ),
                (
                    "Duration",
                    NbtTag::Int(effect.get_int("duration").unwrap_or(0) as i32),
                ),
                ("ShowParticles", NbtTag::Byte(1)),
            ]))
        })
        .collect();
    tag_list(entries)
}

// Bedrock stores a player's eye position; Java stores feet. The small
// epsilon matches the native saved position used by Chunker.
const BEDROCK_PLAYER_OFFSET: f32 = 1.62001;

fn spawn_position(tag: &NbtTag) -> Option<[i32; 3]> {
    Some([
        i32::try_from(tag.get_int("SpawnX")?).ok()?,
        i32::try_from(tag.get_int("SpawnY")?).ok()?,
        i32::try_from(tag.get_int("SpawnZ")?).ok()?,
    ])
}

fn position(tag: &NbtTag) -> Option<[f64; 3]> {
    let [x, y, z] = tag.get_list("Pos")? else { return None };
    let values = [x.as_f64_value()?, y.as_f64_value()?, z.as_f64_value()?];
    values.iter().all(|v| v.is_finite()).then_some(values)
}

/// Checks that a local player has a usable finite XYZ position.
pub(crate) fn valid_position(tag: &NbtTag) -> bool {
    position(tag).is_some()
}

fn float_list(values: &[NbtTag]) -> NbtTag {
    NbtTag::List(
        values
            .iter()
            .map(|value| NbtTag::Float(value.as_f64_value().unwrap_or(0.0) as f32))
            .collect(),
    )
}

fn double_list(values: &[NbtTag]) -> NbtTag {
    NbtTag::List(
        values
            .iter()
            .map(|value| NbtTag::Double(value.as_f64_value().unwrap_or(0.0)))
            .collect(),
    )
}

/// Derives a stable offline UUID (four ints) from arbitrary bytes.
#[must_use]
pub fn offline_uuid(seed: &[u8]) -> [i32; 4] {
    // Simple FNV-1a expansion; deterministic and collision-resistant enough for
    // local player files.
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut parts = [0_i32; 4];
    for (index, part) in parts.iter_mut().enumerate() {
        for byte in seed {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100_0000_01b3);
            hash ^= (index as u64) << 17;
        }
        *part = (hash >> 32) as i32;
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_round_trips_core_fields() {
        let je = compound([
            (
                "Pos",
                tag_list(vec![
                    NbtTag::Double(1.5),
                    NbtTag::Double(70.0),
                    NbtTag::Double(-2.5),
                ]),
            ),
            ("Rotation", tag_list(vec![NbtTag::Float(90.0), NbtTag::Float(0.0)])),
            ("Health", NbtTag::Float(18.5)),
            ("XpLevel", NbtTag::Int(7)),
            ("XpP", NbtTag::Float(0.5)),
            ("XpTotal", NbtTag::Int(130)),
            ("foodLevel", NbtTag::Int(17)),
            ("playerGameType", NbtTag::Int(1)),
            ("Dimension", tag_string("minecraft:the_nether")),
            ("SelectedItemSlot", NbtTag::Int(3)),
            (
                "Inventory",
                tag_list(vec![{
                    let mut item = match write_java_item(
                        &crate::item::ItemStack {
                            id: "minecraft:stone".to_string(),
                            count: 12,
                            ..crate::item::ItemStack::default()
                        },
                        4903,
                    ) {
                        NbtTag::Compound(entries) => entries,
                        _ => IndexMap::new(),
                    };
                    item.insert("Slot".to_string(), NbtTag::Byte(5));
                    NbtTag::Compound(item)
                }]),
            ),
        ]);
        let be = java_to_bedrock(&je);
        assert_eq!(be.get_int("PlayerGameType"), Some(1));
        assert_eq!(be.get_int("DimensionId"), Some(1));
        let pos = position(&be).unwrap();
        assert_eq!(pos[0], 1.5);
        assert_eq!(pos[2], -2.5);
        assert!((pos[1] - 71.62001).abs() < 0.00002);
        let back = bedrock_to_java(&be, [1, 2, 3, 4], 4903);
        assert_eq!(back.get_str("Dimension"), Some("minecraft:the_nether"));
        let pos = position(&back).unwrap();
        assert!((pos[1] - 70.0).abs() < 0.00002);
        assert_eq!(back.get_int("XpLevel"), Some(7));
        let inventory = back.get_list("Inventory").expect("inventory");
        assert_eq!(inventory[0].get_int("Slot"), Some(5));
        assert_eq!(inventory[0].get_str("id"), Some("minecraft:stone"));
    }

    #[test]
    fn respawn_schema_matches_target_version_and_roundtrips() {
        let bedrock = compound([
            ("SpawnX", NbtTag::Int(-513)), ("SpawnY", NbtTag::Int(65)),
            ("SpawnZ", NbtTag::Int(31)), ("SpawnDimension", NbtTag::Int(1)),
            ("SpawnAngle", NbtTag::Float(90.0)), ("SpawnForced", NbtTag::Byte(1)),
        ]);
        for version in [3839, 4189, 4440, 4554, 4786, 4903, 5136] {
            let java = bedrock_to_java(&bedrock, [1, 2, 3, 4], version);
            if version < 4315 {
                assert_eq!(java.get_int("SpawnX"), Some(-513));
                assert_eq!(java.get_str("SpawnDimension"), Some("minecraft:the_nether"));
                assert!(java.get("respawn").is_none());
            } else {
                assert!(java.get("SpawnX").is_none());
                let spawn = java.get("respawn").expect("modern respawn");
                assert_eq!(spawn.get_i32_array("pos"), Some(&[-513, 65, 31][..]));
                assert_eq!(spawn.get_str("dimension"), Some("minecraft:the_nether"));
                if version >= 4548 {
                    assert_eq!(spawn.get_f64("yaw"), Some(90.0));
                    assert_eq!(spawn.get_f64("pitch"), Some(0.0));
                    assert!(spawn.get("angle").is_none());
                } else {
                    assert_eq!(spawn.get_f64("angle"), Some(90.0));
                }
            }
            let restored = java_to_bedrock(&java);
            assert_eq!(spawn_position(&restored), Some([-513, 65, 31]));
            assert_eq!(restored.get_int("SpawnDimension"), Some(1));
            assert_eq!(restored.get_f64("SpawnAngle"), Some(90.0));
        }
    }

    #[test]
    fn offhand_slot_mapping_is_bidirectional() {
        let be_item = {
            let mut item = match crate::item::write_bedrock_item(&crate::item::ItemStack {
                id: "minecraft:shield".to_string(),
                count: 1,
                ..crate::item::ItemStack::default()
            }) {
                NbtTag::Compound(entries) => entries,
                _ => IndexMap::new(),
            };
            item.insert("Slot".to_string(), NbtTag::Byte(BEDROCK_OFFHAND_SLOT as i8));
            NbtTag::Compound(item)
        };
        let je = bedrock_to_java(
            &compound([("Inventory", tag_list(vec![be_item]))]),
            [0, 0, 0, 0],
            4903,
        );
        let inventory = je.get_list("Inventory").expect("inventory");
        assert_eq!(inventory[0].get_int("Slot"), Some(i64::from(JAVA_OFFHAND_SLOT)));
    }
}
