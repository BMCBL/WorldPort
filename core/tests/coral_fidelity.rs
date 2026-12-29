//! Raw Bedrock v9 palette fixture for legacy and modern coral families.
//! Creates a standalone synthetic save; no real maps or game installs touched.
use bedrock_nbt::NbtTag;
use bedrock_world::world::{CreateOptions, Spawn, World};
use bytes::Bytes;
use std::path::Path;
use worldport_core::{
    convert::{ConversionOptions, ConversionPlan, run},
    nbt::{compound, empty_compound, tag_string},
};

fn state(name: &str, p: NbtTag) -> NbtTag {
    compound([
        ("name", tag_string(format!("minecraft:{name}"))),
        ("states", p),
        ("version", NbtTag::Int(0x011a2800)),
    ])
}
fn colored(name: &str, color: &str, dead: i8) -> NbtTag {
    state(
        name,
        compound([
            ("coral_color", tag_string(color)),
            ("dead_bit", NbtTag::Byte(dead)),
        ]),
    )
}
fn wall(name: &str, direction: i32, hang: i8, dead: i8) -> NbtTag {
    state(
        name,
        compound([
            ("coral_direction", NbtTag::Int(direction)),
            ("coral_hang_type_bit", NbtTag::Byte(hang)),
            ("dead_bit", NbtTag::Byte(dead)),
        ]),
    )
}
fn create(path: &Path) {
    let mut opts = CreateOptions::new("Synthetic coral fixture", 218);
    opts.spawn = Spawn { x: 2, y: 71, z: 2 };
    opts.last_opened_with_version = Some([1, 26, 40, 5, 0]);
    let world = World::create(path, opts).unwrap();
    let mut tx = world.import_transaction();
    let palette = [
        state("air", empty_compound()),
        state("stone", empty_compound()),
        colored("coral_block", "pink", 1),
        colored("coral", "blue", 1),
        state(
            "coral_fan_dead",
            compound([
                ("coral_color", tag_string("purple")),
                ("coral_fan_direction", NbtTag::Int(1)),
            ]),
        ),
        wall("coral_fan_hang", 0, 1, 1),  // west brain
        wall("coral_fan_hang2", 1, 0, 1), // east bubble
        wall("coral_fan_hang3", 2, 1, 1), // north horn, unused legacy bit
        wall("coral_fan_hang2", 3, 1, 1), // south fire
        state(
            "tube_coral_wall_fan",
            compound([("coral_direction", NbtTag::Int(0))]),
        ),
        state(
            "concrete_powder",
            compound([("color", tag_string("silver"))]),
        ),
        state("sand", compound([("sand_type", tag_string("red"))])),
    ];
    let primary = |x: usize, y: usize, z: usize| -> u32 {
        if y == 6 {
            return 1;
        }
        if y != 7 {
            return 0;
        }
        match (x, z) {
            (2, 2) => 2,
            (4, 2) => 3,
            (6, 2) => 4,
            (2, 5) => 5,
            (8, 5) => 6,
            (5, 8) => 7,
            (5, 12) => 8,
            (12, 5) => 9,
            (10, 12) => 10,
            (12, 12) => 11,
            (3, 5) | (7, 5) | (5, 9) | (5, 11) | (13, 5) => 1,
            _ => 0,
        }
    };
    let mut raw = vec![9, 2, 4, 8]; // first layer uses 4-bit packed storage
    let mut words = [0u32; 512];
    for x in 0..16 {
        for z in 0..16 {
            for y in 0..16 {
                let i = x * 256 + z * 16 + y;
                words[i / 8] |= primary(x, y, z) << (4 * (i % 8));
            }
        }
    }
    for word in words {
        raw.extend(word.to_le_bytes());
    }
    raw.extend((palette.len() as i32).to_le_bytes());
    for n in palette {
        raw.extend(bedrock_nbt::serialize_root(&n).unwrap());
    }
    raw.push(2); // second layer is 1-bit air/water storage
    let mut words = [0u32; 128];
    for x in 0..16 {
        for z in 0..16 {
            for y in 0..16 {
                let i = x * 256 + z * 16 + y;
                let watered = y == 7 && matches!(primary(x, y, z), 3..=9);
                if watered {
                    words[i / 32] |= 1 << (i % 32);
                }
            }
        }
    }
    for word in words {
        raw.extend(word.to_le_bytes());
    }
    raw.extend(2i32.to_le_bytes());
    for n in [
        state("air", empty_compound()),
        state("water", compound([("liquid_depth", NbtTag::Int(0))])),
    ] {
        raw.extend(bedrock_nbt::serialize_root(&n).unwrap());
    }
    let mut prefix = vec![0; 8];
    prefix.push(0x2c);
    tx.put_raw_key(Bytes::from(prefix), Bytes::from_static(&[42]));
    let mut key = vec![0; 8];
    key.extend([0x2f, 4]);
    tx.put_raw_key(Bytes::from(key), Bytes::from(raw));
    tx.commit().unwrap();
    world.storage().flush().unwrap();
}
#[test]
#[ignore = "synthetic save fixture for scripts/headless_coral_probe.py"]
fn export_java_coral_fixture() {
    let root = std::path::PathBuf::from(std::env::var_os("WORLDPORT_CORAL_ROOT").unwrap());
    let bedrock = root.join("bedrock");
    create(&bedrock);
    for version in ["1.21.8", "26.4"] {
        let mut plan = ConversionPlan::new(&bedrock, root.join(format!("java-{version}")));
        plan.target_version = Some(version.into());
        plan.jobs = 2;
        let report = run(&plan, &ConversionOptions::default()).unwrap();
        assert_eq!(report.counters.chunks, 1);
        assert!(
            report
                .warnings
                .iter()
                .all(|w| !matches!(w.code.as_str(), "unmapped-block"))
        );
        println!("{version}: fixture converted");
    }
}

#[test]
fn audit_old_corals_and_sand_powder_reverse_availability() {
    use std::collections::BTreeMap;
    use worldport_core::mapping::{
        BlockMapper, JavaCatalog,
        schema::{bedrock_catalog_for, bedrock_catalog_versions},
    };
    for version in bedrock_catalog_versions() {
        let Some(be) = bedrock_catalog_for(version) else {
            continue;
        };
        let mapper = BlockMapper::new(
            JavaCatalog::bundled("26.4").unwrap().to_catalog(),
            be.clone(),
        );
        let mut unavailable = 0u32;
        for (name, schema) in be.blocks() {
            if !(name.contains("coral")
                || name.contains("concrete_powder")
                || name.ends_with(":sand"))
            {
                continue;
            }
            let mut all = vec![BTreeMap::new()];
            for (key, value) in schema.properties() {
                all = all
                    .iter()
                    .flat_map(|prior| {
                        value.values().iter().map(move |v| {
                            let mut a = prior.clone();
                            a.insert(key.clone(), v.to_string());
                            a
                        })
                    })
                    .collect();
            }
            for props in all {
                if let Some(je) = mapper.be_to_je(name, &props)
                    && mapper.je_to_be(&je.name, &je.properties).is_none()
                {
                    unavailable += 1;
                    println!("{version}: {name} {props:?} -> {je:?} unavailable");
                }
            }
        }
        println!("{version}: {unavailable} unavailable target reverse states");
        assert_eq!(unavailable, 0, "{version}");
    }
}
