//! Legacy Bedrock block families.
//!
//! Worlds older than the flattened block ids store variants in a single id plus
//! a type property (`planks` + `wood_type`, `monster_egg` + `monster_egg_stone_type`,
//! ...). These rules map them onto the modern Java names.

use super::{
    MappedState, bool_str, button_to_java, cardinal_legacy_from_number, namespaced,
    weirdo_direction_from_number,
};
use std::collections::BTreeMap;

/// Wood value used by the legacy `planks`/`log`/`leaves` families.
fn legacy_wood(value: &str) -> Option<&'static str> {
    match value {
        "oak" => Some("oak"),
        "spruce" => Some("spruce"),
        "birch" => Some("birch"),
        "jungle" => Some("jungle"),
        "acacia" => Some("acacia"),
        "dark_oak" | "big_oak" => Some("dark_oak"),
        _ => None,
    }
}

/// Material names from the Bedrock pre-flattening slab families.
/// Keep the family-specific keys: the same spelling can belong to different palettes.
const STONE_SLABS: &[&[(&str, &str)]] = &[
    &[
        ("brick", "brick"),
        ("smooth_stone", "smooth_stone"),
        ("nether_brick", "nether_brick"),
        ("sandstone", "sandstone"),
        ("stone_brick", "stone_brick"),
        ("cobblestone", "cobblestone"),
        ("quartz", "quartz"),
        ("wood", "petrified_oak"),
    ],
    &[
        ("prismarine_rough", "prismarine"),
        ("red_nether_brick", "red_nether_brick"),
        ("mossy_cobblestone", "mossy_cobblestone"),
        ("red_sandstone", "red_sandstone"),
        ("purpur", "purpur"),
        ("smooth_sandstone", "smooth_sandstone"),
        ("prismarine_brick", "prismarine_brick"),
        ("prismarine_dark", "dark_prismarine"),
    ],
    &[
        ("granite", "granite"),
        ("andesite", "andesite"),
        ("polished_diorite", "polished_diorite"),
        ("diorite", "diorite"),
        ("smooth_red_sandstone", "smooth_red_sandstone"),
        ("polished_granite", "polished_granite"),
        ("polished_andesite", "polished_andesite"),
        ("end_stone_brick", "end_stone_brick"),
    ],
    &[
        ("mossy_stone_brick", "mossy_stone_brick"),
        ("stone", "stone"),
        ("cut_sandstone", "cut_sandstone"),
        ("cut_red_sandstone", "cut_red_sandstone"),
        ("smooth_quartz", "smooth_quartz"),
    ],
];

fn slab_suffix(family: usize) -> &'static str {
    ["", "2", "3", "4"][family]
}

fn slab_key(family: usize) -> &'static str {
    [
        "stone_slab_type",
        "stone_slab_type_2",
        "stone_slab_type_3",
        "stone_slab_type_4",
    ][family]
}

fn legacy_stone_slab(short: &str, properties: &BTreeMap<String, String>) -> Option<MappedState> {
    let (double, name) = short
        .strip_prefix("double_")
        .map_or((false, short), |name| (true, name));
    let suffix = name
        .strip_prefix("stone_block_slab")
        .or_else(|| name.strip_prefix("stone_slab"))?;
    let family = ["", "2", "3", "4"].iter().position(|s| *s == suffix)?;
    let material = properties.get(slab_key(family))?;
    let (_, target) = STONE_SLABS[family]
        .iter()
        .find(|(value, _)| value == material)?;
    let top = properties
        .get("minecraft:vertical_half")
        .is_some_and(|v| v == "top")
        || properties
            .get("top_slot_bit")
            .is_some_and(|v| matches!(v.as_str(), "1" | "true"));
    Some(
        MappedState::new(namespaced(&format!("{target}_slab"))).with(
            "type",
            if double {
                "double"
            } else if top {
                "top"
            } else {
                "bottom"
            },
        ),
    )
}

/// Use the old unified slab family only when a target catalog predates flattening.
pub(super) fn legacy_slab_to_be(
    short: &str,
    properties: &BTreeMap<String, String>,
    catalog: &super::BlockCatalog,
) -> Option<MappedState> {
    let material = short.strip_suffix("_slab")?;
    let double = properties.get("type").is_some_and(|v| v == "double");
    let prefix = if double { "double_" } else { "" };
    for (family, entries) in STONE_SLABS.iter().enumerate() {
        let Some((source, _)) = entries.iter().find(|(_, target)| *target == material) else {
            continue;
        };
        for base in ["stone_block_slab", "stone_slab"] {
            let id = format!("{prefix}{base}{}", slab_suffix(family));
            let Some(schema) = catalog.block(&id) else {
                continue;
            };
            if !schema.properties().contains_key(slab_key(family)) {
                continue;
            }
            return Some(
                MappedState::new(namespaced(&id))
                    .with(slab_key(family), *source)
                    .with(
                        "top_slot_bit",
                        if !double && properties.get("type").is_some_and(|v| v == "top") {
                            "1"
                        } else {
                            "0"
                        },
                    ),
            );
        }
    }
    None
}

