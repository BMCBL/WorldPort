//! Audited shared rule IDs. Bedrock uses flat lower-case keys. Java has three
//! layouts: GameRules strings, typed game_rules in level.dat (schema 4658+),
//! and typed data/minecraft/game_rules.dat (26.1+). Never invent a Bedrock
//! key from a Java-only or datapack namespaced rule.
use crate::nbt::NbtExt;
use crate::report::{ReportBuilder, WarningCode};
use bedrock_nbt::NbtTag;
use indexmap::IndexMap;

/// Mojang's GameRuleRegistryFix, first shipped in the 1.21.11 release.
pub const TYPED_RULES_VERSION: i32 = 4658;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bool,
    Int,
}

#[derive(Clone, Copy)]
struct Rule {
    be: &'static str,
    classic: &'static str,
    java: &'static str,
    kind: Kind,
    min: i32,
}
macro_rules! rule {
    ($b:literal,$o:literal,$n:literal,$t:ident) => {
        Rule {
            be: $b,
            classic: $o,
            java: concat!("minecraft:", $n),
            kind: Kind::$t,
            min: 0,
        }
    };
    ($b:literal,$o:literal,$n:literal,$t:ident,$m:expr) => {
        Rule {
            min: $m,
            ..rule!($b, $o, $n, $t)
        }
    };
}
const RULES: &[Rule] = &[
    rule!("dodaylightcycle", "doDaylightCycle", "advance_time", Bool),
    rule!("doweathercycle", "doWeatherCycle", "advance_weather", Bool),
    rule!("dotiledrops", "doTileDrops", "block_drops", Bool),
    rule!(
        "commandblockoutput",
        "commandBlockOutput",
        "command_block_output",
        Bool
    ),
    rule!("doentitydrops", "doEntityDrops", "entity_drops", Bool),
    rule!("keepinventory", "keepInventory", "keep_inventory", Bool),
    rule!(
        "dolimitedcrafting",
        "doLimitedCrafting",
        "limited_crafting",
        Bool
    ),
    rule!(
        "maxcommandchainlength",
        "maxCommandChainLength",
        "max_command_sequence_length",
        Int
    ),
    rule!("domobloot", "doMobLoot", "mob_drops", Bool),
    rule!("mobgriefing", "mobGriefing", "mob_griefing", Bool),
    rule!(
        "naturalregeneration",
        "naturalRegeneration",
        "natural_health_regeneration",
        Bool
    ),
    rule!(
        "randomtickspeed",
        "randomTickSpeed",
        "random_tick_speed",
        Int
    ),
    rule!("spawnradius", "spawnRadius", "respawn_radius", Int),
    rule!(
        "sendcommandfeedback",
        "sendCommandFeedback",
        "send_command_feedback",
        Bool
    ),
    rule!(
        "showdeathmessages",
        "showDeathMessages",
        "show_death_messages",
        Bool
    ),
    rule!("domobspawning", "doMobSpawning", "spawn_mobs", Bool),
    rule!("drowningdamage", "drowningDamage", "drowning_damage", Bool),
    rule!("falldamage", "fallDamage", "fall_damage", Bool),
    rule!("firedamage", "fireDamage", "fire_damage", Bool),
    rule!("freezedamage", "freezeDamage", "freeze_damage", Bool),
    rule!(
        "doimmediaterespawn",
        "doImmediateRespawn",
        "immediate_respawn",
        Bool
    ),
    rule!("doinsomnia", "doInsomnia", "spawn_phantoms", Bool),
    rule!(
        "playerssleepingpercentage",
        "playersSleepingPercentage",
        "players_sleeping_percentage",
        Int
    ),
    // These became world rules in different releases, not all at the registry migration.
    rule!("pvp", "pvp", "pvp", Bool, 4554),
    rule!(
        "commandblocksenabled",
        "commandBlocksEnabled",
        "command_blocks_work",
        Bool,
        4554
    ),
    rule!("tntexplodes", "tntExplodes", "tnt_explodes", Bool, 4318),
    rule!(
        "tntexplosiondropdecay",
        "tntExplosionDropDecay",
        "tnt_explosion_drop_decay",
        Bool,
        3218
    ),
    rule!(
        "projectilescanbreakblocks",
        "projectilesCanBreakBlocks",
        "projectiles_can_break_blocks",
        Bool,
        3698
    ),
];

