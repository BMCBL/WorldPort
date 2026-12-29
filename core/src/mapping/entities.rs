//! Entity identifier translation between Java and Bedrock.
//!
//! Generated from the MIT-licensed Chunker entity type resolvers, which track
//! the vanilla identifier renames (boats, xp orbs, thrown items, ...).

/// `(Java id, Bedrock id)` for entity types whose identifiers differ.
pub const ENTITY_ALIASES: &[(&str, &str)] = &[
    ("minecraft:breeze_wind_charge", "minecraft:breeze_wind_charge_projectile"),
    ("minecraft:command_block_minecart", "minecraft:command_block_minecart"),
    ("minecraft:end_crystal", "minecraft:ender_crystal"),
    ("minecraft:evoker", "minecraft:evocation_illager"),
    ("minecraft:experience_bottle", "minecraft:xp_bottle"),
    ("minecraft:experience_orb", "minecraft:xp_orb"),
    ("minecraft:eye_of_ender", "minecraft:eye_of_ender_signal"),
    ("minecraft:firework_rocket", "minecraft:fireworks_rocket"),
    ("minecraft:fishing_bobber", "minecraft:fishing_hook"),
    ("minecraft:oak_boat", "minecraft:boat"),
    ("minecraft:oak_chest_boat", "minecraft:chest_boat"),
    ("minecraft:potion", "minecraft:splash_potion"),
    ("minecraft:snow_golem", "minecraft:snow_golem"),
    ("minecraft:trident", "minecraft:thrown_trident"),
    ("minecraft:tropical_fish", "minecraft:tropicalfish"),
    ("minecraft:villager", "minecraft:villager_v2"),
    ("minecraft:iron_golem", "minecraft:iron_golem"),
    ("minecraft:vindicator", "minecraft:vindicator"),
    ("minecraft:wind_charge", "minecraft:wind_charge_projectile"),
    ("minecraft:zombie_villager", "minecraft:zombie_villager_v2"),
    ("minecraft:zombified_piglin", "minecraft:zombie_pigman"),
];

/// Java entities that Bedrock has no entity for.
///
/// Fangs are a damage source in Bedrock, not an entity, so writing an identifier
/// for them produced an id nothing defines and the entity vanished anyway - with
/// no trace in the report. They are dropped and counted instead.
pub const NO_BEDROCK_ENTITY: &[&str] = &[
    "minecraft:evocation_fangs",
    "minecraft:evoker_fangs",
];

/// Whether a Java entity exists in Bedrock at all.
#[must_use]
pub fn has_bedrock_entity(java: &str) -> bool {
    let short = java.strip_prefix("minecraft:").unwrap_or(java);
    let full = format!("minecraft:{short}");
    !NO_BEDROCK_ENTITY.contains(&full.as_str())
}

/// Bedrock identifier for a Java entity id (identity when unchanged).
#[must_use]
pub fn entity_to_bedrock(java: &str) -> String {
    let short = java.strip_prefix("minecraft:").unwrap_or(java);
    let full = format!("minecraft:{short}");
    ENTITY_ALIASES
        .iter()
        .find(|(source, _)| *source == full)
        .map(|(_, target)| (*target).to_string())
        .unwrap_or(full)
}

/// Java identifier for a Bedrock entity id (identity when unchanged).
#[must_use]
pub fn entity_to_java(bedrock: &str) -> String {
    let short = bedrock.strip_prefix("minecraft:").unwrap_or(bedrock);
    let full = format!("minecraft:{short}");
    match full.as_str() {
        "minecraft:commandblock_minecart" => return "minecraft:command_block_minecart".to_string(),
        "minecraft:snowman" => return "minecraft:snow_golem".to_string(),
        "minecraft:villager_golem" => return "minecraft:iron_golem".to_string(),
        "minecraft:vindication_illager" => return "minecraft:vindicator".to_string(),
        "minecraft:wither_skull_dangerous" => return "minecraft:wither_skull".to_string(),
        _ => {}
    }
    ENTITY_ALIASES
        .iter()
        .find(|(_, target)| *target == full)
        .map(|(source, _)| (*source).to_string())
        .unwrap_or(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_known_entities() {
        assert_eq!(entity_to_bedrock("minecraft:experience_orb"), "minecraft:xp_orb");
        assert_eq!(entity_to_bedrock("minecraft:oak_boat"), "minecraft:boat");
        assert_eq!(entity_to_java("minecraft:xp_orb"), "minecraft:experience_orb");
        assert_eq!(entity_to_bedrock("minecraft:zombie"), "minecraft:zombie");
    }
}
