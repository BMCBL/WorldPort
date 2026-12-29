//! Entity translation between Java and Bedrock.
//!
//! Identifiers come from [`crate::mapping::entities`]. Position and motion are
//! doubles in Java and floats in Bedrock; equipment lists become Bedrock's
//! `Mainhand`/`Offhand`/`Armor` slots; status effects move between Java's string
//! ids and Bedrock's numeric ids. Everything else is copied when both editions
//! use the same field name, and reported when it cannot be expressed.

use indexmap::IndexMap;

use bedrock_nbt::NbtTag;

use crate::item::{read_bedrock_item, read_java_item, write_bedrock_item, write_java_item};
use crate::mapping::effects::{effect_id, effect_name};
use crate::mapping::entities::{entity_to_bedrock, entity_to_java};
use crate::nbt::{NbtExt, TagValue, compound, empty_compound, tag_list, tag_string};
use crate::report::{ReportBuilder, WarningCode};

mod falling_block;
pub mod villager;
use crate::mapping::BlockMapper;

/// Fields copied between editions without translation.
const SHARED_FIELDS: &[&str] = &[
    "Silent",
    "NoGravity",
    "Invulnerable",
    "PersistenceRequired",
    "Glowing",
    "Fire",
    "Air",
    "FallDistance",
    "OnGround",
    "Saddle",
    "Tame",
    "Owner",
    "Leash",
    "Sheared",
    "Color",
    "Variant",
    "CollarColor",
    "Trusting",
    "Sitting",
    "EatingHaystack",
    "ChestedHorse",
    "Angry",
    "Strength",
    "ItemRotation",
    "ItemDropChance",
    "Facing",
    "Direction",
    "Motive",
    "ExplosionRadius",
    "Fuse",
    "poke",
    "Offers",
    "CanPickUpLoot",
    "LeftHanded",
];

/// Java-only entity fields that must not be copied to Bedrock.
const JAVA_ONLY: &[&str] = &[
    "id",
    "UUID",
    "WorldUUIDMost",
    "WorldUUIDLeast",
    "Pos",
    "Motion",
    "ArmorItems",
    "HandItems",
    "active_effects",
    "ActiveEffects",
    "Age",
    "CustomName",
    "CustomNameVisible",
    "Health",
    "Item",
    "Equipment",
    "equipment",
    "attributes",
    "Attributes",
    "Brain",
    "Memories",
    "needsFirstTick",
    "DataVersion",
    "PortalCooldown",
    "VillagerData",
];

/// Bedrock-only entity fields that must not be copied to Java.
const BEDROCK_ONLY: &[&str] = &[
    "identifier",
    "internalComponents",
    "definitions",
    "InternalComponents",
    "UniqueID",
    "Pos",
    "Motion",
    "Armor",
    "Mainhand",
    "Offhand",
    "ActiveEffects",
    "IsBaby",
    "CustomName",
    "CustomNameVisible",
    "Health",
    "Item",
    "BoundingBox",
    "CanClimb",
    "CanShowName",
    "IsAutonomous",
    "IsPersistent",
    "IsShaking",
    "LimitedLife",
    "Surface",
    "buoyancy",
    "TargetID",
    "VillagerV2",
    "Attributes",
    "ItemInHand",
    "Offers",
];

