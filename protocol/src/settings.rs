//! World defaults only. No player-specific game mode or inventory is edited.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Difficulty {
    Peaceful,
    Easy,
    Normal,
    Hard,
}

/// Shared editable settings for every supported Java/Bedrock destination.
/// Detected source: `None` means absent or unrepresentable, never false.
/// Conversion request: `None` means preserve the source; Some(false) is an override.
/// Deliberately enumerated: arbitrary strings cannot overwrite other NBT fields.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorldSettings {
    pub game_mode: Option<GameMode>,
    pub difficulty: Option<Difficulty>,
    pub keep_inventory: Option<bool>,
    pub mob_griefing: Option<bool>,
    pub mob_spawning: Option<bool>,
    pub daylight_cycle: Option<bool>,
    pub weather_cycle: Option<bool>,
    pub spawn_radius: Option<i32>,
}

impl WorldSettings {
    pub fn validate(&self, level_dat: bool) -> Result<(), &'static str> {
        if !level_dat && *self != Self::default() {
            return Err("enable level.dat conversion to override world settings");
        }
        if self.spawn_radius.is_some_and(|r| r < 0) {
            return Err("world spawn radius override must be non-negative");
        }
        Ok(())
    }
    /// Additional constraints imposed by the Bedrock world rule codec.
    pub fn validate_bedrock(&self) -> Result<(), &'static str> {
        if self.spawn_radius.is_some_and(|r| r > 128) {
            return Err("Bedrock spawn radius must be in the range 0..=128");
        }
        Ok(())
    }
}