/// Damage was a state of the old universal anvil block, not three block IDs.
pub(super) fn legacy_anvil_to_be(
    short: &str,
    catalog: &super::BlockCatalog,
) -> Option<MappedState> {
    let damage = match short {
        "anvil" => "undamaged",
        "chipped_anvil" => "slightly_damaged",
        "damaged_anvil" => "very_damaged",
        _ => return None,
    };
    if !catalog.block("anvil")?.properties().contains_key("damage") {
        return None;
    }
    Some(MappedState::new("minecraft:anvil").with("damage", damage))
}

/// Prefer legacy color/state-bearing families only when the target palette
/// actually declares those fields (modern Bedrock uses separate block IDs).
pub(super) fn flattened_to_be(short: &str, catalog: &super::BlockCatalog) -> Option<MappedState> {
    if matches!(short, "sand" | "red_sand") {
        let schema = catalog.block("minecraft:sand")?;
        if schema.properties().contains_key("sand_type") {
            return Some(MappedState::new("minecraft:sand").with(
                "sand_type",
                if short == "red_sand" { "red" } else { "normal" },
            ));
        }
    }
    let (color, family) = super::split_color(short)?;
    let candidates: &[&str] = match family {
        "wool" => &["minecraft:wool"],
        "carpet" => &["minecraft:carpet"],
        "concrete" => &["minecraft:concrete"],
        "concrete_powder" => &["minecraft:concrete_powder", "minecraft:concretePowder"],
        "stained_glass" => &["minecraft:stained_glass"],
        "stained_glass_pane" => &["minecraft:stained_glass_pane"],
        "terracotta" => &["minecraft:stained_hardened_clay"],
        "shulker_box" => &["minecraft:shulker_box"],
        _ => return None,
    };
    for &name in candidates {
        // Modern per-color blocks win once Bedrock flattens this family.
        if catalog.contains(short) {
            return None;
        }
        let Some(property) = catalog
            .block(name)
            .and_then(|schema| schema.property("color"))
        else {
            continue;
        };
        let value = if color == "light_gray" && property.accepts("silver") {
            "silver"
        } else {
            color
        };
        if !property.accepts(value) {
            continue;
        }
        let mapped = MappedState::new(name).with("color", value);
        return Some(if matches!(family, "shulker_box" | "stained_glass_pane") {
            mapped.lossy()
        } else {
            mapped
        });
    }
    None
}

#[cfg(test)]
#[test]
fn old_dye_families_preserve_every_color_including_silver() {
    use crate::mapping::schema::{JavaCatalog, bedrock_catalog_for};
    let mapper = super::BlockMapper::new(
        JavaCatalog::bundled("26.4").unwrap().to_catalog(),
        bedrock_catalog_for("1.18.31.04").unwrap(),
    );
    for (java, bedrock) in [
        ("wool", "wool"),
        ("carpet", "carpet"),
        ("concrete", "concrete"),
        ("concrete_powder", "concrete_powder"),
        ("stained_glass", "stained_glass"),
        ("stained_glass_pane", "stained_glass_pane"),
        ("terracotta", "stained_hardened_clay"),
        ("shulker_box", "shulker_box"),
    ] {
        for color in super::COLORS {
            let input = format!("minecraft:{color}_{java}");
            let mapped = mapper.je_to_be(&input, &BTreeMap::new()).unwrap();
            assert_eq!(mapped.name, format!("minecraft:{bedrock}"));
            assert_eq!(
                mapped.properties["color"],
                if *color == "light_gray" {
                    "silver"
                } else {
                    color
                }
            );
            assert_eq!(
                mapper
                    .be_to_je(&mapped.name, &mapped.properties)
                    .unwrap()
                    .name,
                input
            );
        }
    }
}