/// Converts a Java entity into a Bedrock entity payload.
///
/// `uid` becomes `UniqueID` and must be unique per world.
#[must_use]
pub fn java_to_bedrock(je: &NbtTag, uid: i64, report: &mut ReportBuilder, mapper: &BlockMapper) -> Option<NbtTag> {
    let je_id = je.get_str("id")?;
    if !crate::mapping::is_vanilla(je_id) {
        report.warn(
            WarningCode::Pruned,
            je_id.to_string(),
            format!("non-vanilla entity {je_id} was pruned"),
        );
        return None;
    }
    if !crate::mapping::entities::has_bedrock_entity(je_id) {
        // No Bedrock entity exists for this type, so there is nothing to write.
        report.warn(
            crate::report::WarningCode::UnsupportedFeature,
            je_id.to_string(),
            format!("{je_id} has no Bedrock entity and was dropped"),
        );
        return None;
    }
    let be_id = entity_to_bedrock(je_id);
    let mut out = IndexMap::new();
    let falling=be_id=="minecraft:falling_block";
    if falling { falling_block::to_bedrock(je,&mut out,mapper,report)?; }
    out.insert("identifier".to_string(), tag_string(be_id.clone()));
    out.insert("UniqueID".to_string(), NbtTag::Long(uid));
    out.insert(
        "definitions".to_string(),
        tag_list(Vec::new()),
    );
    if let Some(pos) = je.get_list("Pos") {
        out.insert("Pos".to_string(), float_list(pos));
    }
    if let Some(motion) = je.get_list("Motion") {
        out.insert("Motion".to_string(), float_list(motion));
    }
    if let Some(rotation) = je.get_list("Rotation") {
        out.insert("Rotation".to_string(), NbtTag::List(rotation.to_vec()));
    }
    if let Some(health) = je.get("Health") {
        out.insert("Health".to_string(), health.clone());
    }
    if let Some(name) = je.get_str("CustomName") {
        out.insert(
            "CustomName".to_string(),
            tag_string(crate::item::plain_text(name)),
        );
    }
    if let Some(visible) = je.get("CustomNameVisible") {
        out.insert("CustomNameVisible".to_string(), visible.clone());
    }
    if let Some(age) = je.get_int("Age") {
        out.insert("Age".to_string(), NbtTag::Short(i16::try_from(age).unwrap_or(0)));
        if age < 0 {
            out.insert("IsBaby".to_string(), NbtTag::Byte(1));
        }
    }
    if let Some(items) = je.get_list("HandItems") {
        // Java order: main hand, off hand. Real Bedrock saves store each hand as a
        // one-element list, so follow that shape.
        if let Some(main) = items.first()
            && let Some(stack) = read_java_item(main)
        {
            out.insert(
                "Mainhand".to_string(),
                tag_list(vec![write_bedrock_item(&stack)]),
            );
        }
        if let Some(off) = items.get(1)
            && let Some(stack) = read_java_item(off)
        {
            out.insert(
                "Offhand".to_string(),
                tag_list(vec![write_bedrock_item(&stack)]),
            );
        }
    }
    if let Some(equipment) = je.get("equipment") {
        for (slot, key) in [("mainhand", "Mainhand"), ("offhand", "Offhand")] {
            if let Some(stack) = equipment.get(slot).and_then(read_java_item) {
                out.insert(key.to_string(), tag_list(vec![write_bedrock_item(&stack)]));
            }
        }
        let armor: Vec<_> = ["head", "chest", "legs", "feet"].iter()
            .map(|slot| equipment.get(slot).and_then(read_java_item)
                .map_or_else(empty_compound, |item| write_bedrock_item(&item))).collect();
        out.insert("Armor".to_string(), tag_list(armor));
    } else if let Some(items) = je.get_list("ArmorItems")
        && let Ok(armor) = armor_list(items)
    {
        out.insert("Armor".to_string(), armor);
    }
    if let Some(item) = je.get("Item")
        && let Some(stack) = read_java_item(item)
    {
        out.insert("Item".to_string(), write_bedrock_item(&stack));
    }
    if let Some(effects) = read_java_effects(je) {
        out.insert("ActiveEffects".to_string(), effects);
    }

    for field in SHARED_FIELDS {
        if let Some(value) = je.get(field)
            && !out.contains_key(*field)
        {
            out.insert((*field).to_string(), value.clone());
        }
    }
    for (key, value) in je.as_compound().into_iter().flatten() {
        if (falling && falling_block::JAVA_KEYS.contains(&key.as_str())) || JAVA_ONLY.contains(&key.as_str())
            || SHARED_FIELDS.contains(&key.as_str())
            || out.contains_key(key)
        {
            continue;
        }
        // Copy remaining scalar/list fields; nested Bedrock-incompatible shapes
        // are reported so the conversion summary is honest.
        match value {
            NbtTag::Compound(_) => {
                report.warn(
                    WarningCode::DroppedField,
                    key.clone(),
                    format!("entity field {key} is a compound with different shapes per edition"),
                );
            }
            _ => {
                out.insert(key.clone(), value.clone());
            }
        }
    }

    // Bedrock links the actor record to its storage key; UniqueID is a separate
    // runtime id, as observed in vanilla saves.
    let storage_key = uid.to_be_bytes().to_vec();
    out.insert(
        "internalComponents".to_string(),
        compound([(
            "EntityStorageKeyComponent",
            compound([("StorageKey", NbtTag::ByteString(storage_key))]),
        )]),
    );
    if let Some(attributes) = write_bedrock_attributes(je) {
        out.insert("Attributes".to_string(), attributes);
    }

    if let Some(villager) = je.get("VillagerData") {
        // Bedrock identifies profession and type by number, so the string ids
        // have to be translated; an unknown id is reported instead of silently
        // turning the villager into an unemployed one.
        let profession = villager.get_str("profession").unwrap_or("minecraft:none");
        match villager::skin_id_from_profession(profession) {
            Some(skin_id) => {
                out.insert("SkinID".to_string(), NbtTag::Int(skin_id));
            }
            None => villager::report_unknown_profession(-1, report),
        }
        if let Some(villager_type) = villager.get_str("type")
            && let Some(mark_variant) = villager::mark_variant_from_villager_type(villager_type)
        {
            out.insert("MarkVariant".to_string(), NbtTag::Int(mark_variant));
        }
        if let Some(level) = villager.get_int("level") {
            out.insert("TradeTier".to_string(), NbtTag::Int(villager::trade_tier(level)));
        }
        report.warn(
            WarningCode::Lossy,
            "villager-trades",
            format!(
                "villager profession {profession} is carried over as SkinID;                  Bedrock re-derives the trade offers from its own trade tables"
            ),
        );
    }
    report.counters().entities += 1;
    Some(NbtTag::Compound(out))
}

