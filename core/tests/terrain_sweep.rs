use bedrock_nbt::NbtTag;
use bedrock_world::world::{CreateOptions, World};
use bedrock_world::{
    BedrockLevelDbStorage, ChunkKey, ChunkRecordTag, Dimension, StorageReadOptions,
    StorageVisitorControl, WorldStorage,
};
use bytes::Bytes;
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use worldport_core::{
    convert::{ConversionOptions, ConversionPlan, Features, run},
    je::{
        anvil::{RegionFile, region_coordinates},
        nbt,
    },
    nbt::NbtExt,
};

#[test]
#[ignore = "requires WORLDPORT_SWEEP_SOURCE and WORLDPORT_SWEEP_ROOT; extracts only terrain records"]
fn full_terrain_sweep() {
    // Reuse only a previously created synthetic QA snapshot. Require the
    // caller to explicitly select it rather than silently reusing live saves.
    let snapshot = std::env::var_os("WORLDPORT_SWEEP_SNAPSHOT").map(PathBuf::from);
    let source = snapshot
        .clone()
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("WORLDPORT_SWEEP_SOURCE").unwrap()))
        .join("db");
    let root = PathBuf::from(std::env::var_os("WORLDPORT_SWEEP_ROOT").unwrap());
    assert!(!root.exists());
    std::fs::create_dir(&root).unwrap();
    let bedrock = snapshot.clone().unwrap_or_else(|| root.join("bedrock"));
    let java = root.join("java");
    let reader = BedrockLevelDbStorage::open_read_only(&source).unwrap();
    let mut keys = Vec::new();
    let mut expected = BTreeSet::new();
    let mut records = BTreeMap::new();
    reader
        .for_each_key(StorageReadOptions::default(), &mut |raw| {
            if let Ok(k) = ChunkKey::decode(raw)
                && matches!(
                    k.pos.dimension,
                    Dimension::Overworld | Dimension::Nether | Dimension::End
                )
                && matches!(
                    k.tag,
                    ChunkRecordTag::SubChunkPrefix
                        | ChunkRecordTag::Data3D
                        | ChunkRecordTag::Data2D
                        | ChunkRecordTag::Data2DLegacy
                        | ChunkRecordTag::LegacyTerrain
                        | ChunkRecordTag::Version
                        | ChunkRecordTag::VersionOld
                        | ChunkRecordTag::FinalizedState
                )
            {
                keys.push(Bytes::copy_from_slice(raw));
                *records.entry(format!("{:?}", k.tag)).or_insert(0u64) += 1;
                if matches!(
                    k.tag,
                    ChunkRecordTag::SubChunkPrefix
                        | ChunkRecordTag::Data3D
                        | ChunkRecordTag::Data2D
                        | ChunkRecordTag::Data2DLegacy
                        | ChunkRecordTag::LegacyTerrain
                ) {
                    expected.insert((k.pos.dimension, k.pos.x, k.pos.z));
                }
            }
            Ok(StorageVisitorControl::Continue)
        })
        .unwrap();
    println!(
        "terrain candidate chunks={} whitelist records={:?}",
        expected.len(),
        records
    );
    if snapshot.is_none() {
        let mut options = CreateOptions::new("Terrain-only QA", 982451653);
        options.last_opened_with_version = Some([1, 26, 40, 5, 0]);
        let target = World::create(&bedrock, options).unwrap();
        for (i, batch) in keys.chunks(4096).enumerate() {
            let values = reader.get_many(batch).unwrap();
            let mut tx = target.import_transaction();
            for (k, v) in batch.iter().zip(values) {
                tx.put_raw_key(k.clone(), v.expect("read-only snapshot missing key"));
            }
            tx.commit().unwrap();
            if i % 50 == 0 {
                println!("terrain copy batch {i}");
            }
        }
        drop(reader);
        // Durable QA snapshot; full forced compaction wastes several minutes moving SSTs across all levels.
        target.storage().flush().unwrap();
        drop(target);
        println!("terrain copy complete");
    } else {
        drop(reader);
        println!("reused independent terrain-only snapshot without copying");
    }
    let mut plan = ConversionPlan::new(&bedrock, &java);
    plan.jobs = 4;
    plan.target_version = Some("26.4".into());
    plan.features = Features {
        blocks: true,
        biomes: true,
        level_dat: true,
        ..Features::none()
    };
    let report = if let Some(cli)=std::env::var_os("WORLDPORT_SWEEP_CLI") {
        // Audit the actual optimized artifact without needing another map
        // copy for a separate test build. CLI output is JSON.
        let result=std::process::Command::new(cli)
            .args(["convert"]).arg(&bedrock).arg(&java)
            .args(["--to","java","--target-version","26.4","--jobs","4","--compression","6",
                "--no-block-entities","--no-entities","--no-players","--no-maps","--no-ticks",
                "--no-village-interests","--no-chunk-metadata"])
            .output().unwrap();
        assert!(result.status.success(),"{}",String::from_utf8_lossy(&result.stderr));
        serde_json::from_slice::<worldport_core::report::ConversionReport>(&result.stdout).unwrap()
    }else{
        run(&plan, &ConversionOptions::default()).unwrap()
    };
    std::fs::write(
        root.join("report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!("conversion counters: {:?}", report.counters);
    let mut warning_counts: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut unresolved_ids: BTreeMap<String, u64> = BTreeMap::new();
    for w in &report.warnings {
        let count = warning_counts.entry(w.code.as_str().into()).or_default();
        count.0 += 1;
        count.1 += w.count;
        if matches!(w.code.as_str(), "unmapped-block" | "unmapped-biome") {
            let id = w.key.split('{').next().unwrap_or("unknown").to_owned();
            *unresolved_ids.entry(id).or_default() += w.count;
        }
    }
    let aggregates = serde_json::json!({
        "counts": report.counters,
        "warning_rows_and_occurrences": warning_counts,
        "unresolved_ids": unresolved_ids,
        "source_terrain_candidate_chunks": expected.len(),
        "whitelist_record_counts": records
    });
    std::fs::write(
        root.join("aggregated.json"),
        serde_json::to_vec_pretty(&aggregates).unwrap(),
    )
    .unwrap();

    let mut paths = Vec::new();
    for (name, d) in [
        ("overworld", Dimension::Overworld),
        ("the_nether", Dimension::Nether),
        ("the_end", Dimension::End),
    ] {
        let p = java
            .join("dimensions")
            .join("minecraft")
            .join(name)
            .join("region");
        if p.exists() {
            for entry in std::fs::read_dir(p).unwrap() {
                let p = entry.unwrap().path();
                if region_coordinates(&p).is_some() {
                    paths.push((p, d));
                }
            }
        }
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let results: Vec<_> =
        pool.install(|| paths.par_iter().map(|(p, d)| audit_region(p, *d)).collect());
    let mut actual = BTreeSet::new();
    let mut totals = BTreeMap::new();
    for (coords, counts) in results {
        actual.extend(coords);
        for (k, v) in counts {
            *totals.entry(k).or_insert(0u64) += v;
        }
    }
    println!(
        "audited {} regions, {} output chunks; {}; missing_candidate_chunks={}; unexpected_chunks={}",
        paths.len(),
        actual.len(),
        format!("{totals:?}"),
        expected.difference(&actual).count(),
        actual.difference(&expected).count()
    );
    assert_eq!(report.counters.sections, *totals.get("sections").unwrap_or(&0));
    assert_eq!(report.counters.biome_cells, 4096 * totals.get("biomes").copied().unwrap_or(0),
        "main per-block grid written, independent of auxiliary noise grid");
    let results = serde_json::json!({
        "regions": paths.len(), "chunks": actual.len(),
        "missing": expected.difference(&actual).count(),
        "unexpected": actual.difference(&expected).count(),
        "audit_counts": totals,
    });
    std::fs::write(
        root.join("audit.json"),
        serde_json::to_vec_pretty(&results).unwrap(),
    )
    .unwrap();
    assert_eq!(
        expected.difference(&actual).count(),
        0,
        "original terrain coordinate missing"
    );
    assert_eq!(actual.difference(&expected).count(), 0);
    assert!(
        totals
            .iter()
            .filter(|(k, _)| k.starts_with("bad_"))
            .all(|(_, v)| *v == 0),
        "malformed chunks"
    );
}

fn audit_region(p: &Path, d: Dimension) -> (Vec<(Dimension, i32, i32)>, BTreeMap<String, u64>) {
    let mut counts = BTreeMap::new();
    let mut coords = Vec::new();
    let (rx, rz) = region_coordinates(p).unwrap();
    // Independent header audit for zero-size, overlap and beyond-file sector ranges.
    use std::io::Read;
    let mut f = std::fs::File::open(p).unwrap();
    let file_len = f.metadata().unwrap().len();
    let mut hdr = vec![0u8; 8192];
    f.read_exact(&mut hdr).unwrap();
    let mut used = BTreeSet::new();
    for h in hdr[..4096].chunks_exact(4) {
        let n = h[3] as u32;
        let off = u32::from_be_bytes([0, h[0], h[1], h[2]]);
        if off == 0 && n == 0 {
            continue;
        }
        if n == 0 || off < 2 || (off + n) as u64 * 4096 > file_len {
            inc(&mut counts, "bad_header_bounds");
            continue;
        }
        for sector in off..off + n {
            if !used.insert(sector) {
                inc(&mut counts, "bad_header_overlap");
            }
        }
    }
    let mut r = RegionFile::open_read_only(p).unwrap();
    for (lx, lz) in r.occupied_slots() {
        let x = rx * 32 + lx as i32;
        let z = rz * 32 + lz as i32;
        coords.push((d, x, z));
        let data = match r.read_chunk(lx, lz) {
            Ok(Some(n)) => n,
            _ => {
                inc(&mut counts, "bad_chunk_read");
                continue;
            }
        };
        let t = match nbt::decode(&data) {
            Ok(n) => n.tag,
            _ => {
                inc(&mut counts, "bad_nbt");
                continue;
            }
        };
        if t.get_int("xPos") != Some(x as i64) || t.get_int("zPos") != Some(z as i64) {
            inc(&mut counts, "bad_coords");
        }
        if t.get_int("DataVersion") != Some(5136) {
            inc(&mut counts, "bad_version");
        }
        let Some(sections) = t.get_list("sections") else {
            inc(&mut counts, "bad_sections");
            continue;
        };
        let mut ys = BTreeSet::new();
        for s in sections {
            inc(&mut counts, "sections");
            if let Some(y) = s.get_int("Y") {
                if !ys.insert(y) {
                    inc(&mut counts, "bad_duplicate_y");
                }
            } else {
                inc(&mut counts, "bad_missing_y");
            }
            for (name, entries, min_bits) in [
                ("block_states", 4096usize, 4usize),
                ("biomes", 4096, 1),
                ("noise_biomes", 64, 1),
            ] {
                let Some(c) = s.get(name) else {
                    if name == "block_states" {
                        inc(&mut counts, "bad_no_block_states")
                    }
                    continue;
                };
                inc(&mut counts, name);
                let Some(palette) = c.get_list("palette") else {
                    inc(&mut counts, &format!("bad_{name}_palette"));
                    continue;
                };
                let n = palette.len();
                if n == 0 || n > entries {
                    inc(&mut counts, &format!("bad_{name}_palette_size"));
                    continue;
                }
                if n == 1 {
                    if c.get("data").is_some() {
                        inc(&mut counts, &format!("bad_{name}_singleton"));
                    }
                    continue;
                }
                let bits = ((usize::BITS - (n - 1).leading_zeros()) as usize).max(min_bits);
                let slots = 64 / bits;
                let Some(NbtTag::LongArray(values)) = c.get("data") else {
                    inc(&mut counts, &format!("bad_{name}_missing_data"));
                    continue;
                };
                if values.len() != entries.div_ceil(slots) {
                    inc(&mut counts, &format!("bad_{name}_length"));
                    continue;
                }
                // Exhaustive index-range check, including each last partial long.
                let mask = (1u64 << bits) - 1;
                if values.iter().enumerate().any(|(i, v)| {
                    let len = slots.min(entries - i * slots);
                    (0..len).any(|j| (((*v as u64) >> (j * bits)) & mask) as usize >= n)
                }) {
                    inc(&mut counts, &format!("bad_{name}_index"));
                }
            }
        }
    }
    (coords, counts)
}
fn inc(m: &mut BTreeMap<String, u64>, k: &str) {
    *m.entry(k.into()).or_insert(0) += 1;
}