/// Maps a legacy Bedrock id to a Java state, or `None` when the id is not a
/// legacy family.
pub(super) fn legacy_be_family(
    short: &str,
    properties: &BTreeMap<String, String>,
) -> Option<MappedState> {
    if let Some(mapped) = legacy_stone_slab(short, properties) {
        return Some(mapped);
    }
    let get = |key: &str| properties.get(key).map(String::as_str);
    let wood = || {
        get("wood_type")
            .or_else(|| get("old_log_type"))
            .or_else(|| get("new_log_type"))
            .or_else(|| get("old_leaf_type"))
            .or_else(|| get("new_leaf_type"))
            .or_else(|| get("sapling_type"))
            .and_then(legacy_wood)
    };
    let half = || {
        if matches!(get("upper_block_bit"), Some("1" | "true"))
            || get("minecraft:vertical_half") == Some("top")
        {
            "upper"
        } else {
            "lower"
        }
    };
    match short {
        "planks" => wood().map(|wood| MappedState::new(namespaced(&format!("{wood}_planks")))),
        "wood" => wood().map(|wood| MappedState::new(namespaced(&format!("{wood}_wood")))),
        "log" | "log2" => {
            let mut mapped = MappedState::new(namespaced(&format!("{}_log", wood()?)));
            if let Some(axis) = get("pillar_axis") {
                mapped = mapped.with("axis", axis);
            }
            Some(mapped)
        }
        "leaves" | "leaves2" => {
            let mut mapped = MappedState::new(namespaced(&format!("{}_leaves", wood()?)));
            let persistent = matches!(get("persistent_bit"), Some("1" | "true"));
            mapped = mapped.with("persistent", bool_str(persistent));
            // Bedrock has no decay distance; 1 keeps converted leaves stable.
            mapped = mapped.with("distance", "1");
            mapped = mapped.with("waterlogged", "false");
            Some(mapped.lossy())
        }
        "sapling" => wood().map(|wood| MappedState::new(namespaced(&format!("{wood}_sapling")))),
        "wooden_slab" => {
            let mut mapped = MappedState::new(namespaced(&format!("{}_slab", wood()?)));
            mapped = mapped.with(
                "type",
                if get("minecraft:vertical_half") == Some("top")
                    || matches!(get("top_slot_bit"), Some("1" | "true"))
                {
                    "top"
                } else {
                    "bottom"
                },
            );
            Some(mapped)
        }
        "double_wooden_slab" => {
            Some(MappedState::new(namespaced(&format!("{}_slab", wood()?))).with("type", "double"))
        }
        "wooden_stairs" => {
            let mut mapped = MappedState::new(namespaced(&format!("{}_stairs", wood()?)));
            if let Some(facing) = get("weirdo_direction").and_then(weirdo_direction_from_number) {
                mapped = mapped.with("facing", facing);
            }
            mapped = mapped.with(
                "half",
                if matches!(get("upside_down_bit"), Some("1" | "true")) {
                    "top"
                } else {
                    "bottom"
                },
            );
            mapped = mapped.with("shape", "straight");
            mapped = mapped.with("waterlogged", "false");
            Some(mapped.lossy())
        }
        "fence" => wood().map(|wood| MappedState::new(namespaced(&format!("{wood}_fence")))),
        "fence_gate" if get("wood_type").is_some() => {
            let mut mapped = MappedState::new(namespaced(&format!("{}_fence_gate", wood()?)));
            if let Some(cardinal) = get("minecraft:cardinal_direction") {
                mapped = mapped.with("facing", cardinal);
            } else if let Some(facing) = get("direction").and_then(cardinal_legacy_from_number) {
                mapped = mapped.with("facing", facing);
            }
            mapped = mapped.with(
                "in_wall",
                bool_str(matches!(get("in_wall_bit"), Some("1" | "true"))),
            );
            mapped = mapped.with(
                "open",
                bool_str(matches!(get("open_bit"), Some("1" | "true"))),
            );
            mapped = mapped.with("powered", "false");
            Some(mapped.lossy())
        }
        "trapdoor" if get("wood_type").is_some() => {
            let mut mapped = MappedState::new(namespaced(&format!("{}_trapdoor", wood()?)));
            if let Some(facing) = get("direction").and_then(weirdo_direction_from_number) {
                mapped = mapped.with("facing", facing);
            }
            mapped = mapped.with(
                "half",
                if matches!(get("upside_down_bit"), Some("1" | "true")) {
                    "top"
                } else {
                    "bottom"
                },
            );
            mapped = mapped.with(
                "open",
                bool_str(matches!(get("open_bit"), Some("1" | "true"))),
            );
            mapped = mapped.with("powered", "false");
            Some(mapped.lossy())
        }
        "wooden_button" if get("wood_type").is_some() => {
            let mut mapped = MappedState::new(namespaced(&format!("{}_button", wood()?)));
            button_to_java(
                &mut mapped,
                get("facing_direction"),
                get("button_pressed_bit"),
            );
            Some(mapped)
        }
        "wooden_pressure_plate" if get("wood_type").is_some() => {
            let mut mapped = MappedState::new(namespaced(&format!("{}_pressure_plate", wood()?)));
            mapped = mapped.with(
                "powered",
                bool_str(get("redstone_signal").is_some_and(|value| value != "0")),
            );
            Some(mapped)
        }
        "stone" => {
            let target = match get("stone_type") {
                Some("granite") => "granite",
                Some("granite_smooth") => "polished_granite",
                Some("diorite") => "diorite",
                Some("diorite_smooth") => "polished_diorite",
                Some("andesite") => "andesite",
                Some("andesite_smooth") => "polished_andesite",
                _ => "stone",
            };
            Some(MappedState::new(namespaced(target)))
        }
        "stonebrick" => {
            let target = match get("stone_brick_type") {
                Some("mossy") => "mossy_stone_bricks",
                Some("cracked") => "cracked_stone_bricks",
                Some("chiseled") => "chiseled_stone_bricks",
                Some("smooth") => "smooth_stone",
                _ => "stone_bricks",
            };
            Some(MappedState::new(namespaced(target)))
        }
        "sand" => Some(MappedState::new(namespaced(match get("sand_type") {
            Some("red") => "red_sand",
            _ => "sand",
        }))),
        "dirt" => Some(MappedState::new(namespaced(match get("dirt_type") {
            Some("coarse") => "coarse_dirt",
            _ => "dirt",
        }))),
        "prismarine" => Some(MappedState::new(namespaced(
            match get("prismarine_block_type") {
                Some("dark") => "dark_prismarine",
                Some("bricks") => "prismarine_bricks",
                _ => "prismarine",
            },
        ))),
        "quartz_block" => {
            let mut mapped = MappedState::new(namespaced(match get("chisel_type") {
                Some("chiseled") => "chiseled_quartz_block",
                Some("lines") => "quartz_pillar",
                Some("smooth") => "smooth_quartz",
                _ => "quartz_block",
            }));
            if let Some(axis) = get("pillar_axis") {
                mapped = mapped.with("axis", axis);
            }
            Some(mapped)
        }
        "sandstone" | "red_sandstone" => {
            let base = if short == "sandstone" {
                "sandstone"
            } else {
                "red_sandstone"
            };
            let target = match get("sand_stone_type") {
                Some("chiseled") => format!("chiseled_{base}"),
                Some("cut") => format!("cut_{base}"),
                Some("smooth") => format!("smooth_{base}"),
                _ => base.to_string(),
            };
            Some(MappedState::new(namespaced(&target)))
        }
        "monster_egg" => {
            let target = match get("monster_egg_stone_type") {
                Some("cobblestone") => "infested_cobblestone",
                Some("stone_brick") => "infested_stone_bricks",
                Some("mossy_stone_brick") => "infested_mossy_stone_bricks",
                Some("cracked_stone_brick") => "infested_cracked_stone_bricks",
                Some("chiseled_stone_brick") => "infested_chiseled_stone_bricks",
                Some("deepslate") => "infested_deepslate",
                _ => "infested_stone",
            };
            Some(MappedState::new(namespaced(target)))
        }
        "grass" => Some(MappedState::new("minecraft:grass_block").with("snowy", "false")),
        "tallgrass" => {
            let target = match get("tall_grass_type") {
                Some("fern") => "fern",
                Some("tall") => "tall_grass",
                _ => "short_grass",
            };
            let mut mapped = MappedState::new(namespaced(target));
            if target == "tall_grass" {
                mapped = mapped.with("half", "lower");
            }
            Some(mapped)
        }
        "double_plant" => {
            let target = match get("double_plant_type") {
                Some("sunflower") => "sunflower",
                Some("syringa") => "lilac",
                Some("grass") => "tall_grass",
                Some("fern") => "large_fern",
                Some("rose") => "rose_bush",
                Some("paeonia") => "peony",
                _ => "tall_grass",
            };
            Some(MappedState::new(namespaced(target)).with("half", half()))
        }
        "yellow_flower" => Some(MappedState::new("minecraft:dandelion")),
        "red_flower" => {
            let target = match get("flower_type") {
                Some("blue_orchid") => "blue_orchid",
                Some("allium") => "allium",
                Some("houstonia") => "azure_bluet",
                Some("tulip_red") => "red_tulip",
                Some("tulip_orange") => "orange_tulip",
                Some("tulip_white") => "white_tulip",
                Some("tulip_pink") => "pink_tulip",
                Some("oxeye") => "oxeye_daisy",
                Some("cornflower") => "cornflower",
                Some("lily_of_the_valley") => "lily_of_the_valley",
                _ => "poppy",
            };
            Some(MappedState::new(namespaced(target)))
        }
        "wool"
        | "carpet"
        | "concrete"
        | "concretePowder"
        | "concrete_powder"
        | "stained_glass"
        | "stained_glass_pane"
        | "stained_hardened_clay"
        | "shulker_box" => {
            let color = match get("color")? {
                "silver" => "light_gray",
                color => color,
            };
            let suffix = match short {
                "wool" => "wool",
                "carpet" => "carpet",
                "concrete" => "concrete",
                "concretePowder" | "concrete_powder" => "concrete_powder",
                "stained_glass" => "stained_glass",
                "stained_glass_pane" => "stained_glass_pane",
                "stained_hardened_clay" => "terracotta",
                _ => "shulker_box",
            };
            Some(MappedState::new(namespaced(&format!("{color}_{suffix}"))))
        }
        // Bedrock keeps `undyed_shulker_box`; Java's plain name is `shulker_box`.
        // The reverse rule has to exist too, or the state maps to a block that
        // cannot be mapped back and disappears from the audit as unstable.
        "undyed_shulker_box" => Some(MappedState::new("minecraft:shulker_box").lossy()),
        "chain" => {
            let mut mapped = MappedState::new("minecraft:chain");
            if let Some(axis) = get("pillar_axis") {
                mapped = mapped.with("axis", axis);
            }
            mapped = mapped.with("waterlogged", "false");
            Some(mapped)
        }
        "anvil" => {
            let mut mapped = MappedState::new(namespaced(match get("damage") {
                Some("slightly_damaged") => "chipped_anvil",
                Some("very_damaged") => "damaged_anvil",
                _ => "anvil",
            }));
            if let Some(facing) = get("minecraft:cardinal_direction")
                .or_else(|| get("direction").and_then(cardinal_legacy_from_number))
            {
                mapped = mapped.with("facing", facing);
            }
            Some(mapped.lossy())
        }
        "lit_furnace" => {
            let mut mapped = MappedState::new("minecraft:furnace");
            mapped = mapped.with("lit", "true");
            if let Some(facing) = get("minecraft:cardinal_direction").or_else(|| get("direction")) {
                mapped = mapped.with("facing", facing);
            }
            Some(mapped.lossy())
        }
        "skull" => {
            // The variant lives in block-entity data, not the state.
            Some(
                MappedState::new("minecraft:skeleton_skull")
                    .with("rotation", "0")
                    .lossy(),
            )
        }
        _ => None,
    }
}

