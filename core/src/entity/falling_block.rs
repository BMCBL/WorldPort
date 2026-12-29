//! The payload is a block state, not an item ID. Vanilla Java falls back to
//! sand if BlockState cannot decode; never emit such a misleading actor.
use bedrock_nbt::NbtTag;
use indexmap::IndexMap;
use std::collections::BTreeMap;

use crate::mapping::BlockMapper;
use crate::nbt::{NbtExt, compound, tag_string};
use crate::report::{ReportBuilder, WarningCode};

fn position(entity: &NbtTag) -> String {
    entity
        .get_list("Pos")
        .filter(|pos| pos.len() == 3)
        .and_then(|pos| {
            let values: Option<Vec<_>> = pos
                .iter()
                .map(|v| match v {
                    NbtTag::Float(v) => Some(f64::from(*v)),
                    NbtTag::Double(v) => Some(*v),
                    _ => None,
                })
                .collect();
            values.map(|p| format!("({:.1}, {:.1}, {:.1})", p[0], p[1], p[2]))
        })
        .unwrap_or_else(|| "(unknown position)".into())
}

fn state_properties(tree: Option<&NbtTag>) -> Option<BTreeMap<String, String>> {
    let Some(tree) = tree else {
        return Some(BTreeMap::new());
    };
    tree.as_compound()?
        .iter()
        .map(|(name, val)| {
            let s = match val {
                NbtTag::String(s) => s.clone(),
                NbtTag::Byte(n) => n.to_string(),
                NbtTag::Short(n) => n.to_string(),
                NbtTag::Int(n) => n.to_string(),
                NbtTag::Long(n) => n.to_string(),
                _ => return None,
            };
            Some((name.clone(), s))
        })
        .collect()
}

fn skip(entity: &NbtTag, name: &str, report: &mut ReportBuilder) {
    report.warn(WarningCode::Skipped,format!("falling-block:{name}"),format!(
        "falling_block at {}: missing, invalid, or unsupported carried block {name}; actor omitted rather than replacing it with sand",position(entity)));
}

pub(super) fn to_java(
    be: &NbtTag,
    out: &mut IndexMap<String, NbtTag>,
    mapper: &BlockMapper,
    dv: i32,
    report: &mut ReportBuilder,
) -> Option<()> {
    let payload = be.get("FallingBlock");
    let name = payload
        .and_then(|p| p.get_str("name"))
        .unwrap_or("<missing>");
    let Some(mapped) = payload
        .and_then(|p| state_properties(p.get("states")))
        .and_then(|props| mapper.be_to_je(name, &props))
        .filter(|m| mapper.java().contains(&m.name) && m.name != "minecraft:air")
    else {
        skip(be, name, report);
        return None;
    };
    if mapped.lossy {
        report.warn(
            WarningCode::Lossy,
            format!("falling-block:{name}"),
            format!(
                "carried falling block {name} at {} was approximated as {}",
                position(be),
                mapped.name
            ),
        );
    }
    let mut target = compound([("Name", tag_string(mapped.name))]);
    if !mapped.properties.is_empty() {
        target.set(
            "Properties",
            NbtTag::Compound(
                mapped
                    .properties
                    .into_iter()
                    .map(|(k, v)| (k, tag_string(v)))
                    .collect(),
            ),
        );
    }
    crate::je::chunk::encode_palette(std::slice::from_mut(&mut target), dv);
    out.insert("BlockState".into(), target);
    if let Some(time) = be.get("Time") {
        let ticks = match time {
            NbtTag::Byte(v) => i32::from(*v as u8),
            _ => i32::try_from(be.get_int("Time")?).ok()?,
        };
        out.insert("Time".into(), NbtTag::Int(ticks));
    }
    Some(())
}