/// Converts a Bedrock entity payload into a Java entity.
#[must_use]
pub fn bedrock_to_java(be: &NbtTag, report: &mut ReportBuilder, data_version: i32, mapper: &BlockMapper) -> Option<NbtTag> {
    let identifier = be.get_str("identifier")?;
    if !crate::mapping::is_vanilla(identifier) {
        report.warn(
            WarningCode::Pruned,
            identifier.to_string(),
            format!("non-vanilla entity {identifier} was pruned"),
        );
        return None;
    }
    let je_id = if data_version >= 5023 && identifier == "minecraft:splash_potion" {
        "minecraft:splash_potion".to_string()
    } else if identifier == "minecraft:lingering_potion" && data_version < 5023 {
        "minecraft:potion".to_string()
    } else {
        entity_to_java(identifier)
    };
    let mut out = IndexMap::new();
    let falling=je_id=="minecraft:falling_block";
    if falling { falling_block::to_java(be,&mut out,mapper,data_version,report)?; }
    out.insert("id".to_string(), tag_string(je_id.clone()));
    if let Some(pos) = be.get_list("Pos") {
        out.insert("Pos".to_string(), double_list(pos));
    }
    if let Some(motion) = be.get_list("Motion") {
        out.insert("Motion".to_string(), double_list(motion));
    }
    if let Some(rotation) = be.get_list("Rotation") {
        out.insert("Rotation".to_string(), NbtTag::List(rotation.to_vec()));
    }
    if let Some(health) = be.get("Health") {
        out.insert("Health".to_string(), health.clone());
    }
    if let Some(name) = be.get_str("CustomName") {
        out.insert(
            "CustomName".to_string(),
            tag_string(if data_version >= 4318 { name.to_string() } else { crate::item::json_text(name) }),
        );
    }
    if let Some(visible) = be.get("CustomNameVisible") {
        out.insert("CustomNameVisible".to_string(), visible.clone());
    }
    if be.get_bool("IsBaby").unwrap_or(false) {
        out.insert("Age".to_string(), NbtTag::Int(-24000));
    }
    if data_version >= 4318 {
        let mut equipment = IndexMap::new();
        for (be_slot, je_slot) in [("Mainhand", "mainhand"), ("Offhand", "offhand")] {
            if let Some(stack) = read_bedrock_hand(be.get(be_slot)) {
                equipment.insert(je_slot.to_string(), write_java_item(&stack, data_version));
            }
        }
        if let Some(armor) = be.get_list("Armor") {
            for (index, entry) in armor.iter().enumerate().take(4) {
                if let Some(stack) = read_bedrock_item(entry) {
                    let slot = ["head", "chest", "legs", "feet"][index];
                    equipment.insert(slot.to_string(), write_java_item(&stack, data_version));
                }
            }
        }
        if !equipment.is_empty() {
            out.insert("equipment".to_string(), NbtTag::Compound(equipment));
        }
    } else {
        if be.get("Mainhand").is_some() || be.get("Offhand").is_some() {
            let hands = ["Mainhand", "Offhand"].iter().map(|key| {
                read_bedrock_hand(be.get(key)).map_or_else(empty_compound, |stack| write_java_item(&stack, data_version))
            }).collect();
            out.insert("HandItems".to_string(), tag_list(hands));
        }
        if let Some(armor) = be.get_list("Armor") {
            let items = (0..4).rev().map(|index| armor.get(index).and_then(read_bedrock_item)
                .map_or_else(empty_compound, |stack| write_java_item(&stack, data_version))).collect();
            out.insert("ArmorItems".to_string(), tag_list(items));
        }
    }
    // ThrowableItemProjectile uses Item in Java; preserve the source item when
    // the Bedrock projectile stores it in ItemInHand instead.
    if matches!(je_id.as_str(), "minecraft:snowball" | "minecraft:egg" | "minecraft:ender_pearl" |
        "minecraft:experience_bottle" | "minecraft:potion" | "minecraft:splash_potion" | "minecraft:lingering_potion") {
        if let Some(stack) = be.get("ItemInHand").and_then(read_bedrock_item) {
            out.insert("Item".to_string(), write_java_item(&stack, data_version));
        }
    } else if be.get("ItemInHand").and_then(read_bedrock_item).is_some() {
        report.warn(WarningCode::DroppedField, "ItemInHand", "entity-specific ItemInHand has no proven Java equivalent");
    }
    if let Some(item) = be.get("Item")
        && let Some(stack) = read_bedrock_item(item)
    {
        out.insert("Item".to_string(), write_java_item(&stack, data_version));
    }
    if !out.contains_key("Health")
        && let Some(health) = bedrock_health(be)
    {
        out.insert("Health".to_string(), NbtTag::Float(health));
    }
    if let Some(attributes) = write_java_attributes(be, report, data_version) {
        out.insert(if data_version >= 4080 { "attributes" } else { "Attributes" }.to_string(), attributes);
    }
    if let Some(absorption) = be.get_list("Attributes").and_then(|list| list.iter().find(|a| a.get_str("Name") == Some("minecraft:absorption"))).and_then(|a| a.get_f64("Current")) {
        out.insert("AbsorptionAmount".to_string(), NbtTag::Float(absorption as f32));
    }
    if data_version >= crate::item::COMPONENTS_DATA_VERSION {
        if let Some(effects) = write_java_effects(be) {
            out.insert("active_effects".to_string(), effects);
        }
    } else if let Some(effects) = write_legacy_effects(be) {
        out.insert("ActiveEffects".to_string(), effects);
    }
    // Villagers: Bedrock numbers the profession and type, Java names them.
    if identifier.starts_with("minecraft:villager") || identifier == "minecraft:wandering_trader" {
        if let Some(villager_data) = villager_data(be, report) {
            out.insert("VillagerData".to_string(), villager_data);
        }
    }
    // Java needs a UUID; derive a stable one from the Bedrock UniqueID.
    if let Some(uid) = be.get_int("UniqueID") {
        let bytes = uid.to_be_bytes();
        out.insert(
            "UUID".to_string(),
            NbtTag::IntArray(vec![
                i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                i32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
                0,
                0,
            ]),
        );
    }

    for field in SHARED_FIELDS {
        if let Some(value) = be.get(field)
            && !out.contains_key(*field)
        {
            out.insert((*field).to_string(), value.clone());
        }
    }
    for (key, value) in be.as_compound().into_iter().flatten() {
        if (falling && matches!(key.as_str(),"FallingBlock"|"Time")) || BEDROCK_ONLY.contains(&key.as_str())
            || SHARED_FIELDS.contains(&key.as_str())
            || out.contains_key(key)
        {
            continue;
        }
        match value {
            NbtTag::Compound(_) => {
                report.warn(
                    WarningCode::DroppedField,
                    key.clone(),
                    format!("entity field {key} is a compound with different shapes per edition"),
                );
            }
            _ => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    report.counters().entities += 1;
    Some(NbtTag::Compound(out))
}

/// Reads a Bedrock hand slot, which vanilla saves store as a one-element list
/// while other writers use a bare compound.
fn read_bedrock_hand(value: Option<&NbtTag>) -> Option<crate::item::ItemStack> {
    match value? {
        NbtTag::List(items) => items.first().and_then(read_bedrock_item),
        other => read_bedrock_item(other),
    }
}

/// Health from Bedrock's attribute list (mobs do not store `Health` directly).
fn bedrock_health(be: &NbtTag) -> Option<f32> {
    let attributes = be.get_list("Attributes")?;
    for attribute in attributes {
        if attribute.get_str("Name") == Some("minecraft:health") {
            let current = attribute
                .get_f64("Current")
                .or_else(|| attribute.get_f64("Base"))?;
            return Some(current as f32);
        }
    }
    None
}

/// Java attributes (new `attributes` list or legacy `Attributes`) → Bedrock list.
fn write_bedrock_attributes(je: &NbtTag) -> Option<NbtTag> {
    let list = je
        .get_list("attributes")
        .or_else(|| je.get_list("Attributes"))?;
    let mut out = Vec::new();
    for attribute in list {
        let Some(name) = attribute.get_str("id").or_else(|| attribute.get_str("Name")) else {
            continue;
        };
        let base = attribute
            .get_f64("base")
            .or_else(|| attribute.get_f64("Base"))
            .unwrap_or(0.0);
        let simple = name.strip_prefix("minecraft:").unwrap_or(name).strip_prefix("generic.")
            .unwrap_or(name.strip_prefix("minecraft:").unwrap_or(name));
        let be_name = match simple {
            "max_health" => "minecraft:health",
            "movement_speed" => "minecraft:movement",
            "attack_damage" => "minecraft:attack_damage",
            "follow_range" => "minecraft:follow_range",
            "knockback_resistance" => "minecraft:knockback_resistance",
            "luck" => "minecraft:luck",
            "jump_strength" | "horse.jump_strength" => "minecraft:horse.jump_strength",
            _ => continue,
        };
        let mut entry = IndexMap::new();
        entry.insert("Name".to_string(), tag_string(be_name));
        entry.insert("Base".to_string(), NbtTag::Float(base as f32));
        entry.insert("Current".to_string(), NbtTag::Float(base as f32));
        entry.insert("DefaultMax".to_string(), NbtTag::Float(base.max(0.0) as f32 + 1024.0));
        entry.insert("DefaultMin".to_string(), NbtTag::Float(0.0));
        entry.insert("Max".to_string(), NbtTag::Float(base.max(0.0) as f32 + 1024.0));
        entry.insert("Min".to_string(), NbtTag::Float(0.0));
        out.push(NbtTag::Compound(entry));
    }
    if out.is_empty() {
        return None;
    }
    // Java stores current health separately; carry it into the health attribute.
    if let Some(health) = je.get_f64("Health")
        && let Some(entry) = out.iter_mut().find(|entry| {
            entry.get_str("Name") == Some("minecraft:health")
        })
    {
        entry.set("Current", NbtTag::Float(health as f32));
    }
    Some(tag_list(out))
}

/// Bedrock attributes → Java `attributes` list.
fn write_java_attributes(be: &NbtTag, report: &mut ReportBuilder, data_version: i32) -> Option<NbtTag> {
    let list = be.get_list("Attributes")?;
    let entries: Vec<NbtTag> = list.iter().filter_map(|attribute| {
        let name = attribute.get_str("Name")?;
        // Semantic equivalents confirmed by Java's attribute registry. In
        // particular lava/underwater speed have different meanings from the
        // Java water_movement_efficiency multiplier and cannot be copied.
        let modern = match name {
            "minecraft:health" => "max_health",
            "minecraft:movement" => "movement_speed",
            "minecraft:attack_damage" => "attack_damage",
            "minecraft:follow_range" => "follow_range",
            "minecraft:knockback_resistance" => "knockback_resistance",
            "minecraft:luck" => "luck",
            "minecraft:horse.jump_strength" => "jump_strength",
            "minecraft:absorption" => return None,
            _ => {
                report.warn(WarningCode::DroppedField, name, "Bedrock attribute has no verified Java equivalent");
                return None;
            }
        };
        let base = attribute.get_f64("Base").or_else(|| attribute.get_f64("Current"))?;
        if !base.is_finite() { return None; }
        if data_version >= 4080 {
            Some(compound([("id", tag_string(format!("minecraft:{modern}"))), ("base", NbtTag::Double(base))]))
        } else {
            let legacy = if modern == "jump_strength" { "minecraft:horse.jump_strength".to_string() }
                else { format!("minecraft:generic.{modern}") };
            Some(compound([("Name", tag_string(legacy)), ("Base", NbtTag::Double(base))]))
        }
    }).collect();
    (!entries.is_empty()).then(|| tag_list(entries))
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

fn armor_list(items: &[NbtTag]) -> Result<NbtTag, ()> {
    let converted: Vec<NbtTag> = (0..4).rev()
        .map(|index| items.get(index).and_then(read_java_item)
            .map_or_else(empty_compound, |stack| write_bedrock_item(&stack)))
        .collect();
    Ok(tag_list(converted))
}

fn read_java_effects(je: &NbtTag) -> Option<NbtTag> {
    let list = je
        .get_list("active_effects")
        .or_else(|| je.get_list("ActiveEffects"))?;
    let mut effects = Vec::new();
    for effect in list {
        let id = effect
            .get_str("id")
            .and_then(effect_id)
            .or_else(|| effect.get_int("Id").and_then(|id| u16::try_from(id).ok()));
        let Some(id) = id else {
            continue;
        };
        let mut entry = IndexMap::new();
        entry.insert("Id".to_string(), NbtTag::Byte(i8::try_from(id).unwrap_or(0)));
        entry.insert(
            "Amplifier".to_string(),
            NbtTag::Byte(effect.get_int("amplifier").or_else(|| effect.get_int("Amplifier")).unwrap_or(0) as i8),
        );
        entry.insert(
            "Duration".to_string(),
            NbtTag::Int(effect.get_int("duration").or_else(|| effect.get_int("Duration")).unwrap_or(0) as i32),
        );
        effects.push(NbtTag::Compound(entry));
    }
    (!effects.is_empty()).then(|| tag_list(effects))
}

fn write_legacy_effects(be: &NbtTag) -> Option<NbtTag> {
    let list = be.get_list("ActiveEffects")?;
    let entries: Vec<NbtTag> = list
        .iter()
        .filter_map(|effect| {
            let id = effect.get_int("Id")?;
            Some(compound([
                ("Id", NbtTag::Byte(i8::try_from(id).unwrap_or(0))),
                (
                    "Amplifier",
                    NbtTag::Byte(effect.get_int("Amplifier").unwrap_or(0) as i8),
                ),
                (
                    "Duration",
                    NbtTag::Int(effect.get_int("Duration").unwrap_or(0) as i32),
                ),
            ]))
        })
        .collect();
    (!entries.is_empty()).then(|| tag_list(entries))
}

fn write_java_effects(be: &NbtTag) -> Option<NbtTag> {
    let list = be.get_list("ActiveEffects")?;
    let mut effects = Vec::new();
    for effect in list {
        let Some(id) = effect
            .get_int("Id")
            .and_then(|id| u16::try_from(id).ok())
            .and_then(effect_name)
        else {
            continue;
        };
        effects.push(compound([
            ("id", tag_string(id)),
            (
                "amplifier",
                NbtTag::Int(effect.get_int("Amplifier").unwrap_or(0) as i32),
            ),
            (
                "duration",
                NbtTag::Int(effect.get_int("Duration").unwrap_or(0) as i32),
            ),
            ("show_particles", NbtTag::Byte(1)),
            ("show_icon", NbtTag::Byte(1)),
            ("ambient", NbtTag::Byte(0)),
        ]));
    }
    (!effects.is_empty()).then(|| tag_list(effects))
}

/// Extracts the chunk position an entity belongs to from its `Pos`.
#[must_use]
pub fn chunk_of(nbt: &NbtTag) -> Option<(i32, i32)> {
    let pos = nbt.get_list("Pos")?;
    let x = pos.first()?.as_f64_value()?;
    let z = pos.get(2)?.as_f64_value()?;
    Some((
        (x.floor() as i32) >> 4,
        (z.floor() as i32) >> 4,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapper() -> BlockMapper {
        BlockMapper::new(crate::mapping::JavaCatalog::bundled("26.4").unwrap().to_catalog(),crate::mapping::bedrock_catalog())
    }

    fn report() -> ReportBuilder {
        ReportBuilder::new("java", "bedrock", "test", "test")
    }

    #[test]
    fn zombie_with_equipment_round_trips() {
        let je = compound([
            ("id", tag_string("minecraft:zombie")),
            (
                "Pos",
                tag_list(vec![
                    NbtTag::Double(10.5),
                    NbtTag::Double(64.0),
                    NbtTag::Double(-3.25),
                ]),
            ),
            (
                "Motion",
                tag_list(vec![NbtTag::Double(0.0), NbtTag::Double(-0.08), NbtTag::Double(0.0)]),
            ),
            ("Rotation", tag_list(vec![NbtTag::Float(90.0), NbtTag::Float(0.0)])),
            ("Health", NbtTag::Float(20.0)),
            ("Age", NbtTag::Int(-24000)),
            (
                "HandItems",
                tag_list(vec![
                    crate::item::write_java_item(
                        &crate::item::ItemStack {
                            id: "minecraft:iron_sword".to_string(),
                            count: 1,
                            ..crate::item::ItemStack::default()
                        },
                        4903,
                    ),
                    empty_compound(),
                ]),
            ),
            (
                "ArmorItems",
                tag_list(vec![
                    empty_compound(), empty_compound(), empty_compound(),
                    crate::item::write_java_item(
                        &crate::item::ItemStack {
                            id: "minecraft:iron_helmet".to_string(),
                            count: 1,
                            ..crate::item::ItemStack::default()
                        },
                        4903,
                    ),
                ]),
            ),
        ]);
        let mut report = report();
        let be = java_to_bedrock(&je, 42, &mut report, &mapper()).expect("entity converts");
        assert_eq!(be.get_str("identifier"), Some("minecraft:zombie"));
        assert_eq!(be.get_int("UniqueID"), Some(42));
        assert_eq!(be.get_bool("IsBaby"), Some(true));
        // Bedrock saves store each hand as a one-element list.
        let bedrock_nbt::NbtTag::List(mainhand) = be.get("Mainhand").expect("mainhand") else {
            panic!("mainhand must be a list");
        };
        assert_eq!(mainhand[0].get_str("Name"), Some("minecraft:iron_sword"));
        let NbtTag::List(armor) = be.get("Armor").expect("armor list") else {
            panic!("armor must be a list");
        };
        assert_eq!(armor.len(), 4);
        assert_eq!(
            armor[0].get_str("Name"),
            Some("minecraft:iron_helmet")
        );
        let back = bedrock_to_java(&be, &mut report, 4903, &mapper()).expect("entity returns");
        assert_eq!(back.get_str("id"), Some("minecraft:zombie"));
        let pos = back.get_list("Pos").expect("pos");
        assert_eq!(pos[0].as_f64_value(), Some(10.5));
        assert_eq!(back.get_int("Age"), Some(-24000));
        assert_eq!(
            back.get("equipment")
                .and_then(|equipment| equipment.get("mainhand"))
                .and_then(|item| item.get_str("id")),
            Some("minecraft:iron_sword")
        );
    }

    #[test]
    fn modern_entity_attributes_keep_only_semantic_equivalents() {
        let mut report = report();
        let attributes = [("minecraft:health", 20.0), ("minecraft:movement", 0.25),
            ("minecraft:absorption", 2.0), ("minecraft:underwater_movement", 0.1),
            ("minecraft:lava_movement", 0.05)]
            .into_iter().map(|(name, base)| compound([("Name", tag_string(name)),
                ("Base", NbtTag::Float(base)), ("Current", NbtTag::Float(base))])).collect();
        let entity = compound([("identifier", tag_string("minecraft:zombie")), ("Attributes", tag_list(attributes))]);
        let converted = bedrock_to_java(&entity, &mut report, 5136, &mapper()).unwrap();
        let attrs = converted.get_list("attributes").unwrap();
        assert_eq!(attrs.len(), 2);
        assert_eq!(attrs[0].get_str("id"), Some("minecraft:max_health"));
        assert_eq!(attrs[1].get_str("id"), Some("minecraft:movement_speed"));
        assert_eq!(converted.get_f64("AbsorptionAmount"), Some(2.0));
        assert!(converted.get("Attributes").is_none());
    }
    #[test]
    fn experience_orb_uses_bedrock_identifier() {
        let je = compound([
            ("id", tag_string("minecraft:experience_orb")),
            ("Pos", tag_list(vec![NbtTag::Double(0.0), NbtTag::Double(64.0), NbtTag::Double(0.0)])),
        ]);
        let be = java_to_bedrock(&je, 7, &mut report(), &mapper()).expect("orb converts");
        assert_eq!(be.get_str("identifier"), Some("minecraft:xp_orb"));
    }

    #[test]
    fn legacy_targets_write_numeric_effects() {
        let be = compound([
            ("identifier", tag_string("minecraft:zombie")),
            (
                "ActiveEffects",
                tag_list(vec![compound([
                    ("Id", NbtTag::Byte(1)),
                    ("Amplifier", NbtTag::Byte(0)),
                    ("Duration", NbtTag::Int(200)),
                ])]),
            ),
        ]);
        let legacy = bedrock_to_java(&be, &mut report(), 3700, &mapper()).expect("legacy entity");
        assert!(legacy.get("active_effects").is_none());
        assert_eq!(
            legacy
                .get_list("ActiveEffects")
                .and_then(|effects| effects.first())
                .and_then(|effect| effect.get_int("Id")),
            Some(1)
        );
        let modern = bedrock_to_java(&be, &mut report(), 4903, &mapper()).expect("modern entity");
        assert_eq!(
            modern
                .get_list("active_effects")
                .and_then(|effects| effects.first())
                .and_then(|effect| effect.get_str("id")),
            Some("minecraft:speed")
        );
    }

    #[test]
    fn chunk_of_uses_block_position() {
        let nbt = compound([(
            "Pos",
            tag_list(vec![NbtTag::Double(-1.0), NbtTag::Double(64.0), NbtTag::Double(33.0)]),
        )]);
        assert_eq!(chunk_of(&nbt), Some((-1, 2)));
    }
}

/// Builds Java `VillagerData` from a Bedrock villager payload.
///
/// Returns `None` for non-villagers. An unrecognised `SkinID` keeps the villager
/// unemployed (`minecraft:none`) and reports it, because writing a guessed
/// profession would give the villager a workstation claim it cannot honour.
fn villager_data(be: &NbtTag, report: &mut ReportBuilder) -> Option<NbtTag> {
    let skin_id = be
        .get_int("SkinID")
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or(0);
    let profession = match villager::profession_from_skin_id(skin_id) {
        Some(profession) => profession,
        None => {
            villager::report_unknown_profession(skin_id, report);
            "minecraft:none"
        }
    };
    let mark_variant = be
        .get_int("MarkVariant")
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or(0);
    let villager_type =
        villager::villager_type_from_mark_variant(mark_variant).unwrap_or("minecraft:plains");
    let level = be
        .get_int("TradeTier")
        .map_or(1, villager::villager_level);
    Some(compound([
        ("profession", tag_string(profession)),
        ("type", tag_string(villager_type)),
        ("level", NbtTag::Int(level)),
    ]))
}
