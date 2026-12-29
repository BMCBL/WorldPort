//! Cross-edition world defaults. The Bedrock spectator ID (6) is not Java's (3).
use crate::error::{Result, WorldPortError};
use crate::mapping::game_rules::{boolean, integer};
use crate::nbt::NbtExt;
use crate::report::{ReportBuilder, WarningCode};
use bedrock_nbt::NbtTag;
use indexmap::IndexMap;
use std::path::Path;
pub use worldport_protocol::{Difficulty, GameMode, WorldSettings};

pub(crate) fn game_mode(id: i64, bedrock: bool) -> Option<GameMode> {
    Some(match (id, bedrock) {
        (0, _) => GameMode::Survival,
        (1, _) => GameMode::Creative,
        (2, _) => GameMode::Adventure,
        (3, false) | (6, true) => GameMode::Spectator,
        _ => return None,
    })
}
pub(crate) const fn mode_id(mode: GameMode, bedrock: bool) -> i32 {
    match mode {
        GameMode::Survival => 0,
        GameMode::Creative => 1,
        GameMode::Adventure => 2,
        GameMode::Spectator if bedrock => 6,
        GameMode::Spectator => 3,
    }
}
pub(crate) const fn difficulty_id(d: Difficulty) -> i32 {
    match d {
        Difficulty::Peaceful => 0,
        Difficulty::Easy => 1,
        Difficulty::Normal => 2,
        Difficulty::Hard => 3,
    }
}
pub(crate) const fn difficulty_name(d: Difficulty) -> &'static str {
    match d {
        Difficulty::Peaceful => "peaceful",
        Difficulty::Easy => "easy",
        Difficulty::Normal => "normal",
        Difficulty::Hard => "hard",
    }
}
fn read_difficulty(data: &NbtTag) -> Option<Difficulty> {
    if let Some(settings) = data.get("difficulty_settings") {
        return Some(match settings.get_str("difficulty")? {
            "peaceful" => Difficulty::Peaceful,
            "easy" => Difficulty::Easy,
            "normal" => Difficulty::Normal,
            "hard" => Difficulty::Hard,
            _ => return None,
        });
    }
    Some(match data.get_int("Difficulty")? {
        0 => Difficulty::Peaceful,
        1 => Difficulty::Easy,
        2 => Difficulty::Normal,
        3 => Difficulty::Hard,
        _ => return None,
    })
}
pub fn from_bedrock(root: &NbtTag) -> WorldSettings {
    read(root, Some(root), true)
}
/// Header inspection never opens an Anvil region or reads an individual player file.
pub fn from_java(path: &Path, data: &NbtTag) -> Result<WorldSettings> {
    let rules = crate::je::world::read_java_game_rules(&path.join("data/minecraft"), data)?;
    Ok(read(data, rules.as_ref(), false))
}
fn read(root: &NbtTag, rules: Option<&NbtTag>, be: bool) -> WorldSettings {
    let get = |bedrock: &str, classic: &str, modern: &str| {
        rules.and_then(|r| {
            if be {
                r.get(bedrock)
            } else {
                r.get(modern).or_else(|| r.get(classic))
            }
        })
    };
    WorldSettings {
        game_mode: root.get_int("GameType").and_then(|id| game_mode(id, be)),
        difficulty: read_difficulty(root),
        keep_inventory: get("keepinventory", "keepInventory", "minecraft:keep_inventory")
            .and_then(boolean),
        mob_griefing: get("mobgriefing", "mobGriefing", "minecraft:mob_griefing").and_then(boolean),
        mob_spawning: get("domobspawning", "doMobSpawning", "minecraft:spawn_mobs")
            .and_then(boolean),
        daylight_cycle: get(
            "dodaylightcycle",
            "doDaylightCycle",
            "minecraft:advance_time",
        )
        .and_then(boolean),
        weather_cycle: get(
            "doweathercycle",
            "doWeatherCycle",
            "minecraft:advance_weather",
        )
        .and_then(boolean),
        spawn_radius: get("spawnradius", "spawnRadius", "minecraft:respawn_radius")
            .and_then(integer)
            .filter(|n| *n >= 0),
    }
}
pub(crate) fn apply_rule_overrides(out: &mut IndexMap<String, NbtTag>, s: &WorldSettings) {
    for (key, val) in [
        ("keepinventory", s.keep_inventory),
        ("mobgriefing", s.mob_griefing),
        ("domobspawning", s.mob_spawning),
        ("dodaylightcycle", s.daylight_cycle),
        ("doweathercycle", s.weather_cycle),
    ] {
        if let Some(b) = val {
            out.insert(key.into(), NbtTag::Byte(i8::from(b)));
        }
    }
    if let Some(n) = s.spawn_radius {
        out.insert("spawnradius".into(), NbtTag::Int(n));
    }
}
pub fn hardcore(root: &NbtTag, be: bool) -> bool {
    let tag = if be {
        root.get("IsHardcore")
    } else {
        root.get("difficulty_settings")
            .and_then(|s| s.get("hardcore"))
            .or_else(|| root.get("hardcore"))
    };
    tag.and_then(boolean).unwrap_or(false)
}
pub(crate) fn resolve(
    root: &NbtTag,
    s: &WorldSettings,
    be: bool,
    report: &mut ReportBuilder,
) -> (GameMode, Difficulty) {
    let id = root.get_int("GameType");
    let mode = id.and_then(|n| game_mode(n, be));
    if mode.is_none() && root.get("GameType").is_some() {
        report.warn(WarningCode::Lossy,"GameType","unsupported source world game mode; used the explicitly selected mode, or survival when not overridden");
    }
    let diff = read_difficulty(root);
    if diff.is_none()
        && (root.get("Difficulty").is_some() || root.get("difficulty_settings").is_some())
    {
        report.warn(WarningCode::Lossy,"Difficulty","unsupported source difficulty; used the explicitly selected difficulty, or normal when not overridden");
    }
    (
        s.game_mode.or(mode).unwrap_or(GameMode::Survival),
        s.difficulty.or(diff).unwrap_or(Difficulty::Normal),
    )
}
pub(crate) fn validate_hardcore(root: &NbtTag, s: &WorldSettings, be: bool) -> Result<()> {
    if hardcore(root, be)
        && (s.game_mode.is_some_and(|m| m != GameMode::Survival)
            || s.difficulty.is_some_and(|d| d != Difficulty::Hard))
    {
        return Err(WorldPortError::invalid(
            "a hardcore world requires survival and hard difficulty; leave these settings unchanged",
        ));
    }
    Ok(())
}
