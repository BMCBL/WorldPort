//! Bedrock-first regression. The bytes below are authored directly in Bedrock
//! v8/v9 wire order; no Java fixture or WorldPort palette encoder creates this world.
use bedrock_nbt::NbtTag;
use bedrock_world::world::{CreateOptions, Spawn, World};
use bytes::Bytes;
use std::path::Path;
use worldport_core::convert::{self, ConversionOptions, ConversionPlan};
use worldport_core::je::JavaWorld;
use worldport_core::nbt::{NbtExt, compound, empty_compound, tag_string};

const SPAWN: [i32; 3] = [-513, 71, 33];

fn create(root: &Path, spawn_y: i32, old: bool) {
    let mut options = CreateOptions::new("Bedrock terrain fixture", 5901);
    options.spawn = Spawn {
        x: SPAWN[0],
        y: spawn_y,
        z: SPAWN[2],
    };
    options.last_opened_with_version = Some(if old {
        [1, 16, 220, 2, 0]
    } else {
        [1, 26, 70, 3, 0]
    });
    let world = World::create(root, options).unwrap();
    let mut tx = world.import_transaction();
    // This platform crosses x=-512 (both a chunk and a region boundary).
    for cx in -33i32..=-32 {
        for cz in 1i32..=2 {
            let mut prefix = cx.to_le_bytes().to_vec();
            prefix.extend(cz.to_le_bytes());
            let mut version_key = prefix.clone();
            version_key.push(0x2c);
            tx.put_raw_key(
                Bytes::from(version_key),
                Bytes::from(vec![if old { 22 } else { 42 }]),
            );
            for sy in [if old { 1i8 } else { -2i8 }, 4, 7] {
                let mut key = prefix.clone();
                key.extend([0x2f, sy as u8]);
                let mut bytes = if old {
                    vec![8, 1, 4]
                } else {
                    vec![9, 1, sy as u8, 4]
                }; // one 2-bit LE palette
                let mut words = [0u32; 256];
                for x in 0..16 {
                    for z in 0..16 {
                        for y in 0..16 {
                            let (wx, wy, wz) = (cx * 16 + x, i32::from(sy) * 16 + y, cz * 16 + z);
                            let id = match (wx, wy, wz) {
                                (-513, 70, 33) => 2,
                                (-512, y, 32) if y == if old { 22 } else { -22 } => 3,
                                (-514, 119, 34) => 3,
                                (_, 70, _) => 1,
                                _ => 0,
                            };
                            let index = (x * 256 + z * 16 + y) as usize;
                            words[index / 16] |= id << (2 * (index % 16));
                        }
                    }
                }
                for word in words {
                    bytes.extend(word.to_le_bytes());
                }
                bytes.extend(4i32.to_le_bytes());
                for name in ["air", "stone", "emerald_block", "gold_block"] {
                    let entry = compound([
                        ("name", tag_string(format!("minecraft:{name}"))),
                        ("states", empty_compound()),
                        (
                            "version",
                            NbtTag::Int(if old { 0x0110dc00 } else { 0x011a4600 }),
                        ),
                    ]);
                    bytes.extend(bedrock_nbt::serialize_root(&entry).unwrap());
                }
                tx.put_raw_key(Bytes::from(key), Bytes::from(bytes));
            }
        }
    }
    tx.commit().unwrap();
    world.compact_storage().unwrap();
    assert_eq!(
        world.read_level_dat().unwrap().root.get_int("SpawnY"),
        Some(i64::from(spawn_y))
    );
}

#[test]
fn dynamic_and_explicit_bedrock_spawns_survive_conversion() {
    for old in [true, false] {
        for (version, input_y, expected_y, new_format) in [
            ("26.4", 32767, 71, true),
            ("26.3", 32767, 71, true),
            ("26.3", 94, 94, true),
            ("1.21.9", 32767, 71, true),
            ("1.21.8", 32767, 71, false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let bedrock = dir.path().join("bedrock");
            create(&bedrock, input_y, old);
            let java = dir.path().join("java");
            let mut plan = ConversionPlan::new(&bedrock, &java);
            plan.target_version = Some(version.into());
            let report = convert::run(&plan, &ConversionOptions::default()).unwrap();
            assert_eq!(report.counters.chunks, 4);
            let world = JavaWorld::open(&java).unwrap();
            if new_format {
                let spawn = world.data().get("spawn").unwrap();
                assert_eq!(
                    spawn.get("pos"),
                    Some(&NbtTag::IntArray(vec![-513, expected_y, 33]))
                );
                assert_eq!(spawn.get_str("dimension"), Some("minecraft:overworld"));
                assert!(world.data().get("SpawnY").is_none());
            } else {
                assert_eq!(world.data().get_int("SpawnX"), Some(-513));
                assert_eq!(world.data().get_int("SpawnY"), Some(expected_y.into()));
                assert_eq!(world.data().get_int("SpawnZ"), Some(33));
                assert!(world.data().get("spawn").is_none());
            }
        }
    }
}

#[test]
#[ignore = "called by scripts/headless_roundtrip.py --bedrock-fixture"]
fn create_headless_bedrock_fixture() {
    let dir = std::env::var_os("WORLDPORT_HEADLESS_ROOT").unwrap();
    let output = Path::new(&dir).join("bedrock");
    assert!(!output.exists());
    create(
        &output,
        32767,
        std::env::var("WORLDPORT_BEDROCK_SUBCHUNK").as_deref() == Ok("8"),
    );
}