#[cfg(test)]
mod flattened_tests {
    use crate::mapping::{
        BlockMapper,
        schema::{JavaCatalog, bedrock_catalog_for},
    };
    use std::collections::BTreeMap;
    #[test]
    fn sand_and_concrete_powder_use_the_target_version_storage_family() {
        for bedrock_version in ["1.19.11.01", "1.26.60.0"] {
            let legacy = bedrock_version == "1.19.11.01";
            let mapper = BlockMapper::new(
                JavaCatalog::bundled("26.4").unwrap().to_catalog(),
                bedrock_catalog_for(bedrock_version).unwrap(),
            );
            for (name, old, key, value) in [
                ("red_sand", "sand", "sand_type", "red"),
                ("sand", "sand", "sand_type", "normal"),
                ("white_concrete_powder", "concrete_powder", "color", "white"),
                (
                    "light_gray_concrete_powder",
                    "concrete_powder",
                    "color",
                    "silver",
                ),
            ] {
                let src = BTreeMap::from([(key.to_owned(), value.to_owned())]);
                assert_eq!(
                    mapper
                        .be_to_je(&format!("minecraft:{old}"), &src)
                        .unwrap()
                        .name,
                    format!("minecraft:{name}")
                );
                let be = mapper
                    .je_to_be(&format!("minecraft:{name}"), &BTreeMap::new())
                    .unwrap();
                assert_eq!(
                    be.name,
                    format!("minecraft:{}", if legacy { old } else { name })
                );
                if legacy {
                    assert_eq!(be.properties[key], value);
                } else {
                    assert!(!be.properties.contains_key(key));
                }
                assert_eq!(
                    mapper.be_to_je(&be.name, &be.properties).unwrap().name,
                    format!("minecraft:{name}")
                );
            }
        }
    }
}
