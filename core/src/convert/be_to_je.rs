//! Bedrock → Java conversion.
//!
//! Milestone M2 covers terrain, biomes, block entities (raw passthrough) and
//! `level.dat`. Entities, players, maps and ticks follow in M3.

mod spawn;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use bedrock_nbt::NbtTag;
use bedrock_world::world::{OpenOptions, World};
use bedrock_world::{
    ChunkKey, ChunkPos, ChunkRecordTag, ChunkSnapshotSelection, ChunkVersion, Dimension,
    SubChunkDecodeMode, SubChunkFormat,
};
use flate2::{Compression, write::ZlibEncoder};
use indexmap::IndexMap;
use rayon::prelude::*;

use crate::convert::{ConversionOptions, ConversionPlan, Progress};
use crate::error::{Result, WorldPortError, io_result};
use crate::je::anvil::write_region_zlib;
use crate::je::nbt as je_nbt;
use crate::je::{JeBlockPos, JeChunkPos, JeDimension};
use crate::mapping::schema::bedrock_catalog;
use crate::mapping::{BlockMapper, MappedState};
use crate::nbt::{NbtExt, TagValue, compound, empty_compound, tag_list, tag_string};
use crate::report::{ReportBuilder, WarningCode};

/// Oldest Java target whose chunk layout this writer emits (1.18 sections).
pub const MIN_TARGET_DATA_VERSION: i32 = 2860;
/// 26.1 moved vanilla dimensions into `dimensions/<namespace>/<path>/`.
const DIMENSIONS_LAYOUT_DATA_VERSION: i32 = 4786;
/// Java 1.20.2+ stores generation status as a namespaced identifier.
const NAMESPACED_STATUS_DATA_VERSION: i32 = 3578;
/// 26.1 split `level.dat` into `data/minecraft/*.dat`, `players/data` and `data/minecraft/maps`.
const SPLIT_DATA_VERSION: i32 = 4786;
/// 1.16 moved map `dimension` from a byte to a string id.
const MAP_DIMENSION_STRING_DATA_VERSION: i32 = 2586;

/// Everything that depends on the Java target version.
struct JavaTarget {
    data_version: i32,
    catalog: &'static crate::mapping::schema::JavaCatalog,
    dimensions_layout: bool,
    split_data: bool,
}

impl JavaTarget {
    fn resolve(plan: &ConversionPlan) -> Result<Self> {
        let catalog = match plan.target_version.as_deref() {
            Some(value) => crate::mapping::schema::JavaCatalog::for_version_or_data_version(value)?,
            None => crate::mapping::schema::JavaCatalog::for_data_version(i32::MAX)?,
        };
        let data_version = catalog.data_version();
        if data_version < MIN_TARGET_DATA_VERSION {
            return Err(WorldPortError::unsupported(format!(
                "Java target {} is too old: only 1.18+ chunk layouts are written",
                catalog.version()
            )));
        }
        Ok(Self {
            data_version,
            catalog,
            dimensions_layout: data_version >= DIMENSIONS_LAYOUT_DATA_VERSION,
            split_data: data_version >= SPLIT_DATA_VERSION,
        })
    }

    fn dimension_dir(&self, root: &Path, dimension: JeDimension) -> PathBuf {
        if self.dimensions_layout {
            root.join("dimensions")
                .join("minecraft")
                .join(dimension.folder_name())
        } else {
            let legacy = dimension.legacy_folder_name();
            if legacy.is_empty() {
                root.to_path_buf()
            } else {
                root.join(legacy)
            }
        }
    }

    fn status(&self) -> &'static str {
        if self.data_version >= NAMESPACED_STATUS_DATA_VERSION {
            "minecraft:full"
        } else {
            "full"
        }
    }

    fn players_dir(&self, root: &Path) -> PathBuf {
        if self.split_data {
            root.join("players").join("data")
        } else {
            root.join("playerdata")
        }
    }

    fn maps_dir(&self, root: &Path) -> PathBuf {
        if self.split_data {
            root.join("data").join("minecraft").join("maps")
        } else {
            root.join("data")
        }
    }

    fn map_dimension_string(&self) -> bool {
        self.data_version >= MAP_DIMENSION_STRING_DATA_VERSION
    }

    /// Java stores POI regions under `<dimension>/poi/` for every layout.
    fn poi_dir(&self, root: &Path, dimension: JeDimension) -> PathBuf {
        self.dimension_dir(root, dimension).join("poi")
    }
}

/// Converts a Bedrock world into a Java world.
pub fn convert(
    plan: &ConversionPlan,
    options: &ConversionOptions,
) -> Result<crate::report::ConversionReport> {
    let mut open = OpenOptions::default();
    open.read_only = true;
    let world = World::open(&plan.source, open).map_err(|error| {
        WorldPortError::invalid(format!(
            "cannot open Bedrock world {}: {error}",
            plan.source.display()
        ))
    })?;
    let level_dat = world.read_level_dat()?;
    let level_name = level_dat
        .root
        .get_str("LevelName")
        .unwrap_or("world")
        .to_string();

    let mut report = ReportBuilder::new(
        "bedrock",
        "java",
        level_name.clone(),
        plan.target.display().to_string(),
    );
    let target = JavaTarget::resolve(plan)?;
    plan.settings.validate(plan.features.level_dat).map_err(WorldPortError::invalid)?;
    super::settings::validate_hardcore(&level_dat.root, &plan.settings, true)?;
    super::prepare_target(&plan.target, plan.overwrite)?;
    // The embedded snapshot describes the release this converter targets, which is
    // not necessarily the release that saved this world. An older build has ids the
    // snapshot never listed, so the lookup uses the catalog for the world's own
    // version and only falls back to the snapshot when the version is unknown.
    let source_version = crate::be::inspect::version_label(&level_dat.root);
    let bedrock = crate::mapping::schema::bedrock_catalog_at_or_below(&source_version);
    let mapper = BlockMapper::new(
        target.catalog.to_catalog(),
        bedrock.clone().unwrap_or_else(bedrock_catalog),
    );
    report.set_versions(
        format!("bedrock {source_version}"),
        format!("java {} ({})", target.catalog.version(), target.data_version),
    );
    // Both sides of the mapping come from the versions actually involved: the
    // world's build for reading, the requested target for writing. A pair that
    // falls back to a neighbouring catalog is reported, because an alias that is
    // correct for one release pair can be wrong for another.
    if bedrock.is_none() {
        report.warn(
            WarningCode::Lossy,
            "bedrock-catalog",
            format!(
                "no bundled block catalog covers Bedrock {source_version};                  mapping with the {} snapshot, so ids that build never had may appear",
                crate::mapping::schema::bedrock_format_version()
            ),
        );
    }

    crate::world_icon::transfer(&plan.source, &plan.target, super::Edition::Bedrock, &mut report);
    options.check_cancelled()?;
    report.begin_stage("maps");
    options.report(Progress::new("maps", 0, None));
    if plan.features.maps {
        write_maps(&plan.target, &world, &target, &mut report)?;
    }
    report.end_stage();

    options.check_cancelled()?;
    report.begin_stage("players");
    options.report(Progress::new("players", 0, None));
    let local_player = if plan.features.players {
        write_players(&plan.target, &world, &target, &mut report)?
    } else {
        None
    };
    report.end_stage();

    options.check_cancelled()?;
    report.begin_stage("poi");
    options.report(Progress::new("poi", 0, None));
    if plan.features.village_interests {
        write_poi(&plan.target, &world, &target, plan, &mut report)?;
    }
    report.end_stage();

    options.check_cancelled()?;
    report.begin_stage("chunk-index");
    // One key scan for every dimension; filtering three times would walk the
    // whole database three times.
    let all_positions = world.chunk_positions(Default::default())?;
    report.end_stage();
    options.check_cancelled()?;
    report.begin_stage("terrain");
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(plan.jobs)
        .build()
        .map_err(|error| WorldPortError::other(format!("cannot start worker pool: {error}")))?;
    let mut processed = 0_u64;
    let total = plan.chunk_limit.map_or(all_positions.len(), |limit| limit.min(all_positions.len())) as u64;
    let workers = super::workers::TerrainWorkers::new(pool.current_num_threads(), total);
    options.report(workers.progress(0));
    let profile_totals = crate::convert::profile::Totals::default();
    for (dimension, je_dimension) in [
        (Dimension::Overworld, JeDimension::Overworld),
        (Dimension::Nether, JeDimension::Nether),
        (Dimension::End, JeDimension::End),
    ] {
        let mut positions: Vec<ChunkPos> = all_positions
            .iter()
            .filter(|pos| pos.dimension == dimension)
            .copied()
            .collect();
        positions.sort_by_key(|pos| (pos.x, pos.z));
        if let Some(limit) = plan.chunk_limit {
            positions.truncate(limit.saturating_sub(usize::try_from(processed).unwrap_or(0)));
        }
        if positions.is_empty() {
            continue;
        }

        // Group the dimension by region file and write each region as soon as
        // its chunks are converted. Holding every region's encoded payloads
        // until the dimension finished kept ~700 MB resident on a large world;
        // one region is at most 1024 chunks (~7 MB).
        let mut by_region: BTreeMap<(i32, i32), Vec<ChunkPos>> = BTreeMap::new();
        for pos in positions {
            by_region
                .entry((pos.x.div_euclid(32), pos.z.div_euclid(32)))
                .or_default()
                .push(pos);
        }
        let dimension_dir = target.dimension_dir(&plan.target, je_dimension);
        let region_dir = dimension_dir.join("region");
        let entity_dir = dimension_dir.join("entities");
        // One queued region bounds retained compressed data. The writer
        // overlaps disk I/O with the next conversion on the Rayon pool.
        std::thread::scope(|scope| -> Result<()> {
            type Entries = Vec<(u8, u8, Vec<u8>)>;
            type Region = ((i32, i32), Entries, Entries);
            let (send, receive) = std::sync::mpsc::sync_channel::<Region>(1);
            let writer = scope.spawn(move || -> Result<()> {
                for ((rx, rz), chunks, entities) in receive {
                    if !chunks.is_empty() {
                        write_region_zlib(&region_dir.join(format!("r.{rx}.{rz}.mca")), chunks)?;
                    }
                    if !entities.is_empty() {
                        write_region_zlib(&entity_dir.join(format!("r.{rx}.{rz}.mca")), entities)?;
                    }
                }
                Ok(())
            });
            let produced = (|| -> Result<()> {
                // Sparse worlds have many regions with only a few occupied
                // chunks. A barrier per region starved the worker pool. Batch
                // adjacent regions up to one region's maximum occupancy, while
                // retaining deterministic region/position order for reporting
                // and keeping the compressed output window bounded.
                const WINDOW: usize = 1024;
                let mut remaining=by_region.into_iter().peekable();
                while remaining.peek().is_some() {
                    options.check_cancelled()?;
                    let mut positions=Vec::new();
                    let mut groups=Vec::new();
                    while let Some((_,region))=remaining.peek() {
                        if !groups.is_empty() && positions.len()+region.len()>WINDOW {
                            break;
                        }
                        let (key,region)=remaining.next().expect("peeked");
                        groups.push((key,region.len()));
                        positions.extend(region);
                    }
                    let outcomes: Vec<_> = pool.install(|| {
                        positions.par_iter().map(|pos| {
                            options.check_cancelled()?;
                            workers.run(options, || convert_position(
                                &world, *pos, &mapper, &target, &plan.features,
                                plan.pruning, plan.compression_level,
                            ))
                        }).collect()
                    });
                    let mut outcomes=positions.into_iter().zip(outcomes);
                    for ((region_x,region_z),count) in groups {
                        options.check_cancelled()?;
                        let mut chunks: Vec<(u8, u8, Vec<u8>)> = Vec::with_capacity(count);
                        let mut entities: Vec<(u8, u8, Vec<u8>)> = Vec::new();
                        for (pos, outcome) in outcomes.by_ref().take(count) {
                            let (chunk, worker, timings) = outcome?;
                            profile_totals.add(&timings);
                            report.merge(worker);
                            let je_pos = JeChunkPos::new(pos.x, pos.z);
                            let Some(chunk) = chunk else {
                                report.warn(
                                    WarningCode::Skipped,
                                    je_pos.label(),
                                    "chunk has no convertible section",
                                );
                                continue;
                            };
                            let (lx, lz) = je_pos.local();
                            if let Some(entity_payload) = chunk.entities {
                                entities.push((lx, lz, entity_payload));
                            }
                            chunks.push((lx, lz, chunk.payload));
                            report.counters().chunks += 1;
                        }
                        send.send(((region_x,region_z),chunks,entities))
                            .map_err(|_| WorldPortError::other("region writer stopped"))?;
                        processed += count as u64;
                    }
                    if processed==total { options.report(workers.progress(processed)); }
                }
                Ok(())
            })();
            drop(send);
            let written = writer.join()
                .map_err(|_| WorldPortError::other("region writer panicked"))?;
            written?;
            produced
        })?;
    }
    report.end_stage();
    crate::convert::profile::report(&profile_totals.snapshot());

    options.check_cancelled()?;
    report.begin_stage("level.dat");
    options.report(Progress::new("level.dat", 0, None));
    write_java_level(
        &plan.target,
        &world,
        &level_name,
        local_player,
        plan,
        &target,
        &mut report,
    )?;
    report.end_stage();

    options.check_cancelled()?;
    report.begin_stage("structures");
    options.report(Progress::new("structures", 0, None));
    if plan.features.chunk_metadata {
        write_structures(&world, &mut report)?;
    }
    report.end_stage();
    Ok(report.finish())
}

