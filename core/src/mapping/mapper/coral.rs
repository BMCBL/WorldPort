//! Coral variants and directions before and after Bedrock's 1.20.80 / 1.21.20
//! block-ID flattening. Sources: official Bedrock Aux Value to Block State Map
//! and Vanilla Block Listings (Microsoft Learn), historical coral state
//! tables (Minecraft Wiki), Chunker Coral Direction and legacy ID resolver.
//! Java has no horizontal axis state for floor fans. The liquid layer becomes
//! waterlogged, but the axis is deliberately recorded as a lossy distinction.
use super::{BlockCatalog, MappedState, namespaced};
use std::collections::BTreeMap;

const TYPES: [(&str, &str); 5] = [
    ("blue", "tube"),
    ("pink", "brain"),
    ("purple", "bubble"),
    ("red", "fire"),
    ("yellow", "horn"),
];
const WALL_DIRECTIONS: [(&str, &str); 4] =
    [("0", "west"), ("1", "east"), ("2", "north"), ("3", "south")];

fn state<'a>(p: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    p.get(key).map(String::as_str)
}
fn bit(p: &BTreeMap<String, String>, key: &str) -> bool {
    matches!(state(p, key), Some("true" | "1"))
}
fn old_color(p: &BTreeMap<String, String>) -> Option<(&'static str, bool)> {
    let color = state(p, "coral_color")?;
    // The historical state tables include the dead-suffixed representation
    // as well as the explicit dead bit. Accept only known color strings.
    let alive_color = color
        .strip_suffix("_dead")
        .or_else(|| color.strip_suffix(" dead"));
    let kind = TYPES
        .iter()
        .find(|(c, _)| *c == alive_color.unwrap_or(color))?
        .1;
    Some((kind, alive_color.is_some() || bit(p, "dead_bit")))
}
fn parse_modern(short: &str) -> Option<(&'static str, &str, bool)> {
    let (base, dead) = short
        .strip_prefix("dead_")
        .map_or((short, false), |s| (s, true));
    let (kind, suffix) = base.split_once('_')?;
    let (_, kind) = TYPES.iter().find(|(_, k)| *k == kind)?;
    matches!(
        suffix,
        "coral" | "coral_block" | "coral_fan" | "coral_wall_fan"
    )
    .then_some((*kind, suffix, dead))
}
fn coral_name(kind: &str, suffix: &str, dead: bool) -> String {
    namespaced(&format!(
        "{}{kind}_{suffix}",
        if dead { "dead_" } else { "" }
    ))
}

/// Decode both retained pre-flattening palettes and current named coral IDs.
pub(super) fn be_to_je(
    short: &str,
    p: &BTreeMap<String, String>,
    target: &BlockCatalog,
) -> Option<MappedState> {
    let (kind, suffix, dead) = match short {
        "coral" | "coral_block" | "coral_fan" | "coral_fan_dead" => {
            let (kind, dead) = old_color(p)?;
            let suffix = if short == "coral_fan_dead" {
                "coral_fan"
            } else {
                short
            };
            (kind, suffix, dead || short == "coral_fan_dead")
        }
        "coral_fan_hang" | "coral_fan_hang2" | "coral_fan_hang3" => {
            let kind = match (short, bit(p, "coral_hang_type_bit")) {
                ("coral_fan_hang", false) => "tube",
                ("coral_fan_hang", true) => "brain",
                ("coral_fan_hang2", false) => "bubble",
                ("coral_fan_hang2", true) => "fire",
                // Both bit values were used in actual old saves; type 3 only
                // contains horn coral, not a sixth color.
                ("coral_fan_hang3", _) => "horn",
                _ => unreachable!(),
            };
            (kind, "coral_wall_fan", bit(p, "dead_bit"))
        }
        _ => parse_modern(short)?,
    };
    let name = coral_name(kind, suffix, dead);
    if !target.contains(&name) {
        return None;
    }
    let mut out = MappedState::new(name);
    if suffix != "coral_block" {
        out = out.with(
            "waterlogged",
            if bit(p, "waterlogged") {
                "true"
            } else {
                "false"
            },
        );
    }
    if suffix == "coral_wall_fan" {
        let n = state(p, "coral_direction")?;
        let facing = WALL_DIRECTIONS.iter().find(|(value, _)| *value == n)?.1;
        out = out.with("facing", facing);
        if short == "coral_fan_hang3" && bit(p, "coral_hang_type_bit") {
            out = out.lossy();
        }
    }
    if suffix == "coral_fan" && p.contains_key("coral_fan_direction") {
        out = out.lossy();
    }
    Some(out)
}

