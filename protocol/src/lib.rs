//! Wire protocol between the WorldPort `.bmcblx` UI (WebAssembly) and the
//! converter's native module.
//!
//! Both sides are built from this crate, so the payloads are postcard-encoded
//! Rust enums with no cross-language schema to maintain. The protocol is
//! deliberately independent of `worldport-core`: the WebAssembly side must stay
//! small and cannot link the world codecs.

use serde::{Deserialize, Serialize};

/// Protocol revision. Bump when a command or event changes shape.
pub const PROTOCOL_VERSION: u32 = 2;
// First byte cannot be confused with a v1 Command discriminant or batch boolean.
const FRAME: [u8; 3] = [b'W', b'P', PROTOCOL_VERSION as u8];

mod settings;
pub use settings::{Difficulty, GameMode, WorldSettings};

/// Which side of the conversion the user picked.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Edition {
    /// Bedrock Edition (`db/` LevelDB).
    Bedrock,
    /// Java Edition (Anvil regions).
    Java,
}

/// Data categories exposed as toggles in the UI. Everything defaults to on.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Features {
    /// Terrain blocks.
    pub blocks: bool,
    /// Block entities (chests, signs, furnaces, ...).
    pub block_entities: bool,
    /// Entities with full NBT.
    pub entities: bool,
    /// Biomes.
    pub biomes: bool,
    /// Player data.
    pub players: bool,
    /// Map items.
    pub maps: bool,
    /// `level.dat` (seed, spawn, time, gamerules).
    pub level_dat: bool,
    /// Pending ticks and scheduled events.
    pub ticks: bool,
    /// Per-chunk metadata such as hardcoded spawn areas.
    pub chunk_metadata: bool,
    /// Village interests (beds, workstations, meeting points).
    pub village_interests: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            blocks: true,
            block_entities: true,
            entities: true,
            biomes: true,
            players: true,
            maps: true,
            level_dat: true,
            ticks: true,
            chunk_metadata: true,
            village_interests: true,
        }
    }
}

/// What to do when the target version cannot represent a value.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum UnknownDataPolicy {
    /// Substitute a safe fallback and warn.
    #[default]
    Fallback,
    /// Drop the record and warn.
    Drop,
    /// Abort with an error.
    Error,
}

/// Pruning behaviour for version changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PruningPolicy {
    /// Unknown blocks.
    pub blocks: UnknownDataPolicy,
    /// Unknown entities.
    pub entities: UnknownDataPolicy,
    /// Unknown items.
    pub items: UnknownDataPolicy,
    /// Unknown biomes.
    pub biomes: UnknownDataPolicy,
    /// Keep fields the target version does not know.
    pub keep_unknown_fields: bool,
}

impl Default for PruningPolicy {
    fn default() -> Self {
        Self {
            blocks: UnknownDataPolicy::Fallback,
            entities: UnknownDataPolicy::Drop,
            items: UnknownDataPolicy::Drop,
            biomes: UnknownDataPolicy::Fallback,
            keep_unknown_fields: false,
        }
    }
}

/// A conversion request from the UI.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConversionRequest {
    /// Source world directory.
    pub source: String,
    /// Output world directory, ZIP archive or Bedrock MCWORLD archive.
    pub target: String,
    /// Target edition; `None` means "the other edition".
    pub target_edition: Option<Edition>,
    /// Target version label (`1.21.4`, `1.21.60`), or `None` to keep the source version.
    pub target_version: Option<String>,
    /// Category toggles.
    pub features: Features,
    /// Pruning policy.
    pub pruning: PruningPolicy,
    /// Worker threads; `0` = all cores.
    pub jobs: u32,
    /// Deflate level for Java region chunks.
    pub compression_level: u32,
    /// Replace an existing target directory.
    pub overwrite: bool,
    /// Optional output settings; None fields preserve the source.
    pub settings: WorldSettings,
}