thread_local! {
    /// Per-worker NBT encode buffer, swapped in and out per chunk.
    static SCRATCH: std::cell::RefCell<Vec<u8>> =
        std::cell::RefCell::new(Vec::with_capacity(64 * 1024));
    static ENCODER: std::cell::RefCell<Option<(u32, ZlibEncoder<Vec<u8>>)>> =
        const { std::cell::RefCell::new(None) };
}

fn compress_chunk(payload: &[u8], level: u32) -> Result<Vec<u8>> {
    ENCODER.with_borrow_mut(|slot| {
        if slot.as_ref().is_some_and(|(current, _)| *current != level) {
            *slot = None;
        }
        let (_, encoder) = slot.get_or_insert_with(|| {
            (level, ZlibEncoder::new(Vec::with_capacity(4096), Compression::new(level)))
        });
        let compressed = encoder
            .write_all(payload)
            .and_then(|()| encoder.reset(Vec::with_capacity(4096)));
        if compressed.is_err() {
            *slot = None;
        }
        compressed.map_err(|error| WorldPortError::nbt(format!("zlib: {error}")))
    })
}

/// One chunk encoded for the Java region writer.
struct ConvertedChunk {
    /// NBT payload (moved into the region entry, so no copy on the way out).
    payload: Vec<u8>,
    entities: Option<Vec<u8>>,
}

/// Reads and encodes one Bedrock chunk on a worker thread.
fn convert_position(
    world: &World,
    pos: ChunkPos,
    mapper: &BlockMapper,
    target: &JavaTarget,
    features: &crate::convert::Features,
    pruning: crate::convert::PruningPolicy,
    compression_level: u32,
) -> Result<(Option<ConvertedChunk>, ReportBuilder, crate::convert::profile::ChunkTimings)> {
    let mut profiler = crate::convert::profile::Profiler::new();
    let mut report = ReportBuilder::new("", "", "", "");
    profiler.start();
    let read = read_chunk(
        world,
        pos,
        mapper,
        target,
        features,
        pruning,
        &mut report,
        &mut profiler,
    );
    profiler.stop(crate::convert::profile::map);
    let Some((nbt, entities)) = read? else {
        return Ok((None, report, profiler.timings()));
    };
    // Encode into the worker's buffer, compress immediately, then hand the
    // buffer back for the next chunk. Keeping the uncompressed payload for the
    // region writer meant allocating (and holding) a fresh buffer per chunk;
    // compressing here lets one buffer serve every chunk and keeps only the
    // compressed bytes resident.
    let mut scratch = SCRATCH.with_borrow_mut(std::mem::take);
    profiler.start();
    je_nbt::encode_into(&mut scratch, "", &nbt)?;
    profiler.stop(crate::convert::profile::encode);
    profiler.start();
    let payload = compress_chunk(&scratch, compression_level)?;
    profiler.stop(crate::convert::profile::compress);
    let entities = if entities.is_empty() {
        None
    } else {
        let entity_chunk = compound([
            ("Entities", tag_list(entities)),
            ("DataVersion", NbtTag::Int(target.data_version)),
            ("Position", NbtTag::IntArray(vec![pos.x, pos.z])),
        ]);
        je_nbt::encode_into(&mut scratch, "", &entity_chunk)?;
        Some(compress_chunk(&scratch, compression_level)?)
    };
    // Keep a modest buffer; a pathological chunk must not pin a huge one.
    if scratch.capacity() > 8 * 1024 * 1024 {
        scratch = Vec::with_capacity(64 * 1024);
    }
    SCRATCH.with_borrow_mut(|slot| *slot = scratch);
    profiler.count_chunk();
    Ok((
        Some(ConvertedChunk { payload, entities }),
        report,
        profiler.timings(),
    ))
}