/// Prefer the target's named coral variant where supported. Only emit an old
/// family when its schema declares the corresponding legacy properties.
pub(super) fn je_to_be(
    short: &str,
    p: &BTreeMap<String, String>,
    target: &BlockCatalog,
) -> Option<MappedState> {
    let (kind, suffix, dead) = parse_modern(short)?;
    let name = coral_name(kind, suffix, dead);
    let mut out = if target.contains(&name) {
        MappedState::new(name)
    } else {
        let color = TYPES.iter().find(|(_, k)| *k == kind)?.0;
        let mut mapped = match suffix {
            "coral" | "coral_block" => MappedState::new(namespaced(suffix))
                .with("coral_color", color)
                .with("dead_bit", if dead { "1" } else { "0" }),
            "coral_fan" => MappedState::new(namespaced(if dead {
                "coral_fan_dead"
            } else {
                "coral_fan"
            }))
            .with("coral_color", color),
            "coral_wall_fan" => {
                let (id, hang) = match kind {
                    "tube" => ("coral_fan_hang", "0"),
                    "brain" => ("coral_fan_hang", "1"),
                    "bubble" => ("coral_fan_hang2", "0"),
                    "fire" => ("coral_fan_hang2", "1"),
                    "horn" => ("coral_fan_hang3", "0"),
                    _ => return None,
                };
                MappedState::new(namespaced(id))
                    .with("coral_hang_type_bit", hang)
                    .with("dead_bit", if dead { "1" } else { "0" })
            }
            _ => return None,
        };
        let schema = target.block(&mapped.name)?;
        // 1.12's living coral has no dead-bit state at all. A dead
        // coral cannot safely downgrade to this ID, but living coral can.
        if suffix == "coral" && !dead && !schema.properties().contains_key("dead_bit") {
            mapped.properties.remove("dead_bit");
        }
        if !mapped
            .properties
            .keys()
            .all(|k| schema.properties().contains_key(k))
        {
            return None;
        }
        mapped.lossy = false;
        mapped
    };
    if suffix == "coral_wall_fan" {
        let facing = state(p, "facing")?;
        let n = WALL_DIRECTIONS.iter().find(|(_, v)| *v == facing)?.0;
        out = out.with("coral_direction", n);
    } else if suffix == "coral_fan" {
        // Java discarded floor-fan axis. Use the canonical Bedrock variant.
        out = out.with("coral_fan_direction", "0");
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::{
        BlockMapper,
        schema::{JavaCatalog, bedrock_catalog_for},
    };
    fn props(items: &[(&str, &str)]) -> BTreeMap<String, String> {
        items
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    #[test]
    fn official_java_targets_accept_all_legacy_colors_and_states() {
        for version in ["1.21.8", "26.4"] {
            let mapper = BlockMapper::new(
                JavaCatalog::bundled(version).unwrap().to_catalog(),
                bedrock_catalog_for("1.26.60.0").unwrap(),
            );
            for (color, kind) in TYPES {
                for dead in [false, true] {
                    for suffix in ["coral", "coral_block", "coral_fan"] {
                        let bit = if dead { "1" } else { "0" };
                        let be_id = if suffix == "coral_fan" && dead {
                            "coral_fan_dead"
                        } else {
                            suffix
                        };
                        let p = if suffix == "coral_fan" {
                            props(&[
                                ("coral_color", color),
                                ("coral_fan_direction", "1"),
                                ("waterlogged", "true"),
                            ])
                        } else {
                            props(&[
                                ("coral_color", color),
                                ("dead_bit", bit),
                                ("waterlogged", "true"),
                            ])
                        };
                        let je = mapper.be_to_je(be_id, &p).unwrap();
                        assert_eq!(je.name, coral_name(kind, suffix, dead));
                        if suffix != "coral_block" {
                            assert_eq!(je.properties["waterlogged"], "true");
                        }
                        let be = mapper.je_to_be(&je.name, &je.properties).unwrap();
                        assert_eq!(be.name, je.name);
                    }
                }
            }
            for (id, hang, kind) in [
                ("coral_fan_hang", "0", "tube"),
                ("coral_fan_hang", "1", "brain"),
                ("coral_fan_hang2", "0", "bubble"),
                ("coral_fan_hang2", "1", "fire"),
                ("coral_fan_hang3", "0", "horn"),
                ("coral_fan_hang3", "1", "horn"),
            ] {
                for (num, face) in WALL_DIRECTIONS {
                    for (bit, dead) in [("false", false), ("true", true)] {
                        let je = mapper
                            .be_to_je(
                                id,
                                &props(&[
                                    ("coral_hang_type_bit", hang),
                                    ("dead_bit", bit),
                                    ("coral_direction", num),
                                    ("waterlogged", "true"),
                                ]),
                            )
                            .unwrap();
                        assert_eq!(je.name, coral_name(kind, "coral_wall_fan", dead));
                        assert_eq!(je.properties["waterlogged"], "true");
                        assert_eq!(je.properties["facing"], face);
                        let be = mapper.je_to_be(&je.name, &je.properties).unwrap();
                        assert_eq!(be.properties["coral_direction"], num);
                    }
                }
            }
        }
    }
    #[test]
    fn pre_flattening_bedrock_targets_receive_real_families() {
        let mapper = BlockMapper::new(
            JavaCatalog::bundled("26.4").unwrap().to_catalog(),
            bedrock_catalog_for("1.19.11.01").unwrap(),
        );
        for (_, kind) in TYPES {
            for dead in [false, true] {
                for suffix in ["coral", "coral_block", "coral_fan", "coral_wall_fan"] {
                    for (_, face) in WALL_DIRECTIONS {
                        let name = coral_name(kind, suffix, dead);
                        let be = mapper
                            .je_to_be(&name, &props(&[("facing", face), ("waterlogged", "true")]))
                            .unwrap();
                        let je = mapper.be_to_je(&be.name, &be.properties).unwrap();
                        assert_eq!(je.name, name);
                        if suffix == "coral_wall_fan" {
                            assert_eq!(je.properties["facing"], face);
                        }
                    }
                }
            }
        }
    }
}
