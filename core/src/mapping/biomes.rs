//! Bedrock numeric biome ids and their Java biome identifiers.
//!
//! Generated from the MIT-licensed Chunker biome resolvers
//! (`BedrockBiomeIDResolver` / `JavaNamedBiomeResolver`) plus the documented
//! legacy-hill aliases that no longer exist as Java biome ids.

/// `(Java biome id without namespace, Bedrock biome id)`, sorted by Bedrock id.
pub const BE_BIOME_IDS: &[(&str, u32)] = &[
    ("ocean", 0),
    ("plains", 1),
    ("desert", 2),
    ("windswept_hills", 3),
    ("forest", 4),
    ("taiga", 5),
    ("swamp", 6),
    ("river", 7),
    ("nether_wastes", 8),
    ("the_end", 9),
    ("frozen_ocean", 10),
    ("frozen_river", 11),
    ("snowy_plains", 12),
    ("snowy_plains", 13),
    ("mushroom_fields", 14),
    ("mushroom_fields", 15),
    ("beach", 16),
    ("desert", 17),
    ("forest", 18),
    ("taiga", 19),
    ("windswept_hills", 20),
    ("jungle", 21),
    ("jungle", 22),
    ("sparse_jungle", 23),
    ("deep_ocean", 24),
    ("stony_shore", 25),
    ("snowy_beach", 26),
    ("birch_forest", 27),
    ("birch_forest", 28),
    ("dark_forest", 29),
    ("snowy_taiga", 30),
    ("snowy_taiga", 31),
    ("old_growth_pine_taiga", 32),
    ("old_growth_pine_taiga", 33),
    ("windswept_forest", 34),
    ("savanna", 35),
    ("savanna_plateau", 36),
    ("badlands", 37),
    ("wooded_badlands", 38),
    ("badlands", 39),
    ("warm_ocean", 40),
    ("warm_ocean", 41),
    ("lukewarm_ocean", 42),
    ("deep_lukewarm_ocean", 43),
    ("cold_ocean", 44),
    ("deep_cold_ocean", 45),
    ("frozen_ocean", 46),
    ("deep_frozen_ocean", 47),
    ("bamboo_jungle", 48),
    ("bamboo_jungle", 49),
    ("sunflower_plains", 129),
    ("desert", 130),
    ("windswept_gravelly_hills", 131),
    ("flower_forest", 132),
    ("taiga", 133),
    ("swamp", 134),
    ("ice_spikes", 140),
    ("jungle", 149),
    ("sparse_jungle", 151),
    ("old_growth_birch_forest", 155),
    ("old_growth_birch_forest", 156),
    ("dark_forest", 157),
    ("snowy_taiga", 158),
    ("old_growth_spruce_taiga", 160),
    ("old_growth_spruce_taiga", 161),
    ("windswept_gravelly_hills", 162),
    ("windswept_savanna", 163),
    ("windswept_savanna", 164),
    ("eroded_badlands", 165),
    ("wooded_badlands", 166),
    ("badlands", 167),
    ("soul_sand_valley", 178),
    ("crimson_forest", 179),
    ("warped_forest", 180),
    ("basalt_deltas", 181),
    ("jagged_peaks", 182),
    ("frozen_peaks", 183),
    ("snowy_slopes", 184),
    ("grove", 185),
    ("meadow", 186),
    ("lush_caves", 187),
    ("dripstone_caves", 188),
    ("stony_peaks", 189),
    ("deep_dark", 190),
    ("mangrove_swamp", 191),
    ("cherry_grove", 192),
    ("pale_garden", 193),
    ("sulfur_caves", 194),
    ("dappled_forest", 195),
    ("ice_caves", 196),
];

/// Java biome identifier for a Bedrock numeric biome id.
#[must_use]
pub fn java_biome_name(bedrock_id: u32) -> Option<&'static str> {
    BE_BIOME_IDS
        .iter()
        .find(|(_, id)| *id == bedrock_id)
        .map(|(name, _)| *name)
}