pub(super) fn to_bedrock(
    je: &NbtTag,
    out: &mut IndexMap<String, NbtTag>,
    mapper: &BlockMapper,
    report: &mut ReportBuilder,
) -> Option<()> {
    let payload = je.get("BlockState");
    let name = payload
        .and_then(crate::je::chunk::palette_id)
        .unwrap_or("<missing>");
    let Some(mapped) = payload
        .and_then(|p| state_properties(p.get("properties").or_else(|| p.get("Properties"))))
        .and_then(|props| mapper.je_to_be(name, &props))
        .filter(|m| mapper.bedrock().contains(&m.name) && m.name != "minecraft:air")
    else {
        skip(je, name, report);
        return None;
    };
    if mapped.lossy {
        report.warn(
            WarningCode::Lossy,
            format!("falling-block:{name}"),
            format!(
                "carried falling block {name} at {} was approximated as {}",
                position(je),
                mapped.name
            ),
        );
    }
    let state = crate::be::write::to_block_state(&mapped, mapper.bedrock());
    out.insert(
        "FallingBlock".into(),
        compound([
            ("name", tag_string(state.name)),
            (
                "states",
                NbtTag::Compound(state.states.into_iter().collect()),
            ),
            (
                "version",
                NbtTag::Int(crate::be::write::target_block_state_version()),
            ),
        ]),
    );
    if let Some(time) = je.get_int("Time") {
        let bounded = time.clamp(0, 255);
        if time != bounded {
            report.warn(WarningCode::Lossy,"falling-block:time",format!(
            "falling block at {}: Java Time {time} is outside Bedrock's byte range; stored {bounded}",position(je)));
        }
        out.insert("Time".into(), NbtTag::Byte(bounded as u8 as i8));
    }
    for key in [
        "TileEntityData",
        "CancelDrop",
        "DropItem",
        "HurtEntities",
        "FallHurtAmount",
        "FallHurtMax",
    ] {
        if je.get(key).is_some() {
            report.warn(WarningCode::DroppedField,format!("falling-block:{key}"),
                format!("falling block at {}: Java {key} has no verified Bedrock save equivalent; native landing behaviour applies",position(je)));
        }
    }
    Some(())
}

pub(super) const JAVA_KEYS: &[&str] = &[
    "BlockState",
    "Time",
    "TileEntityData",
    "CancelDrop",
    "DropItem",
    "HurtEntities",
    "FallHurtAmount",
    "FallHurtMax",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::{JavaCatalog, bedrock_catalog};

    #[test]
    fn invalid_carried_state_is_not_replaced_by_vanilla_sand() {
        let mapper = BlockMapper::new(
            JavaCatalog::bundled("26.4").unwrap().to_catalog(),
            bedrock_catalog(),
        );
        let mut report = ReportBuilder::new("bedrock", "java", "fixture", "fixture");
        for target in [
            crate::nbt::empty_compound(),
            compound([(
                "FallingBlock",
                compound([("name", tag_string("custom:missing"))]),
            )]),
            compound([(
                "FallingBlock",
                compound([
                    ("name", tag_string("minecraft:gravel")),
                    ("states", NbtTag::Int(3)),
                ]),
            )]),
        ] {
            assert!(to_java(&target, &mut IndexMap::new(), &mapper, 5136, &mut report).is_none());
        }
        assert_eq!(
            report
                .finish()
                .warnings
                .iter()
                .map(|w| w.count)
                .sum::<u64>(),
            3
        );
    }

    #[test]
    fn old_and_new_carried_block_codecs_and_time_width() {
        let mapper = BlockMapper::new(
            JavaCatalog::bundled("26.4").unwrap().to_catalog(),
            bedrock_catalog(),
        );
        let mut report = ReportBuilder::new("java", "bedrock", "fixture", "fixture");
        for (dv, key) in [(4440, "Name"), (5136, "id")] {
            let je = compound([
                (
                    "BlockState",
                    compound([(key, tag_string("minecraft:gravel"))]),
                ),
                ("Time", NbtTag::Int(390)),
            ]);
            let mut be = IndexMap::new();
            to_bedrock(&je, &mut be, &mapper, &mut report).unwrap();
            assert_eq!(be.get("Time"), Some(&NbtTag::Byte(-1)));
            let mut back = IndexMap::new();
            to_java(&NbtTag::Compound(be), &mut back, &mapper, dv, &mut report).unwrap();
            assert_eq!(back["BlockState"].get_str(key), Some("minecraft:gravel"));
            assert_eq!(back.get("Time"), Some(&NbtTag::Int(255)));
        }
        assert!(
            report
                .finish()
                .warnings
                .iter()
                .any(|w| w.key == "falling-block:time" && w.count == 2)
        );
    }
}
