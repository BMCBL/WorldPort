//! Opt-in, read-only world repro: extract ONLY biome/terrain records from
//! specified chunks into a fresh synthetic Bedrock save. No block entities,
//! player records, entities, inventories, resource packs or real level.dat are copied.
use bedrock_world::world::{CreateOptions, OpenOptions, World};
use bedrock_world::{BlockPos, ChunkPos, Dimension};
use bytes::Bytes;
use std::path::PathBuf;

#[test]
#[ignore = "requires WORLDPORT_PROBE_SOURCE / WORLDPORT_PROBE_ROOT / WORLDPORT_PROBE_CHUNKS"]
fn export_terrain_probes() {
    let root = PathBuf::from(std::env::var_os("WORLDPORT_PROBE_ROOT").unwrap());
    let src = PathBuf::from(std::env::var_os("WORLDPORT_PROBE_SOURCE").unwrap());
    let cxz: Vec<(i32, i32)> = std::env::var("WORLDPORT_PROBE_CHUNKS")
        .unwrap()
        .split(';')
        .map(|pair| {
            let (x, z) = pair.split_once(',').unwrap();
            (x.parse().unwrap(), z.parse().unwrap())
        })
        .collect();
    assert!(!root.exists());
    let in_world = World::open(
        &src,
        OpenOptions {
            read_only: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut options = CreateOptions::new("Terrain-only probe", 982451653);
    options.spawn.x = cxz[0].0 * 16 + 4;
    options.spawn.z = cxz[0].1 * 16 + 4;
    options.spawn.y = 75;
    let out = World::create(&root, options).unwrap();
    let mut tx = out.import_transaction();
    for (cx, cz) in cxz {
        let mut prefix = cx.to_le_bytes().to_vec();
        prefix.extend(cz.to_le_bytes());
        let mut subchunks = 0;
        for suffix in [0x2bu8, 0x2c, 0x2d, 0x2e, 0x36]
            .into_iter()
            .map(|t| vec![t])
            .chain((-4i8..20).map(|sy| vec![0x2f, sy as u8]))
        {
            let mut key = prefix.clone();
            key.extend(&suffix);
            if let Some(value) = in_world.storage().get(&key).unwrap() {
                if suffix[0] == 0x2f {
                    subchunks += 1;
                }
                tx.put_raw_key(Bytes::from(key), value);
            }
        }
        assert!(subchunks > 0, "source missing {cx},{cz}");
        // An asymmetric known non-air at the exact source position. Never
        // infer success from a chunk merely loading, or from a generated void.
        let pos = ChunkPos {
            x: cx,
            z: cz,
            dimension: Dimension::Overworld,
        };
        let mut picked = 0;
        for sy in (-4i8..20).rev() {
            let Some(sub) = in_world
                .subchunk(pos, sy, bedrock_world::SubChunkDecodeMode::FullIndices)
                .unwrap()
            else {
                continue;
            };
            'scan: for y in (0..16).rev() {
                for x in [3, 7, 12] {
                    for z in [5, 10, 13] {
                        let Some(b) = sub.block_state_at(x, y, z) else {
                            continue;
                        };
                        if !matches!(
                            b.name.as_str(),
                            "minecraft:grass_block"
                                | "minecraft:sand"
                                | "minecraft:stone"
                                | "minecraft:gravel"
                                | "minecraft:grass"
                                | "minecraft:water"
                                | "minecraft:cobblestone"
                                | "minecraft:dirt"
                                | "minecraft:deepslate"
                                | "minecraft:glass"
                                | "minecraft:iron_block"
                        ) {
                            continue;
                        }
                        let mut name = b.name.trim_start_matches("minecraft:");
                        if name == "grass" {
                            name = "grass_block"
                        }
                        let block = BlockPos {
                            x: cx * 16 + i32::from(x),
                            y: i32::from(sy) * 16 + i32::from(y),
                            z: cz * 16 + i32::from(z),
                        };
                        println!(
                            "WP_SOURCE_PROBE {} {} {} {}",
                            block.x, block.y, block.z, name
                        );
                        picked += 1;
                        break 'scan;
                    }
                }
            }
            if picked == 3 {
                break;
            }
        }
        assert!(picked > 0, "no common probe block in {cx},{cz}");
    }
    tx.commit().unwrap();
    out.compact_storage().unwrap();
}

// Bedrock-only fixture independent of the converter: Data3D constant
// biome layers and v9 zero-bit palettes are written directly in LE wire order.
#[test]
#[ignore = "called by scripts/headless_biome_registry.py in an empty test directory"]
fn make_versioned_biome_probe() {
    use bedrock_nbt::NbtTag;
    use worldport_core::nbt::{compound, empty_compound, tag_string};
    let out = PathBuf::from(std::env::var_os("WORLDPORT_BIOME_FIXTURE").unwrap());
    assert!(!out.exists());
    let mut options = CreateOptions::new("Versioned biome samples", 811);
    options.spawn.x = 8;
    options.spawn.y = 76;
    options.spawn.z = 8;
    options.last_opened_with_version = Some([1, 26, 70, 3, 0]);
    let world = World::create(out, options).unwrap();
    let mut tx = world.import_transaction();
    for (cx, cz, biome) in [(0i32, 0i32, 196i32), (4, 0, 195), (-4, 0, 2)] {
        for dx in -1..=1 {
            for dz in -1..=1 {
                let mut prefix = (cx + dx).to_le_bytes().to_vec();
                prefix.extend((cz + dz).to_le_bytes());
                let mut put = |tag: &[u8], value: Vec<u8>| {
                    let mut key = prefix.clone();
                    key.extend(tag);
                    tx.put_raw_key(Bytes::from(key), Bytes::from(value));
                };
                put(&[0x2c], vec![42]);
                let mut sub = vec![9, 1, 4, 0]; // v9, one storage at section 4, zero bits (one state)
                let state = compound([
                    ("name", tag_string("minecraft:emerald_block")),
                    ("states", empty_compound()),
                    ("version", NbtTag::Int(0x011a4600)),
                ]);
                sub.extend(bedrock_nbt::serialize_root(&state).unwrap());
                put(&[0x2f, 4], sub);
                let mut data = vec![0; 512];
                for _ in 0..24 {
                    data.push(0);
                    data.extend(biome.to_le_bytes());
                }
                put(&[0x2b], data);
            }
        }
    }
    tx.commit().unwrap();
}

/// An entirely synthetic, compressible world for exercising native cancellation.
/// No source map or player records; choose a new target. The 129x129 area is
/// deliberately large enough to interrupt with one conversion worker.
#[test]
#[ignore = "manual desktop cancellation and progress fixture"]
fn make_cancel_probe() {
    use bedrock_nbt::NbtTag;
    use worldport_core::nbt::{compound, empty_compound, tag_string};
    let out = PathBuf::from(std::env::var_os("WORLDPORT_CANCEL_FIXTURE").unwrap());
    assert!(!out.exists());
    let mut opts = CreateOptions::new("Synthetic cancellation workload", 2026);
    opts.last_opened_with_version = Some([1, 26, 60, 5, 0]);
    let world = World::create(out, opts).unwrap();
    let base = bedrock_nbt::serialize_root(&compound([
        ("name", tag_string("minecraft:stone")),
        ("states", empty_compound()),
        ("version", NbtTag::Int(0x011a3c00)),
    ]))
    .unwrap();
    for x in -64i32..=64 {
        let mut tx = world.import_transaction();
        for z in -64i32..=64 {
            let prefix = [x.to_le_bytes(), z.to_le_bytes()].concat();
            tx.put_raw_key(
                Bytes::from([prefix.as_slice(), &[0x2c]].concat()),
                Bytes::from_static(&[42]),
            );
            for y in -4i8..=4 {
                let mut value = vec![9, 1, y as u8, 0];
                value.extend(&base);
                let key = [prefix.as_slice(), &[0x2f, y as u8]].concat();
                tx.put_raw_key(Bytes::from(key), Bytes::from(value));
            }
        }
        tx.commit().unwrap();
    }
}