/// Bedrock numeric id for a Java biome identifier (with or without namespace).
#[must_use]
pub fn bedrock_biome_id(java_name: &str) -> Option<u32> {
    let short = java_name.strip_prefix("minecraft:").unwrap_or(java_name);
    // 10 is legacy_frozen_ocean. Current Java frozen_ocean targets 46.
    if short == "frozen_ocean" { return Some(46); }
    BE_BIOME_IDS
        .iter()
        .find(|(name, _)| *name == short)
        .map(|(_, id)| *id)
}

/// Modern section-format writers target 1.18 or later. A biome missing from the
/// target registry must not be serialized: vanilla can reject the WHOLE chunk.
/// Older editions have no exact counterparts; fallbacks describe a retained
/// habitat, not equivalent spawning, weather, generation, or visuals.
/// Release evidence and reproducible vanilla-jar checks: docs/biomes.md.
fn java_introduction(name: &str) -> (i32, &'static str) {
    match name {
        "deep_dark" => (3105, "dripstone_caves"),
        "mangrove_swamp" => (3105, "swamp"),
        "cherry_grove" => (3463, "meadow"),
        "pale_garden" => (4189, "dark_forest"),
        "sulfur_caves" => (4903, "dripstone_caves"),
        "dappled_forest" => (5023, "forest"),
        "ice_caves" => (5136, "frozen_peaks"),
        _ => (2860, "plains"),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Availability<T> {
    Exact(T),
    Approximate(T),
    Unknown,
}

pub(crate) fn for_java(id: u32, target_dv: i32) -> Availability<&'static str> {
    let Some(name) = java_biome_name(id) else { return Availability::Unknown };
    let (introduced, nearest) = java_introduction(name);
    if target_dv < introduced { return Availability::Approximate(nearest); }
    // Distinct historical Bedrock variants can collapse to one current Java habitat.
    if bedrock_biome_id(name) != Some(id) { return Availability::Approximate(name); }
    Availability::Exact(name)
}

/// The current writer targets stable Bedrock 1.26.60, with experiments off.
/// Ice Caves is experimental there and became vanilla in 1.26.70. End island
/// sub-biomes exist in Java but Bedrock has one End biome.
pub(crate) fn for_bedrock(name: &str) -> Availability<u32> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    match short {
        "ice_caves" => Availability::Approximate(183), // frozen_peaks
        "end_barrens" | "end_highlands" | "end_midlands" | "small_end_islands" => Availability::Approximate(9),
        _ => bedrock_biome_id(short).map_or(Availability::Unknown, Availability::Exact),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_biomes_round_trip() {
        for name in ["ocean", "plains", "desert", "the_end", "nether_wastes"] {
            let id = bedrock_biome_id(name).expect("biome id");
            assert_eq!(java_biome_name(id), Some(name));
        }
        assert_eq!(bedrock_biome_id("minecraft:plains"), Some(1));
    }
    /// Feed the real resolver's output to scripts/check_biome_catalog.py.
    /// Do not check a synthetic copy of the mapping implementation.
    #[test]
    #[ignore = "set WORLDPORT_BIOME_AUDIT to a disposable JSON file"]
    fn export_java_biome_targets() {
        use std::collections::{BTreeMap, BTreeSet};
        let path = std::env::var_os("WORLDPORT_BIOME_AUDIT").expect("WORLDPORT_BIOME_AUDIT");
        let versions: BTreeMap<String, i32> =
            serde_json::from_str(include_str!("../../../mappings/je_versions.json")).unwrap();
        let mut targets = BTreeMap::new();
        for (version, dv) in versions.into_iter().filter(|(_, dv)| *dv >= 2860) {
            let names: BTreeSet<_> = BE_BIOME_IDS.iter().map(|(_, id)| match for_java(*id, dv) {
                Availability::Exact(v) | Availability::Approximate(v) => v,
                Availability::Unknown => panic!("bundled id missing: {id}"),
            }).collect();
            targets.insert(version, names);
        }
        let file = std::fs::File::create_new(path).expect("use a fresh output path");
        serde_json::to_writer(file, &targets).unwrap();
    }

}