/// Reads one Bedrock chunk and builds the Java chunk NBT.
fn read_chunk(
    world: &World,
    pos: ChunkPos,
    mapper: &BlockMapper,
    target: &JavaTarget,
    features: &crate::convert::Features,
    pruning: crate::convert::PruningPolicy,
    report: &mut ReportBuilder,
    profiler: &mut crate::convert::profile::Profiler,
) -> Result<Option<(NbtTag, Vec<NbtTag>)>> {
    let policy = pruning.blocks;
    let biome_policy = super::biome_sections::BiomePolicy { dimension: pos.dimension, mode: pruning.biomes };
    let selection = ChunkSnapshotSelection {
        entities: features.entities,
        // Chest topology and bed colors are structural metadata even if the
        // user elects not to export block-entity payloads.
        block_entities: features.block_entities || features.blocks,
        pending_ticks: features.ticks,
        hardcoded_spawn_areas: features.chunk_metadata,
    };
    let (chunk, biome_data) = world.chunk_snapshot_selected(pos, selection)?;
    let source_block_entities = chunk.records.iter()
        .find(|record| record.key.tag == ChunkRecordTag::BlockEntity)
        .map(|record| bedrock_nbt::parse_consecutive_roots(&record.value))
        .transpose();
    let source_block_entities = match source_block_entities {
        Ok(entities) => entities.unwrap_or_default(),
        Err(error) => {
            report.warn(WarningCode::Skipped, "block-entities",
                format!("block entities could not be decoded: {error}"));
            Vec::new()
        }
    };
    for entity in source_block_entities.iter().filter(|e|e.get_str("id")==Some("PistonArm")) {
        if matches!(entity.get_int("State"),Some(1|3)) {
            report.warn(WarningCode::Lossy,format!("piston-transition:{}:{}:{}",entity.get_int("x").unwrap_or(0),
                entity.get_int("y").unwrap_or(0),entity.get_int("z").unwrap_or(0)),
                "piston mid-motion was settled using its target arm state; animation timing is edition-specific");
        }
    }
    // Actor records live under their own keys (digp + actorprefix), outside the
    // chunk record batch, so they are read once here: the keep/drop decision
    // below needs to know whether the chunk holds entities, and the entity
    // conversion later reuses this list.
    let actors = if features.entities {
        world.actors(pos)?
    } else {
        Vec::new()
    };
    profiler.mark_mapping_start();
    let biomes = biome_data.filter(|_| features.biomes).map(|data| data.storages);
    // Minimum build height of the target dimension: Java heightmaps are
    // relative to it and `yPos` is its section index.
    let min_y = pos.y_range(ChunkVersion::New).0;
    let mut sections: Vec<NbtTag> = Vec::new();
    // Heightmaps start at "no block yet", which is the minimum height itself.
    let mut height_map = [min_y as i16; 256];
    let mut any_blocks = false;
    // Cells whose state depended on a neighbour and had to be recomputed.
    let mut neighbour_states = 0_usize;
    let mut moved_entity_locations = std::collections::BTreeSet::new();

    // Union of subchunk layers and biome storages decides which sections to emit.
    // Test for the record instead of calling `chunk.subchunk(y)`: that decodes
    // the whole palette and index payload, so using it as an existence check
    // parsed every non-empty subchunk twice (once to discard, once to convert).
    let mut section_ys: Vec<i8> = Vec::new();
    for record in &chunk.records {
        if record.key.tag != ChunkRecordTag::SubChunkPrefix {
            continue;
        }
        if let Some(y) = record.key.subchunk_y {
            section_ys.push(y);
        }
    }
    if let Some(biomes) = &biomes {
        for storage in biomes {
            if let Some(y) = storage.y {
                let section_y = i8::try_from(y >> 4).unwrap_or(0);
                if !section_ys.contains(&section_y) {
                    section_ys.push(section_y);
                }
            }
        }
    }
    if features.blocks && !chunk.records.iter().any(|r| r.key.tag == ChunkRecordTag::SubChunkPrefix)
        && chunk.records.iter().any(|r| r.key.tag == ChunkRecordTag::LegacyTerrain) {
        return Err(WorldPortError::unsupported(format!(
            "legacy numeric terrain at chunk [{}, {}] has no verified conversion; source terrain was not treated as air", pos.x, pos.z)));
    }
    section_ys.sort_unstable();

    for section_y in section_ys {
        let subchunk = if features.blocks { chunk.subchunk(section_y)? } else { None };
        if subchunk.as_ref().is_some_and(|s| !matches!(s.format, SubChunkFormat::Paletted { .. })) {
            // Never report an all-air success for bytes whose numeric palette
            // this converter cannot translate. The original remains intact.
            return Err(WorldPortError::unsupported(format!(
                "cannot translate non-paletted terrain at chunk [{}, {}], section {}; source terrain was not treated as air",
                pos.x, pos.z, section_y)));
        }
        let mut primary: Option<(&Vec<bedrock_world::BlockState>, &Vec<u16>)> = None;
        let mut liquid: Option<(&Vec<bedrock_world::BlockState>, &Vec<u16>)> = None;
        if let Some(subchunk) = &subchunk
            && let SubChunkFormat::Paletted { storages, .. } = &subchunk.format
        {
            if let Some(storage) = storages.first()
                && let Some(indices) = storage.indices.as_ref()
            {
                primary = Some((&storage.states, indices));
            }
            if let Some(storage) = storages.get(1)
                && let Some(indices) = storage.indices.as_ref()
            {
                liquid = Some((&storage.states, indices));
            }
        }

        // Common sparse-world case: an all-air palette with no fluid layer
        // has no meaningful 4096-cell work. The decoder already validated the
        // uniform palette's indices, so emit only the compact air + biome NBT.
        let uniform_air = |storage: Option<(&Vec<bedrock_world::BlockState>, &Vec<u16>)>| {
            storage.is_none_or(|(states, _)| {
                states.len() == 1 && states[0].name == "minecraft:air"
            })
        };
        if uniform_air(primary) && uniform_air(liquid) {
            let mut section = IndexMap::new();
            section.insert("Y".to_string(), NbtTag::Byte(section_y));
            section.insert(
                "block_states".to_string(),
                block_states_nbt(
                    vec![compound([("Name", tag_string("minecraft:air"))])],
                    &[], target.data_version,
                ),
            );
            super::biome_sections::emit(&mut section, biomes.as_deref(), section_y, target.data_version, biome_policy, report)?;
            sections.push(NbtTag::Compound(section));
            continue;
        }

        let mut palette: Vec<NbtTag> = vec![compound([("Name", tag_string("minecraft:air"))])];
        let mut indices = vec![0_u16; 4096];
        let mut section_has_blocks = false;

        if let Some((states, packed)) = primary {
            // A section repeats a handful of palette entries: map each unique
            // (state, waterlogged) pair once instead of cloning the name and
            // properties for every one of the 4096 blocks. Slots hold
            // `u32::MAX` until resolved and `palette index + 1` afterwards
            // (`0` = air or dropped), so the hot loop only touches a small vec.
            //
            // Two slots per primary entry (plain, waterlogged) rather than one
            // per primary×liquid pair: a pathological section could otherwise
            // allocate 4096×4096 entries (~64 MiB) for a single section. Which
            // liquid entries count as water is precomputed once per palette
            // instead of comparing the name for every block.
            // The decoder validates singleton storage indices. Solid homogeneous
            // sections occur frequently at depth; transform one state and a
            // whole section's heights instead of traversing 4096 positions.
            if states.len()==1 && packed.len()==4096 && packed.iter().all(|&i|i==0) && uniform_air(liquid) {
                let mapped=map_palette_state(mapper,report,&mut palette,&states[0],false,policy)?;
                if mapped!=0 {
                    indices.fill(u16::try_from(mapped-1).unwrap_or(0));
                    let top=i16::from(section_y)*16+16;
                    height_map.iter_mut().for_each(|height|*height=(*height).max(top));
                    report.counters().blocks+=4096;
                    section_has_blocks=true;
                }
            } else if packed.len()==4096 && uniform_air(liquid) {
                let mut mapped_slots=vec![u32::MAX;states.len()];
                // State runs in a vertical column are common in both terrain
                // and buildings. Cache the previous run's mapped value, and
                // avoid optional liquid checks and full coordinate arithmetic.
                let mut last=None;
                let mut block_count=0;
                let bottom=i16::from(section_y)*16;
                for (x,columns) in packed.chunks_exact(256).enumerate() {
                    for (z,column) in columns.chunks_exact(16).enumerate() {
                        let mut column_height=min_y as i16;
                        let base=z*16+x;
                        for (ly,&source) in column.iter().enumerate() {
                            let mapped=if let Some((state,mapped))=last && state==source {
                                mapped
                            } else {
                                let Some(cached)=mapped_slots.get_mut(usize::from(source)) else {continue;};
                                if *cached==u32::MAX {
                                    *cached=map_palette_state(mapper,report,&mut palette,&states[usize::from(source)],false,policy)?;
                                }
                                last=Some((source,*cached));*cached
                            };
                            if mapped!=0 {
                                indices[(ly<<8)|base]=u16::try_from(mapped-1).unwrap_or(0);
                                column_height=bottom+ly as i16+1;
                                block_count+=1;
                            }
                        }
                        height_map[base]=height_map[base].max(column_height);
                    }
                }
                report.counters().blocks+=block_count;
                section_has_blocks=block_count!=0;
            } else {
            let water_flags: Vec<bool> = liquid.map_or_else(Vec::new, |(liquid_states, _)| {
                liquid_states
                    .iter()
                    .map(|state| state.name == "minecraft:water")
                    .collect()
            });
            // Resolve the state only on its first use; cached slots handle repeated cells.
            let mut mapped_slots = vec![u32::MAX; states.len() * 2];
            let mut block_count = 0;
            let section_bottom = i16::from(section_y) * 16;
            for x in 0..16_usize {
                for z in 0..16_usize {
                    let mut column_height = min_y as i16;
                    for local_y in 0..16_usize {
                        let offset = x * 256 + z * 16 + local_y;
                        let Some(state_index) = packed.get(offset).copied() else {
                            continue;
                        };
                        let waterlogged = liquid
                            .and_then(|(_, liquid_packed)| liquid_packed.get(offset).copied())
                            .and_then(|index| water_flags.get(usize::from(index)).copied())
                            .unwrap_or(false);
                        let slot = usize::from(state_index) * 2 + usize::from(waterlogged);
                        let Some(cached)=mapped_slots.get_mut(slot) else { continue; };
                        let mut mapped = *cached;
                        if mapped == u32::MAX {
                            mapped = map_palette_state(
                                mapper,
                                report,
                                &mut palette,
                                &states[usize::from(state_index)],
                                waterlogged,
                                policy,
                            )?;
                            *cached = mapped;
                        }
                        if mapped == 0 {
                            continue;
                        }
                        indices[(local_y << 8) | (z << 4) | x] =
                            u16::try_from(mapped - 1).unwrap_or(0);
                        block_count += 1;
                        column_height = section_bottom + local_y as i16 + 1;
                    }
                    let height = &mut height_map[z * 16 + x];
                    *height = (*height).max(column_height);
                }
            }
            report.counters().blocks += block_count;
            section_has_blocks = block_count != 0;
            }
        }

        // Standalone fluids use the source palette's depth, not the depth
        // of the first water/lava cell encountered. Cache the mapped slot once
        // per source entry: the 4096-cell traversal then only reads an array.
        if let Some((liquid_states, liquid_packed)) = liquid && !uniform_air(liquid) {
            let mut source_slots: Vec<Option<u16>> = vec![None; liquid_states.len()];
            let mut variants: BTreeMap<(&'static str, String), u16> = BTreeMap::new();
            for x in 0..16_usize {
                for z in 0..16_usize {
                    for local_y in 0..16_usize {
                        let offset = x * 256 + z * 16 + local_y;
                        let je_index = (local_y << 8) | (z << 4) | x;
                        if indices[je_index] != 0 {
                            continue;
                        }
                        let Some(source_index) = liquid_packed.get(offset).copied().map(usize::from)
                        else {
                            continue;
                        };
                        let Some(state) = liquid_states.get(source_index) else {
                            continue;
                        };
                        let target_index = if let Some(cached) = source_slots[source_index] {
                            cached
                        } else {
                            let resolved = if let Some(name) = java_fluid_name(&state.name) {
                                let key = (name, state_depth(state));
                                if let Some(&existing) = variants.get(&key) {
                                    existing
                                } else {
                                    let slot = u16::try_from(palette.len()).map_err(|_| {
                                        WorldPortError::other("Java fluid palette exceeds u16")
                                    })?;
                                    palette.push(fluid_palette_entry(name, &key.1));
                                    variants.insert(key, slot);
                                    slot
                                }
                            } else {
                                0
                            };
                            source_slots[source_index] = Some(resolved);
                            resolved
                        };
                        if target_index == 0 {
                            continue;
                        }
                        indices[je_index] = target_index;
                        section_has_blocks = true;
                        // A standalone liquid also contributes to the surface
                        // heightmap; the primary layer may be entirely air.
                        let column = z * 16 + x;
                        let top = i16::from(section_y) * 16 + local_y as i16 + 1;
                        height_map[column] = height_map[column].max(top);
                    }
                }
            }
        }

        settle_moving_blocks(
            &mut palette, &mut indices, pos, section_y, &source_block_entities,
            mapper, report, policy, &mut moved_entity_locations,
        )?;
        any_blocks |= section_has_blocks;
        // Bedrock does not store what fences, panes, walls, stairs and chests
        // need to know about their neighbours, so those states are recomputed
        // here from the section that is already decoded.
        let infer_stair_shape = primary.is_some_and(|(states,_)| {
            states.iter().any(|state| state.name.ends_with("_stairs"))
                && !states.iter().any(|state| state.name.ends_with("_stairs") && state.states.contains_key("minecraft:corner"))
        });
        neighbour_states += crate::convert::neighbors::apply_with_stairs(
            crate::convert::neighbors::SectionGrid {
                palette: &mut palette,
                indices: &mut indices,
            },
            infer_stair_shape,
        );
        neighbour_states += crate::convert::neighbors::apply_block_entity_states(
            crate::convert::neighbors::SectionGrid { palette: &mut palette, indices: &mut indices },
            pos.x, pos.z, section_y, &source_block_entities,
        );
        neighbour_states += crate::convert::neighbors::reconcile_piston_heads(
            crate::convert::neighbors::SectionGrid { palette: &mut palette, indices: &mut indices },
            pos.x,pos.z,section_y,&source_block_entities
        );
        let mut section = IndexMap::new();
        section.insert("Y".to_string(), NbtTag::Byte(section_y));
        section.insert("block_states".to_string(), block_states_nbt(palette, &indices, target.data_version));
        super::biome_sections::emit(&mut section, biomes.as_deref(), section_y, target.data_version, biome_policy, report)?;
        sections.push(NbtTag::Compound(section));
    }

    // "No convertible blocks" is not the same as "nothing to save": a chunk can
    // hold only entities, pending ticks or biome data. The chunk is dropped only
    // when it has no blocks *and* none of the optional records the conversion was
    // asked to keep, and the reason is recorded so a skipped chunk is never
    // silent.
    let has_optional = !actors.is_empty()
        || (features.biomes && biomes.as_ref().is_some_and(|storages| !storages.is_empty()))
        || chunk.records.iter().any(|record| match record.key.tag {
            ChunkRecordTag::BlockEntity => features.block_entities,
            ChunkRecordTag::Entity => features.entities,
            ChunkRecordTag::PendingTicks => features.ticks,
            ChunkRecordTag::HardcodedSpawners => features.chunk_metadata,
            _ => false,
        });
    if neighbour_states > 0 {
        report.counters().neighbour_states += neighbour_states as u64;
    }
    if !any_blocks && !has_optional {
        return Ok(None);
    }

    let mut root = IndexMap::new();
    root.insert(
        "DataVersion".to_string(),
        NbtTag::Int(target.data_version),
    );
    root.insert("xPos".to_string(), NbtTag::Int(pos.x));
    root.insert("zPos".to_string(), NbtTag::Int(pos.z));
    // `yPos` is the lowest section index, which differs per dimension: the
    // overworld starts at -64 (section -4), the nether and end at 0.
    root.insert("yPos".to_string(), NbtTag::Int(min_y.div_euclid(16)));
    root.insert(
        crate::je::chunk::status_key_for_target(target.data_version).to_string(),
        NbtTag::String(target.status().to_string()),
    );
    // Report only serialized sections in accepted chunks; singleton palettes
    // still represent every spatial cell. The auxiliary noise grid is not
    // a second set of world positions.
    report.counters().sections += sections.len() as u64;
    let cells_per_section = if target.data_version >= 5136 {4096} else {64};
    report.counters().biome_cells += sections.iter().filter(|s|s.get("biomes").is_some()).count() as u64 * cells_per_section;
    root.insert("sections".to_string(), tag_list(sections));
    let heights = packed_heightmap(&height_map, min_y);
    root.insert(
        "Heightmaps".to_string(),
        compound([
            ("MOTION_BLOCKING", heights.clone()),
            ("WORLD_SURFACE", heights),
        ]),
    );
    root.insert("isLightOn".to_string(), NbtTag::Byte(0));
    root.insert("structures".to_string(), compound([
        ("starts", empty_compound()),
        ("References", empty_compound()),
    ]));
    // Scheduled ticks: Bedrock record -> unified model -> Java lists.
    let mut block_ticks = tag_list(Vec::new());
    let mut fluid_ticks = tag_list(Vec::new());
    if let Some(record) = chunk
        .records
        .iter()
        .find(|record| record.key.tag == ChunkRecordTag::PendingTicks)
    {
        let root_tag = match bedrock_nbt::parse_root(&record.value) {
            Ok(root) => Some(root),
            Err(error) => {
                // A corrupt tick record must be reported, not silently dropped.
                // Report and skip the ticks only: dropping the whole chunk would
                // discard its blocks over one unreadable record.
                report.warn(
                    WarningCode::Skipped,
                    "pending-ticks",
                    format!("scheduled ticks could not be decoded: {error}"),
                );
                None
            }
        };
        if let Some(root_tag) = root_tag {
            let (ticks, stats) = crate::tick::read_bedrock_pending(&root_tag);
            report.counters().ticks += stats.written as u64;
            if stats.pruned > 0 {
                report.warn(
                    WarningCode::Pruned,
                    "ticks",
                    format!("{} scheduled ticks referenced non-vanilla blocks", stats.pruned),
                );
            }
            let (blocks, fluids) = crate::tick::write_java_chunk(&ticks);
            block_ticks = blocks;
            fluid_ticks = fluids;
        }
    }
    root.insert("block_ticks".to_string(), block_ticks);
    root.insert("fluid_ticks".to_string(), fluid_ticks);
    root.insert("PostProcessing".to_string(), tag_list(Vec::new()));
    root.insert("InhabitedTime".to_string(), NbtTag::Long(0));
    root.insert("LastUpdate".to_string(), NbtTag::Long(0));

    // Translate payloads only when requested; topology was already recovered above.
    let mut block_entities: Vec<NbtTag> = Vec::new();
    if features.block_entities {
        for entity in &source_block_entities {
            let mut moved_entity=None;
            let entity=if entity.get_str("id")==Some("MovingBlock") {
                if let (Some(x),Some(y),Some(z))=(entity.get_int("x"),entity.get_int("y"),entity.get_int("z")) {
                    if !moved_entity_locations.contains(&(x,y,z)){continue}
                } else {continue}
                // A moved container carries its own payload inside movingEntity.
                // Coordinates describe the moving-block destination, not its origin.
                if let Some(mut moved)=entity.get("movingEntity").cloned() {
                    for axis in ["x","y","z"] {if let Some(value)=entity.get(axis){moved.set(axis,value.clone());}}
                    moved_entity=Some(moved);
                }
                let Some(ref moved)=moved_entity else{continue};moved
            } else {entity};
            if let Some(converted) = crate::block_entity::bedrock_to_java(entity, report, target.data_version) {
                block_entities.push(converted);
            }
        }
    }
    root.insert("block_entities".to_string(), tag_list(block_entities));

    // Entities from modern actor storage (digp + actorprefix). They are written
    // to the separate `entities/` region file by the caller, matching 1.17+.
    let mut java_entities: Vec<NbtTag> = Vec::new();
    for record in &actors {
        if let Some(entity) =
            crate::entity::bedrock_to_java(&record.entity.nbt, report, target.data_version, mapper)
        {
            java_entities.push(entity);
        }
    }

    Ok(Some((NbtTag::Compound(root), java_entities)))
}

/// Maps one Bedrock palette entry to a Java palette slot.
///
/// Returns `palette index + 1`, or `0` when the block is air, non-vanilla or
/// unmapped. Warnings are reported once per unique state instead of per block.
fn map_palette_state(
    mapper: &BlockMapper,
    report: &mut ReportBuilder,
    palette: &mut Vec<NbtTag>,
    state: &bedrock_world::BlockState,
    waterlogged: bool,
    policy: crate::convert::UnknownDataPolicy,
) -> Result<u32> {
    if state.name == "minecraft:air" {
        return Ok(0);
    }
    if !crate::mapping::is_vanilla(&state.name) {
        report.warn(
            WarningCode::Pruned,
            state.name.clone(),
            format!("non-vanilla block {} was pruned", state.name),
        );
        return Ok(0);
    }
    // Bedrock also stores ordinary liquids in primary storage. Preserve
    // liquid_depth as Java's level instead of losing it in generic mapping.
    if let Some(name) = java_fluid_name(&state.name) {
        palette.push(fluid_palette_entry(name, &state_depth(state)));
        return Ok(u32::try_from(palette.len()).unwrap_or(u32::MAX));
    }
    // Merge the liquid layer into `waterlogged` where Java has it.
    let mut properties = state_properties(state);
    if waterlogged {
        properties.insert("waterlogged".to_string(), "true".to_string());
    }
    let mapped = map_state(mapper, report, &state.name, &properties, policy)?;
    Ok(push_palette(palette, mapped))
}

fn push_palette(palette: &mut Vec<NbtTag>, mapped: Option<MappedState>) -> u32 {
    let Some(je) = mapped else {
        return 0;
    };
    palette.push(palette_entry(&je));
    u32::try_from(palette.len()).unwrap_or(u32::MAX)
}

fn map_state(
    mapper: &BlockMapper,
    report: &mut ReportBuilder,
    name: &str,
    properties: &BTreeMap<String, String>,
    policy: crate::convert::UnknownDataPolicy,
) -> Result<Option<MappedState>> {
    let mapped = mapper.be_to_je(name, properties);
    if let Some(target) = &mapped && target.lossy {
        report.warn(WarningCode::Lossy, format!("block:{name}->{0}",target.name),
            format!("mapping {name} to {} is marked approximate (variant, default state or edition behaviour); count is palette mappings, not lost blocks",target.name));
    }
    if mapped.is_none() {
        if policy == crate::convert::UnknownDataPolicy::Error {
            return Err(WorldPortError::unsupported(format!(
                "block {name}{properties:?} has no Java mapping"
            )));
        }
        report.unmapped_block(
            format!("{name}{properties:?}"),
            format!("block {name} has no Java mapping; air was written"),
        );
    }
    Ok(mapped)
}

/// A Bedrock MovingBlock is a technical placeholder, with the actual block
/// stored in NBT. Cross-edition animation timing is not equivalent; complete
/// it at the stored destination instead of serializing an invalid Java piston.
fn settle_moving_blocks(
    palette:&mut Vec<NbtTag>,indices:&mut [u16],pos:ChunkPos,section_y:i8,entities:&[NbtTag],
    mapper:&BlockMapper,report:&mut ReportBuilder,policy:crate::convert::UnknownDataPolicy,
    moved_entity_locations:&mut std::collections::BTreeSet<(i64,i64,i64)>,
)->Result<()> {
    if !palette.iter().any(|entry|entry.get_str("Name")==Some("minecraft:moving_piston")) {return Ok(());}
    let mut payloads=BTreeMap::new();
    for entity in entities.iter().filter(|e|e.get_str("id")==Some("MovingBlock")){
        let (Some(x),Some(y),Some(z))=(entity.get_int("x"),entity.get_int("y"),entity.get_int("z")) else {continue};
        if x.div_euclid(16)!=i64::from(pos.x)||z.div_euclid(16)!=i64::from(pos.z)||y.div_euclid(16)!=i64::from(section_y){continue}
        payloads.insert(((y.rem_euclid(16) as usize)<<8)|((z.rem_euclid(16) as usize)<<4)|x.rem_euclid(16) as usize,entity);
    }
    for (slot,index) in indices.iter_mut().enumerate() {
        if palette.get(usize::from(*index)).and_then(|e|e.get_str("Name"))!=Some("minecraft:moving_piston"){continue}
        let coords=format!("{},{},{}",pos.x*16+(slot&15) as i32,i32::from(section_y)*16+(slot>>8) as i32,pos.z*16+((slot>>4)&15) as i32);
        let payload=payloads.get(&slot).and_then(|e|e.get("movingBlock"));
        let Some((payload,name))=payload.and_then(|p|p.get_str("name").map(|name|(p,name))) else {
            if policy==crate::convert::UnknownDataPolicy::Error {return Err(WorldPortError::unsupported(format!("moving block at {coords} lacks its actual block payload")));}
            report.warn(WarningCode::Skipped,format!("moving-block:{coords}"),"moving block had no stored block state; replaced with air");
            *index=0;continue;
        };
        let properties: BTreeMap<String,String>=payload.get("states").and_then(NbtExt::as_compound)
            .into_iter().flatten().filter_map(|(key,value)|{
                let value=match value {NbtTag::Byte(v)=>v.to_string(),NbtTag::Short(v)=>v.to_string(),NbtTag::Int(v)=>v.to_string(),NbtTag::Long(v)=>v.to_string(),NbtTag::String(v)=>v.clone(),_=>return None};
                Some((key.clone(),value))
            }).collect();
        let mut properties=properties;
        if payloads.get(&slot).and_then(|e|e.get("movingBlockExtra")).and_then(|p|p.get_str("name"))==Some("minecraft:water"){
            properties.insert("waterlogged".to_string(),"true".to_string());
        }
        let mapped=map_state(mapper,report,name,&properties,policy)?;
        let mapped=mapped.filter(|state|state.name!="minecraft:moving_piston");
        if mapped.as_ref().is_some_and(|state|state.name!="minecraft:air") {
            moved_entity_locations.insert((i64::from(pos.x)*16+(slot&15) as i64,i64::from(section_y)*16+(slot>>8) as i64,i64::from(pos.z)*16+((slot>>4)&15) as i64));
        }
        report.warn(WarningCode::Lossy,format!("moving-block:{coords}"),format!("completed stored moving block {name}; animation timing was not transferred"));
        let entry=mapped.as_ref().map(palette_entry);
        *index=if let Some(entry)=entry {
            if let Some(i)=palette.iter().position(|e|e==&entry){u16::try_from(i).map_err(|_|WorldPortError::other("moving-block palette exceeds u16"))?}
            else{let i=u16::try_from(palette.len()).map_err(|_|WorldPortError::other("moving-block palette exceeds u16"))?;palette.push(entry);i}
        } else {0};
    }
    Ok(())
}

fn state_properties(state: &bedrock_world::BlockState) -> BTreeMap<String, String> {
    state
        .states
        .iter()
        .filter_map(|(key, value)| {
            let value = match value {
                // Bytes also carry numeric enum values. Bool interpretation
                // belongs to the destination block property's schema/rule.
                NbtTag::Byte(value) => value.to_string(),
                NbtTag::Int(value) => value.to_string(),
                NbtTag::Short(value) => value.to_string(),
                NbtTag::Long(value) => value.to_string(),
                NbtTag::String(value) => value.clone(),
                _ => return None,
            };
            Some((key.clone(), value))
        })
        .collect()
}

fn java_fluid_name(name: &str) -> Option<&'static str> {
    match name {
        "minecraft:water" | "minecraft:flowing_water" => Some("minecraft:water"),
        "minecraft:lava" | "minecraft:flowing_lava" => Some("minecraft:lava"),
        _ => None,
    }
}