/// Commands sent from the UI to the native module.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Command {
    /// Ask the host for a directory through a native dialog.
    BrowseSource,
    /// Ask the host for an output directory.
    BrowseTarget,
    /// Inspect a world and answer with [`Event::Detected`].
    Detect {
        /// World directory to inspect.
        path: String,
    },
    /// Start a conversion.
    Start {
        /// Full request.
        request: ConversionRequest,
    },
    /// Stop the running conversion.
    Cancel,
    /// Re-send the current state (used after the page is reopened).
    Snapshot,
    /// Open the output folder in the system file manager.
    OpenOutput {
        /// Output directory or archive path.
        path: String,
    },
    /// Save an archive through a native file dialog.
    BrowseArchive {
        /// Use the Bedrock world package extension instead of ZIP.
        mcworld: bool,
    },
}

/// One row of conversion warnings.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct WarningRow {
    /// Stable code (`unmapped-block`, `dropped-field`, ...).
    pub code: String,
    /// Identifier or field name.
    pub key: String,
    /// Occurrence count.
    pub count: u64,
    /// Explanation.
    pub message: String,
}

/// What a world looks like, for the UI summary card.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorldInfo {
    /// `bedrock` or `java`.
    pub edition: String,
    /// World name from `level.dat`.
    pub level_name: String,
    /// Seed.
    pub seed: i64,
    /// Human-readable version (`1.21.4` / `1.21.60.1`).
    pub version: String,
    /// Chunks per dimension as `(dimension, count)`.
    pub dimensions: Vec<(String, u64)>,
    /// Players found in the world.
    pub players: u64,
    /// Map items found in the world.
    pub maps: u64,
    /// Original save icon as a bounded PNG/JPEG data URL.
    ///
    /// Empty when the world has no usable icon. The wire field name is retained
    /// for compatibility with existing native event encoders.
    #[serde(default)]
    pub map_preview: String,
    /// Read-only source values used as the reference in the conversion sheet.
    pub settings: WorldSettings,
    /// Source hardcore state (restricts game mode and difficulty; not an override).
    pub hardcore: bool,
}

impl WorldInfo {
    /// Total chunks across dimensions.
    #[must_use]
    pub fn total_chunks(&self) -> u64 {
        self.dimensions.iter().map(|(_, count)| *count).sum()
    }
}

/// Conversion summary shown when a run finishes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReportSummary {
    /// Where the output was written.
    pub target_path: String,
    /// Source version label.
    pub source_version: String,
    /// Target version label.
    pub target_version: String,
    /// Elapsed milliseconds.
    pub elapsed_ms: u64,
    /// Chunks written.
    pub chunks: u64,
    /// Blocks written.
    pub blocks: u64,
    /// Block entities written.
    pub block_entities: u64,
    /// Entities written.
    pub entities: u64,
    /// Players written.
    pub players: u64,
    /// Maps written.
    pub maps: u64,
    /// Warning rows (already aggregated and sorted).
    pub warnings: Vec<WarningRow>,
    /// Distinct unmapped identifiers.
    pub unmapped_total: u64,
    /// True when no warning and no unmapped identifier was recorded.
    pub clean: bool,
}

/// Events sent from the native module to the UI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// Answer to `BrowseSource`/`BrowseTarget`; `path` is empty when cancelled.
    Picked {
        /// Selected path.
        path: String,
    },
    /// Answer to `Detect`.
    Detected {
        /// Inspected world.
        info: WorldInfo,
        /// Original path echoed back.
        path: String,
    },
    /// A detection attempt failed.
    DetectFailed {
        /// Original path.
        path: String,
        /// Reason.
        message: String,
    },
    /// Progress tick.
    Stage {
        /// Stage name.
        stage: String,
        /// Items done.
        done: u64,
        /// Items expected.
        total: u64,
        /// Optional detail.
        message: String,
        /// Milliseconds since the conversion started.
        ///
        /// The plugin sandbox has no clock, so a progress panel that wants to
        /// show how long it has been running has to be told.
        #[serde(default)]
        elapsed_ms: u64,
        /// Estimated milliseconds left in this stage, `0` when unknown.
        #[serde(default)]
        eta_ms: u64,
    },
    /// Warnings discovered so far (may repeat as more are found).
    Warnings {
        /// Rows.
        rows: Vec<WarningRow>,
        /// Distinct unmapped identifiers so far.
        unmapped_total: u64,
    },
    /// Conversion finished.
    Finished {
        /// Summary.
        report: ReportSummary,
    },
    /// Conversion failed.
    Failed {
        /// Reason.
        message: String,
    },
    /// Conversion was cancelled.
    Cancelled,
    /// Free-form log line for the UI log panel.
    Log {
        /// `debug`, `info`, `warn`, `error`.
        level: String,
        /// Text.
        message: String,
    },
    /// Answer to `Snapshot`.
    State {
        /// Running?
        running: bool,
        /// Current stage name when running.
        stage: String,
        /// Items done.
        done: u64,
        /// Items expected.
        total: u64,
        /// Accumulated warnings.
        warnings: Vec<WarningRow>,
        /// Last finished report, if any.
        last_report: Option<ReportSummary>,
    },
    /// Result of handing an existing output location to the system file manager.
    /// An empty error confirms only that the operating system launch succeeded.
    OutputOpened {
        /// Output path echoed from the request.
        path: String,
        /// Failure reason, if the output is missing or launch failed.
        error: Option<String>,
    },
    /// A sample of the real terrain conversion pool, not configured maxima.
    Workers { active: u32, total: u32 },
}