pub(crate) fn boolean(v: &NbtTag) -> Option<bool> {
    match v {
        NbtTag::Byte(v) if (0..=1).contains(v) => Some(*v == 1),
        NbtTag::Int(v) if (0..=1).contains(v) => Some(*v == 1),
        NbtTag::String(v) if v == "true" || v == "false" => Some(v == "true"),
        _ => None,
    }
}
pub(crate) fn integer(v: &NbtTag) -> Option<i32> {
    match v {
        NbtTag::String(v) => v.parse().ok(),
        NbtTag::Int(v) => Some(*v),
        _ => None,
    }
}
fn normalize(rule: &Rule, v: &NbtTag) -> Option<NbtTag> {
    match rule.kind {
        Kind::Bool => Some(NbtTag::Byte(i8::from(boolean(v)?))),
        Kind::Int => {
            let n = integer(v)?;
            // Do not write invalid data to modern vanilla codecs. Sleep
            // percentage above 100 is meaningful (disallows skipping).
            (n >= 0).then_some(NbtTag::Int(n))
        }
    }
}
fn bedrock_only(k: &str) -> bool {
    matches!(
        k,
        "showcoordinates"
            | "showdaysplayed"
            | "showtags"
            | "showrecipemessages"
            | "showbordereffect"
            | "functioncommandlimit"
            | "respawnblocksexplode"
            | "recipesunlock"
            | "playerwaypoints"
    )
}
pub(crate) fn to_bedrock(
    entries: &[(String, NbtTag)],
    report: &mut ReportBuilder,
) -> IndexMap<String, NbtTag> {
    let mut out = IndexMap::new();
    for (key, v) in entries {
        if key == "minecraft:fire_spread_radius_around_player" || key == "doFireTick" {
            let fire = if key == "doFireTick" {
                boolean(v)
            } else {
                integer(v).filter(|n| *n >= -1).map(|n| {
                    if n != 0 && n != 128 {
                        report.warn(
                            WarningCode::Lossy,
                            key,
                            "Bedrock dofiretick cannot retain Java's specific fire-spread radius",
                        );
                    }
                    n != 0
                })
            };
            if let Some(b) = fire {
                out.insert("dofiretick".into(), NbtTag::Byte(i8::from(b)));
            } else {
                report.warn(WarningCode::DroppedField, key, "invalid fire spread rule");
            }
            continue;
        }
        let Some(row) = RULES
            .iter()
            .find(|r| r.java == key || (!r.classic.is_empty() && r.classic == key))
        else {
            report.warn(
                WarningCode::DroppedField,
                key,
                "no verified Bedrock world rule; not written",
            );
            continue;
        };
        if let Some(mut v) = normalize(row, v) {
            if let NbtTag::Int(n) = &mut v {
                let limit = match row.be {
                    "spawnradius" => 128,
                    "randomtickspeed" => 4096,
                    _ => i32::MAX,
                };
                if *n > limit {
                    report.warn(WarningCode::Lossy,key,format!("Bedrock maximum is {limit}; source value {} was clamped before any explicit override",*n));
                    *n = limit;
                }
            }
            out.insert(row.be.into(), v);
        } else {
            report.warn(
                WarningCode::DroppedField,
                key,
                "invalid game rule type or value",
            );
        }
    }
    out
}
pub(crate) fn to_java(
    be: &NbtTag,
    version: i32,
    settings: &worldport_protocol::WorldSettings,
    report: &mut ReportBuilder,
) -> IndexMap<String, NbtTag> {
    let typed = version >= TYPED_RULES_VERSION;
    let mut entries = IndexMap::new();
    let mut canonical = IndexMap::new();
    if let Some(c) = be.as_compound() {
        for (k, v) in c {
            if let Some(r) = RULES.iter().find(|r| r.be == k) {
                if version < r.min {
                    report.warn(
                        WarningCode::DroppedField,
                        k,
                        "not a world gamerule in this Java version",
                    );
                } else if let Some(n) = normalize(r, v) {
                    canonical.insert(k.to_owned(), n);
                } else {
                    report.warn(
                        WarningCode::DroppedField,
                        k,
                        "invalid game rule type or value",
                    );
                }
            } else if bedrock_only(k) {
                report.warn(
                    WarningCode::DroppedField,
                    k,
                    "no verified Java world rule; not written",
                );
            }
        }
    }
    crate::convert::settings::apply_rule_overrides(&mut canonical, settings);
    for r in RULES {
        if let Some(v) = canonical.get(r.be) {
            let id = if typed { r.java } else { r.classic };
            let v = if typed {
                v.clone()
            } else {
                NbtTag::String(match v {
                    NbtTag::Byte(b) => (*b != 0).to_string(),
                    NbtTag::Int(i) => i.to_string(),
                    _ => unreachable!(),
                })
            };
            entries.insert(id.to_string(), v);
        }
    }
    if let Some(v) = be.get("dofiretick") {
        if let Some(b) = boolean(v) {
            let (k, v) = if typed {
                (
                    "minecraft:fire_spread_radius_around_player",
                    NbtTag::Int(if b { 128 } else { 0 }),
                )
            } else {
                ("doFireTick", NbtTag::String(b.to_string()))
            };
            entries.insert(k.into(), v);
        } else {
            report.warn(
                WarningCode::DroppedField,
                "dofiretick",
                "invalid boolean fire rule",
            );
        }
    }
    entries
}