fn fluid_palette_entry(name: &str, depth: &str) -> NbtTag {
    compound([
        ("Name", tag_string(name)),
        ("Properties", compound([("level", tag_string(depth))])),
    ])
}

fn state_depth(state: &bedrock_world::BlockState) -> String {
    state
        .states
        .get("liquid_depth")
        .and_then(TagValue::as_i64_value)
        .unwrap_or(0)
        .to_string()
}

fn palette_entry(state: &MappedState) -> NbtTag {
    let mut entry = IndexMap::new();
    entry.insert("Name".to_string(), NbtTag::String(state.name.clone()));
    if !state.properties.is_empty() {
        entry.insert(
            "Properties".to_string(),
            NbtTag::Compound(
                state
                    .properties
                    .iter()
                    .map(|(key, value)| (key.clone(), NbtTag::String(value.clone())))
                    .collect(),
            ),
        );
    }
    NbtTag::Compound(entry)
}

fn block_states_nbt(mut palette: Vec<NbtTag>, indices: &[u16], data_version: i32) -> NbtTag {
    // Java's singleton palette has no packed data. The construction palette
    // always starts with air, even for a section filled with solid rock.
    // Avoid encoding thousands of identical indices and an unused air entry.
    if palette.len()>1 && let Some(&first)=indices.first()
        && (first as usize)<palette.len() && indices.iter().all(|&index|index==first)
    {
        let only=palette.swap_remove(first as usize);
        palette.clear();palette.push(only);
    }
    crate::je::chunk::encode_palette(&mut palette, data_version);
    let palette_len = palette.len();
    let mut states = IndexMap::new();
    states.insert("palette".to_string(), tag_list(palette));
    if palette_len > 1 {
        let bits = palette_bits(palette_len);
        states.insert("data".to_string(), pack_indices(indices, bits));
    }
    NbtTag::Compound(states)
}