/// One event with a monotonic sequence number.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SequencedEvent {
    /// Per-instance sequence; a gap means the UI missed events.
    pub sequence: u64,
    /// Payload.
    pub event: Event,
}

/// A batch of events returned by one `read_events` call.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EventBatch {
    /// True when events were dropped because the ring buffer overflowed.
    pub gap: bool,
    /// Events in order.
    pub events: Vec<SequencedEvent>,
}

/// Encodes a command for `submit_command`.
pub fn encode_command(command: &Command) -> Result<Vec<u8>, postcard::Error> {
    postcard::to_allocvec(&(FRAME, command))
}

/// Decodes a command inside the native module.
pub fn decode_command(bytes: &[u8]) -> Result<Command, postcard::Error> {
    decode_frame(bytes)
}

fn decode_frame<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, postcard::Error> {
    let payload = bytes.strip_prefix(&FRAME).ok_or(postcard::Error::DeserializeBadEncoding)?;
    let (value, tail) = postcard::take_from_bytes(payload)?;
    if !tail.is_empty() { return Err(postcard::Error::DeserializeBadEncoding); }
    Ok(value)
}

/// Encodes an event batch for `read_events`.
pub fn encode_batch(batch: &EventBatch) -> Result<Vec<u8>, postcard::Error> {
    encode_events(batch.gap, &batch.events)
}

/// Encode a borrowed queue prefix without cloning icons, reports or warnings.
/// Postcard encodes the two fields in declaration order, without field names.
pub fn encode_events(gap: bool, events: &[SequencedEvent]) -> Result<Vec<u8>, postcard::Error> {
    postcard::to_allocvec(&(FRAME, gap, events))
}

/// Decodes an event batch inside the WebAssembly module.
pub fn decode_batch(bytes: &[u8]) -> Result<EventBatch, postcard::Error> {
    decode_frame(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip() {
        let command = Command::Start {
            request: ConversionRequest {
                source: r"C:\worlds\java".to_string(),
                target: r"C:\worlds\bedrock".to_string(),
                target_edition: Some(Edition::Bedrock),
                target_version: None,
                features: Features::default(),
                pruning: PruningPolicy::default(),
                jobs: 0,
                compression_level: 6,
                overwrite: false,
                settings: WorldSettings::default(),
            },
        };
        let bytes = encode_command(&command).expect("encode");
        assert!(decode_command(&postcard::to_allocvec(&Command::Cancel).unwrap()).is_err());
        assert!(decode_command(&[bytes.as_slice(), &[1]].concat()).is_err());
        let decoded = decode_command(&bytes).expect("decode");
        assert_eq!(format!("{decoded:?}"), format!("{command:?}"));
    }

    #[test]
    fn event_batches_round_trip() {
        let batch = EventBatch {
            gap: false,
            events: vec![SequencedEvent {
                sequence: 7,
                event: Event::Stage {
                    stage: "terrain".to_string(),
                    done: 12,
                    total: 100,
                    message: String::new(),
                    elapsed_ms: 2_000,
                    eta_ms: 14_000,
                },
            }],
        };
        let bytes = encode_batch(&batch).expect("encode");
        assert_eq!(
            bytes,
            postcard::to_allocvec(&(FRAME, &batch)).unwrap(),
            "borrowed and owned frames agree"
        );
        assert_eq!(decode_batch(&bytes).expect("decode"), batch);
    }
}