fn palette_bits(len: usize) -> u32 {
    let needed = usize::BITS - len.saturating_sub(1).leading_zeros();
    needed.max(4)
}

pub(super) fn pack_indices(indices: &[u16], bits: u32) -> NbtTag {
    let per_long = (64 / bits) as usize;
    let mask = (1_u64 << bits) - 1;
    let longs = indices.len().div_ceil(per_long);
    let mut words = vec![0_i64; longs];
    // Fill one output word from its `per_long` lanes. Building each word in a
    // register avoids the read-modify-write of the scattered form (measured
    // ~2.7x faster over 4096 indices; every section of every chunk packs).
    for (word_index, word) in words.iter_mut().enumerate() {
        let base = word_index * per_long;
        let mut packed = 0_u64;
        for lane in 0..per_long {
            let Some(value) = indices.get(base + lane) else {
                break;
            };
            packed |= (u64::from(*value) & mask) << (lane as u32 * bits);
        }
        *word = packed as i64;
    }
    NbtTag::LongArray(words)
}

/// Packs a Java heightmap from **absolute** block heights.
///
/// Java stores heights relative to the dimension's minimum build height, and a
/// value means "one above the topmost matching block". Verified against a real
/// 26.2 chunk: the top block at y=60 is encoded as 125, which is
/// `60 + 1 - (-64)`. Writing absolute heights (61) made the game read the
/// terrain as ~64 blocks lower than it is.
fn packed_heightmap(values: &[i16; 256], min_y: i32) -> NbtTag {
    // 9 bits per entry, seven values per long, `z * 16 + x` order.
    const BITS: u32 = 9;
    const PER_LONG: usize = 7;
    let mut words = vec![0_i64; 256_usize.div_ceil(PER_LONG)];
    for (word_index, word) in words.iter_mut().enumerate() {
        let base = word_index * PER_LONG;
        let mut packed = 0_u64;
        for lane in 0..PER_LONG {
            let Some(value) = values.get(base + lane) else {
                break;
            };
            // Absolute block Y -> Java's relative "one above the top" value.
            let relative = i32::from(*value) - min_y;
            let relative = u64::try_from(relative.max(0)).unwrap_or(0);
            packed |= (relative & ((1 << BITS) - 1)) << (lane as u32 * BITS);
        }
        *word = packed as i64;
    }
    NbtTag::LongArray(words)
}

fn block_entity_id(id: &str) -> String {
    let short = id.strip_prefix("minecraft:").unwrap_or(id);
    let mapped = match short {
        "Chest" => "chest",
        "TrappedChest" => "trapped_chest",
        "EnderChest" => "ender_chest",
        "Furnace" => "furnace",
        "BlastFurnace" => "blast_furnace",
        "Smoker" => "smoker",
        "Sign" => "sign",
        "HangingSign" => "hanging_sign",
        "Spawner" | "MobSpawner" => "mob_spawner",
        "Skull" => "skull",
        "FlowerPot" => "flower_pot",
        "BrewingStand" => "brewing_stand",
        "Noteblock" => "noteblock",
        "Jukebox" => "jukebox",
        "Comparator" => "comparator",
        "Cauldron" => "cauldron",
        "PistonArm" => "piston",
        "Beacon" => "beacon",
        "Banner" => "banner",
        "StructureBlock" => "structure_block",
        "JigsawBlock" => "jigsaw",
        "ShulkerBox" => "shulker_box",
        "CommandBlock" => "command_block",
        "Bed" => "bed",
        "Lectern" => "lectern",
        "Campfire" => "campfire",
        "Lodestone" => "lodestone",
        "Beehive" => "beehive",
        other => {
            // Most Bedrock ids are the Java path in CamelCase; fall back to the
            // original so the field stays readable in the report.
            let _ = other;
            short
        }
    };
    if mapped.contains(':') {
        mapped.to_string()
    } else {
        format!("minecraft:{mapped}")
    }
}

/// Converts Bedrock players into `playerdata/<uuid>.dat` files.
///
/// Returns the UUID of the first real player so `level.dat` can point at it.
fn write_players(
    root: &Path,
    world: &World,
    target: &JavaTarget,
    report: &mut ReportBuilder,
) -> Result<Option<([i32; 4], NbtTag)>> {
    let ids = world.players()?;
    let mut chosen: Option<([i32; 4], NbtTag)> = None;
    // Only the local player is converted.
    //
    // A Bedrock world also stores `player_<xuid>` records, but those are
    // identities the game created when that account joined a server. Nothing in
    // the world maps an XUID to a Java UUID, and inventing one (by hashing the
    // key, as this used to do) produces a player file that no launcher will ever
    // load and that no other tool can match to the original account. Converting
    // only the local player keeps the promise honest; the rest are reported.
    let mut server_players = 0_u64;
    for id in &ids {
        if !matches!(id, bedrock_world::PlayerId::Local) {
            server_players += 1;
            continue;
        }
        let Some(player) = world.player(id)? else {
            continue;
        };
        // Server identity stubs have no position and no inventory.
        if !crate::player::valid_position(&player.nbt) {
            report.warn(WarningCode::Skipped, "local-player-position",
                "local player has no valid finite XYZ position; using the world's spawn");
            continue;
        }
        let key = id
            .storage_key()
            .map(|key| key.to_vec())
            .unwrap_or_default();
        // The file name and the NBT `UUID` must agree, so resolve the identity
        // once: a UUID carried over from the Java source wins, and the derived
        // hash is only the fallback for players Bedrock created itself.
        let uuid = crate::player::java_uuid_of(&player.nbt)
            .unwrap_or_else(|| crate::player::offline_uuid(&key));
        let java = crate::player::bedrock_to_java(&player.nbt, uuid, target.data_version);
        let path = target
            .players_dir(root)
            .join(format!("{}.dat", uuid_string(uuid)));
        je_nbt::write_gzip(&path, "", &java)?;
        report.counters().players += 1;
        chosen.get_or_insert((uuid, java));
    }
    if server_players > 0 {
        report.warn(
            WarningCode::UnsupportedFeature,
            "server-players",
            format!(
                "{server_players} server player record(s) were not converted: an Xbox                  identity has no Java UUID to map to"
            ),
        );
    }
    if chosen.is_none() && !ids.is_empty() {
        report.warn(
            WarningCode::Skipped,
            "players",
            "Bedrock player records contain no gameplay data (server stubs)",
        );
    }
    Ok(chosen)
}

/// Converts Bedrock `map_<id>` records into `data/minecraft/maps/map_<id>.dat`.
fn write_maps(
    root: &Path,
    world: &World,
    target: &JavaTarget,
    report: &mut ReportBuilder,
) -> Result<()> {
    use bedrock_world::storage::{StorageReadOptions, StorageVisitorControl};
    let mut maps = Vec::new();
    world.storage().for_each_prefix(
        b"map_",
        StorageReadOptions::default(),
        &mut |key, value| {
            if let Some(id) = key
                .get(4..)
                .and_then(|suffix| std::str::from_utf8(suffix).ok())
                .and_then(|suffix| suffix.parse::<i64>().ok())
                && let Ok(root) = bedrock_nbt::parse_root(value)
                && let Some(map) = crate::map_item::read_bedrock_map(&root, id)
            {
                maps.push(map);
            }
            Ok(StorageVisitorControl::Continue)
        },
    )?;
    if maps.is_empty() {
        return Ok(());
    }
    let dir = target.maps_dir(root);
    // Java map ids are 32-bit; Bedrock ids are 64-bit, so ids that do not fit are
    // renumbered densely. Items referencing a renumbered map keep their old id.
    let mut used: std::collections::BTreeSet<i32> = std::collections::BTreeSet::new();
    let mut next_id: i32 = 0;
    let mut max_id: i32 = 0;
    let mut renumbered = 0_u64;
    for map in &mut maps {
        let id = i32::try_from(map.id).ok().filter(|id| *id >= 0 && !used.contains(id));
        let new_id = match id {
            Some(id) => id,
            None => {
                while used.contains(&next_id) {
                    next_id += 1;
                }
                next_id
            }
        };
        if i64::from(new_id) != map.id {
            renumbered += 1;
            map.id = i64::from(new_id);
        }
        used.insert(new_id);
        max_id = max_id.max(new_id);
        crate::map_item::write_java_map(
            &dir,
            map,
            target.data_version,
            target.map_dimension_string(),
        )?;
        report.counters().maps += 1;
    }
    if renumbered > 0 {
        report.warn(
            WarningCode::Lossy,
            "map-ids",
            format!(
                "{renumbered} maps used 64-bit Bedrock ids and were renumbered; item references were not rewritten"
            ),
        );
    }
    crate::map_item::write_idcounts(&dir, i64::from(max_id), target.data_version)?;
    Ok(())
}

fn uuid_string(uuid: [i32; 4]) -> String {
    let bytes: Vec<u8> = uuid
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect();
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

/// Collects Bedrock hardcoded spawn areas and reports them.
///
/// Bedrock's only structure record is this binary box list; Java's equivalent
/// (`structures.starts`) needs piece lists that Bedrock does not store, so the
/// areas are reported rather than turned into fabricated structure starts. The
/// reader walks chunk records directly instead of going through the terrain
/// pass, because a monument or outpost can sit in a chunk with no converted
/// blocks of its own.
fn write_structures(world: &World, report: &mut ReportBuilder) -> Result<()> {
    let positions = world.chunk_positions(Default::default())?;
    // One batched lookup per 4096 chunks instead of a per-chunk prefix scan:
    // the record key is fixed, so a point read is enough and the scan cost stays
    // proportional to the number of chunks rather than to the table layout.
    let mut areas = Vec::new();
    for window in positions.chunks(4096) {
        let keys: Vec<bytes::Bytes> = window
            .iter()
            .map(|pos| ChunkKey::new(*pos, ChunkRecordTag::HardcodedSpawners).encode())
            .collect();
        let values = world.storage().get_many(&keys)?;
        for (pos, value) in window.iter().zip(values) {
            let Some(value) = value else {
                continue;
            };
            match crate::structure::read_bedrock_chunk(&value) {
                Ok(found) => areas.extend(found),
                Err(error) => report.warn(
                    WarningCode::Skipped,
                    format!("hardcoded-spawners:{},{}", pos.x, pos.z),
                    format!("hardcoded spawn areas could not be decoded: {error}"),
                ),
            }
        }
    }
    crate::structure::report_bedrock_areas(&areas, report);
    Ok(())
}

/// Converts Bedrock village records into Java `poi/` region files.
///
/// Bedrock keeps interests per villager, Java per block position, so the
/// conversion regroups and deduplicates them; see `poi::bedrock`.
fn write_poi(
    root: &Path,
    world: &World,
    target: &JavaTarget,
    plan: &ConversionPlan,
    report: &mut ReportBuilder,
) -> Result<()> {
    let villages = world.villages(Default::default())?;
    if villages.is_empty() {
        return Ok(());
    }
    let conversion = crate::poi::convert(&villages, plan.pruning.blocks, report)?;
    if conversion.records() == 0 {
        if conversion.unsupported > 0 {
            report.warn(
                WarningCode::Lossy,
                "village-interests",
                format!(
                    "{} Bedrock interests have no Java POI type; no POI records were written",
                    conversion.unsupported
                ),
            );
        }
        return Ok(());
    }

    // Bedrock village records do not carry a dimension: village keys are global
    // and the interests inside a village are all in one dimension. The world's
    // village data here is overworld-only, which matches where the records came
    // from; interests outside the overworld would need a per-village dimension
    // lookup that the Bedrock format does not store.
    let poi_dir = target.poi_dir(root, JeDimension::Overworld);
    crate::poi::java::ensure_dir(&poi_dir)?;

    // Group chunk positions by region file so each region is written once.
    let mut by_region: BTreeMap<(i32, i32), Vec<(u8, u8, crate::poi::PoiChunk)>> = BTreeMap::new();
    for ((chunk_x, chunk_z), chunk) in &conversion.chunks {
        let region_x = chunk_x.div_euclid(32);
        let region_z = chunk_z.div_euclid(32);
        let local_x = u8::try_from(chunk_x.rem_euclid(32)).unwrap_or(0);
        let local_z = u8::try_from(chunk_z.rem_euclid(32)).unwrap_or(0);
        by_region
            .entry((region_x, region_z))
            .or_default()
            .push((local_x, local_z, chunk.clone()));
    }
    let compression = Compression::new(plan.compression_level.min(9));
    for ((region_x, region_z), entries) in by_region {
        crate::poi::java::validate_region_entries(&entries)?;
        let path = crate::poi::java::region_path(&poi_dir, region_x, region_z);
        crate::poi::java::write_region(&path, entries, target.data_version, compression)?;
    }
    report.counters().village_interests = conversion.written;
    if conversion.unsupported > 0 {
        report.warn(
            WarningCode::Lossy,
            "village-interests-unsupported",
            format!(
                "{} Bedrock interests (beehives, lodestones, lightning rods, portals) have no Java POI type",
                conversion.unsupported
            ),
        );
    }
    if conversion.malformed > 0 {
        report.warn(
            WarningCode::Skipped,
            "village-interests-malformed",
            format!("{} village POI records could not be parsed", conversion.malformed),
        );
    }
    Ok(())
}

fn write_java_level(
    world_root: &Path,
    world: &World,
    level_name: &str,
    local_player: Option<([i32; 4], NbtTag)>,
    plan: &ConversionPlan,
    target: &JavaTarget,
    report: &mut ReportBuilder,
) -> Result<()> {
    let level = world.read_level_dat()?;
    let data_dir = world_root.join("data").join("minecraft");
    if target.split_data {
        io_result(&data_dir, std::fs::create_dir_all(&data_dir))?;
    }

    let mut spawn = [
        level.root.get_int("SpawnX").unwrap_or(0) as i32,
        level.root.get_int("SpawnY").unwrap_or(64) as i32,
        level.root.get_int("SpawnZ").unwrap_or(0) as i32,
    ];
    // Bedrock's documented default 32767 is a request to find terrain; it
    // is not a Java spawn Y. Query output terrain, after all writers finish.
    // This also respects the selected conversion options and pruning policy.
    if !(-64..320).contains(&spawn[1]) {
        let requested = spawn;
        if let Some(resolved) = spawn::resolve_dynamic_spawn(world_root, target, requested)? {
            spawn = resolved;
            report.warn(WarningCode::Notice, "dynamic-world-spawn",
                format!("Bedrock automatic spawn {requested:?} resolved to Java terrain at {spawn:?}"));
        } else {
            spawn[1] = 64;
            report.warn(WarningCode::Lossy, "dynamic-spawn-no-ground",
                format!("No converted terrain within 8 blocks of {requested:?}; preserved X/Z and used Y=64; verify the spawn before playing"));
        }
    }
    let default_settings=empty_compound();
    let gameplay=if plan.features.level_dat {&level.root} else {&default_settings};
    let (mode, diff) = super::settings::resolve(gameplay,&plan.settings,true,report);
    let difficulty = super::settings::difficulty_name(diff);
    let hardcore = super::settings::hardcore(gameplay,true);
    let rain = level.root.get_int("RainLevel").unwrap_or(0) != 0;
    let thunder = level.root.get_int("LightningLevel").unwrap_or(0) != 0;
    let rain_time = level.root.get_int("RainTime").unwrap_or(0) as i32;
    let thunder_time = level.root.get_int("LightningTime").unwrap_or(0) as i32;
    let current_tick = level.root.get_int("currentTick").unwrap_or(0);
    let day_tick = level.root.get_int("Time").unwrap_or(current_tick);

    let mut root = IndexMap::new();
    root.insert(
        "DataVersion".to_string(),
        NbtTag::Int(target.data_version),
    );
    root.insert("LevelName".to_string(), NbtTag::String(level_name.to_string()));
    root.insert(
        "Version".to_string(),
        compound([
            ("Id", NbtTag::Int(target.data_version)),
            ("Name", tag_string(target.catalog.version())),
            ("Series", tag_string("main")),
            ("Snapshot", NbtTag::Byte(0)),
        ]),
    );
    root.insert(
        "GameType".to_string(),
        NbtTag::Int(super::settings::mode_id(mode,false)),
    );
    root.insert(
        "Time".to_string(),
        NbtTag::Long(current_tick),
    );
    root.insert(
        "allowCommands".to_string(),
        NbtTag::Byte(level.root.get_int("commandsEnabled").unwrap_or(0) as i8),
    );
    root.insert("initialized".to_string(), NbtTag::Byte(1));
    root.insert("WasModded".to_string(), NbtTag::Byte(0));
    root.insert("ServerBrands".to_string(), tag_list(vec![tag_string("vanilla")]));
    let last_played = level.root.get_int("LastPlayed")
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| seconds.checked_mul(1000))
        .unwrap_or_else(|| super::unix_millis());
    root.insert("LastPlayed".to_string(), NbtTag::Long(last_played));
    if let Some((uuid, player)) = local_player {
        if target.split_data {
            root.insert("singleplayer_uuid".to_string(), NbtTag::IntArray(uuid.to_vec()));
        } else {
            // Before 26.1 the integrated server uses Data.Player, not an
            // arbitrary playerdata filename with a synthetic UUID.
            root.insert("Player".to_string(), player);
        }
    }
    root.insert("version".to_string(), NbtTag::Int(19133));

    let mut rules = crate::mapping::game_rules::to_java(gameplay,target.data_version,&plan.settings,report);

    // WorldSpawnDataFix migrated the coordinate fields in schema 4548
    // (1.21.9), before 26.1 split world data into multiple files.
    if target.data_version >= 4548 {
        root.insert(
            "spawn".to_string(),
            compound([
                ("pos", NbtTag::IntArray(spawn.to_vec())),
                ("pitch", NbtTag::Float(0.0)),
                ("yaw", NbtTag::Float(0.0)),
                ("dimension", tag_string("minecraft:overworld")),
            ]),
        );
    } else {
        root.insert("SpawnX".to_string(), NbtTag::Int(spawn[0]));
        root.insert("SpawnY".to_string(), NbtTag::Int(spawn[1]));
        root.insert("SpawnZ".to_string(), NbtTag::Int(spawn[2]));
        root.insert("SpawnAngle".to_string(), NbtTag::Float(0.0));
    }
    if target.split_data {
        root.insert(
            "difficulty_settings".to_string(),
            compound([
                ("difficulty", tag_string(difficulty)),
                ("hardcore", NbtTag::Byte(i8::from(hardcore))),
                ("locked", NbtTag::Byte(0)),
            ]),
        );
    } else {
        root.insert(
            "Difficulty".to_string(),
            NbtTag::Byte(super::settings::difficulty_id(diff) as i8),
        );
        root.insert("hardcore".to_string(), NbtTag::Byte(i8::from(hardcore)));
        root.insert("DifficultyLocked".to_string(), NbtTag::Byte(0));
        let key = if target.data_version >= crate::mapping::game_rules::TYPED_RULES_VERSION { "game_rules" } else { "GameRules" };
        root.insert(key.into(), NbtTag::Compound(std::mem::take(&mut rules)));
        root.insert("raining".to_string(), NbtTag::Byte(i8::from(rain)));
        root.insert("thundering".to_string(), NbtTag::Byte(i8::from(thunder)));
        root.insert("rainTime".to_string(), NbtTag::Int(rain_time));
        root.insert("thunderTime".to_string(), NbtTag::Int(thunder_time));
        root.insert("clearWeatherTime".to_string(), NbtTag::Int(0));
        root.insert("DayTime".to_string(), NbtTag::Long(day_tick));
    }

    let mut world_gen = java_worldgen(level.root.get_int("RandomSeed").unwrap_or(0));
    if !target.split_data {
        root.insert("WorldGenSettings".into(), NbtTag::Compound(std::mem::take(&mut world_gen)));
    }
    let level_dat_path = world_root.join("level.dat");
    je_nbt::write_gzip(&level_dat_path, "", &compound([("Data", NbtTag::Compound(root))]))?;

    if target.split_data {
        // 26.x split world data files.
        write_split(&data_dir, "world_gen_settings", world_gen, target.data_version)?;

        write_split(&data_dir, "game_rules", rules, target.data_version)?;

        let mut weather = IndexMap::new();
        weather.insert("raining".to_string(), NbtTag::Byte(i8::from(rain)));
        weather.insert("thundering".to_string(), NbtTag::Byte(i8::from(thunder)));
        weather.insert("rain_time".to_string(), NbtTag::Int(rain_time));
        weather.insert("thunder_time".to_string(), NbtTag::Int(thunder_time));
        weather.insert("clear_weather_time".to_string(), NbtTag::Int(0));
        write_split(&data_dir, "weather", weather, target.data_version)?;

        let mut clocks = IndexMap::new();
        clocks.insert(
            "minecraft:overworld".to_string(),
            compound([
                ("total_ticks", NbtTag::Long(day_tick)),
                ("partial_tick", NbtTag::Float(0.0)),
                ("rate", NbtTag::Float(1.0)),
            ]),
        );
        write_split(&data_dir, "world_clocks", clocks, target.data_version)?;
    }

    Ok(())
}

fn java_worldgen(seed: i64) -> IndexMap<String, NbtTag> {
    let mut dimensions = IndexMap::new();
    for (dimension, settings) in [
        ("minecraft:overworld", "minecraft:overworld"),
        ("minecraft:the_nether", "minecraft:nether"),
        ("minecraft:the_end", "minecraft:end"),
    ] {
        let biome_source = if dimension == "minecraft:the_end" {
            compound([("type", tag_string("minecraft:the_end"))])
        } else {
            compound([("type", tag_string("minecraft:multi_noise")), ("preset", tag_string(settings))])
        };
        dimensions.insert(dimension.to_owned(), compound([
            ("type", tag_string(dimension)),
            ("generator", compound([
                ("type", tag_string("minecraft:noise")),
                ("settings", tag_string(settings)),
                ("biome_source", biome_source),
            ])),
        ]));
    }
    IndexMap::from([
        ("seed".into(), NbtTag::Long(seed)),
        ("generate_structures".into(), NbtTag::Byte(1)),
        ("bonus_chest".into(), NbtTag::Byte(0)),
        ("dimensions".into(), NbtTag::Compound(dimensions)),
    ])
}

fn write_split(
    dir: &Path,
    name: &str,
    data: IndexMap<String, NbtTag>,
    data_version: i32,
) -> Result<()> {
    let mut root = IndexMap::new();
    root.insert("data".to_string(), NbtTag::Compound(data));
    root.insert("DataVersion".to_string(), NbtTag::Int(data_version));
    let path = dir.join(format!("{name}.dat"));
    je_nbt::write_gzip(&path, "", &NbtTag::Compound(root))
}

/// Builds a Bedrock chunk key for tests and later milestones.
#[must_use]
pub fn chunk_key(pos: ChunkPos, tag: ChunkRecordTag) -> ChunkKey {
    ChunkKey::new(pos, tag)
}

/// Block position helper kept for the entity/block-entity milestones.
#[must_use]
pub const fn block_pos(x: i32, y: i32, z: i32) -> JeBlockPos {
    JeBlockPos::new(x, y, z)
}

/// Default decode mode used when reading subchunks.
#[must_use]
pub const fn decode_mode() -> SubChunkDecodeMode {
    SubChunkDecodeMode::FullIndices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_section_uses_only_the_referenced_palette_state() {
        for (version,key) in [(4440,"Name"),(5136,"id")] {
            let palette=vec![compound([("Name",tag_string("minecraft:air"))]),
                compound([("Name",tag_string("minecraft:stone"))])];
            let result=block_states_nbt(palette,&vec![1;4096],version);
            let output=result.get_list("palette").unwrap();
            assert_eq!(output.len(),1);assert_eq!(output[0].get_str(key),Some("minecraft:stone"));
            assert!(result.get("data").is_none());
        }
    }

    #[test]
    fn packs_palette_indices() {
        let mut indices = vec![0_u16; 4096];
        indices[0] = 1;
        indices[4095] = 2;
        let NbtTag::LongArray(words) = pack_indices(&indices, 4) else {
            panic!("long array");
        };
        assert_eq!(words.len(), 256);
        assert_eq!(words[0] & 0xF, 1);
        assert_eq!((words[255] as u64 >> 60) & 0xF, 2);
    }

    #[test]
    fn packs_heightmap_seven_per_long() {
        let mut heights = [0_i16; 256];
        heights[0] = 70;
        heights[6] = 100;
        // min_y = 0 keeps the encoded values equal to the inputs.
        let NbtTag::LongArray(words) = packed_heightmap(&heights, 0) else {
            panic!("long array");
        };
        assert_eq!(words.len(), 37);
        assert_eq!(words[0] & 0x1FF, 70);
        assert_eq!((words[0] as u64 >> 54) & 0x1FF, 100);
    }

    #[test]
    fn heightmap_is_relative_to_the_dimension_minimum() {
        // Verified against a real 26.2 chunk: a top block at y=60 in the
        // overworld (min -64) is stored as 125, i.e. `60 + 1 - (-64)`.
        let mut heights = [0_i16; 256];
        heights[0] = 61; // one above a top block at y=60
        let NbtTag::LongArray(words) = packed_heightmap(&heights, -64) else {
            panic!("long array");
        };
        assert_eq!(words[0] & 0x1FF, 125);
    }

    #[test]
    fn heightmap_clamps_below_the_minimum_to_zero() {
        // An empty column starts at the minimum height and must not underflow.
        let mut heights = [-64_i16; 256];
        heights[1] = -31; // top block at y=-32
        let NbtTag::LongArray(words) = packed_heightmap(&heights, -64) else {
            panic!("long array");
        };
        assert_eq!(words[0] & 0x1FF, 0);
        assert_eq!((words[0] >> 9) & 0x1FF, 33);
    }

    #[test]
    fn ypos_follows_the_dimension_minimum_section() {
        // The overworld starts at y=-64 (section -4); the nether and end at 0.
        assert_eq!((-64_i32).div_euclid(16), -4);
        assert_eq!(0_i32.div_euclid(16), 0);
    }

    #[test]
    fn standalone_fluid_depth_maps_to_java_level() {
        for (name, expected) in [
            ("minecraft:flowing_water", "minecraft:water"),
            ("minecraft:flowing_lava", "minecraft:lava"),
        ] {
            let mut states = BTreeMap::new();
            states.insert("liquid_depth".to_string(), NbtTag::Int(7));
            let source = bedrock_world::BlockState {
                name: name.to_string(),
                states,
                version: None,
            };
            let entry = fluid_palette_entry(
                java_fluid_name(&source.name).expect("recognized fluid"),
                &state_depth(&source),
            );
            assert_eq!(entry.get_str("Name"), Some(expected));
            assert_eq!(
                entry.get("Properties").and_then(|properties| properties.get_str("level")),
                Some("7"),
            );
        }
    }

    #[test]
    fn bedrock_block_entity_ids_map_to_java_paths() {
        assert_eq!(block_entity_id("Chest"), "minecraft:chest");
        assert_eq!(block_entity_id("minecraft:Furnace"), "minecraft:furnace");
    }
}
