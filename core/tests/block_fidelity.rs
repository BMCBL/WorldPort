//! Bedrock-first block-state fixture, authored directly in v9 disk order.
//! Non-symmetric placements verify positions as well as the resulting palette.
use bedrock_nbt::NbtTag;
use bedrock_world::world::{CreateOptions, Spawn, World};
use bytes::Bytes;
use std::path::Path;
use worldport_core::convert::{self, ConversionOptions, ConversionPlan};
use worldport_core::je::{JavaWorld, JeChunkPos, JeDimension};
use worldport_core::nbt::{NbtExt, compound, empty_compound, tag_string};

const MARKERS: &[(i32, i32, usize)] = &[
    (-1, 2, 2),
    (0, 2, 3),
    (-1, 5, 4),
    (0, 5, 5),
    (-2, 7, 6),
    (1, 7, 7),
    (-3, 9, 8),
    (2, 9, 9),
    (-5, 12, 10),
    (3, 12, 11),
    (-8, 10, 12),
    (6, 10, 13),
    (8, 14, 14),
];

fn state(name: &str, properties: NbtTag) -> NbtTag {
    compound([
        ("name", tag_string(format!("minecraft:{name}"))),
        ("states", properties),
        ("version", NbtTag::Int(0x011a2800)),
    ])
}
fn bed(dir: i32, part: i8) -> NbtTag {
    state(
        "bed",
        compound([
            ("direction", NbtTag::Int(dir)),
            ("head_piece_bit", NbtTag::Byte(part)),
            ("occupied_bit", NbtTag::Byte(0)),
        ]),
    )
}
fn chest() -> NbtTag {
    state(
        "chest",
        compound([("minecraft:cardinal_direction", tag_string("north"))]),
    )
}

fn create(root: &Path) {
    let mut options = CreateOptions::new("WorldPort structural fixture", 311);
    options.spawn = Spawn { x: -1, y: 71, z: 1 };
    options.last_opened_with_version = Some([1, 26, 40, 5, 0]);
    let world = World::create(root, options).unwrap();
    let mut tx = world.import_transaction();
    let palette = [
        state("air", empty_compound()),
        state("stone", empty_compound()),
        bed(3, 0),
        bed(3, 1),
        chest(),
        chest(),
        state(
            "stone_block_slab2",
            compound([
                ("stone_slab_type_2", tag_string("prismarine_dark")),
                ("top_slot_bit", NbtTag::Byte(1)),
            ]),
        ),
        state(
            "double_stone_block_slab2",
            compound([
                ("stone_slab_type_2", tag_string("red_nether_brick")),
                ("top_slot_bit", NbtTag::Byte(0)),
            ]),
        ),
        state(
            "normal_stone_stairs",
            compound([
                ("weirdo_direction", NbtTag::Int(1)),
                ("upside_down_bit", NbtTag::Byte(1)),
            ]),
        ),
        state(
            "stone_stairs",
            compound([
                ("weirdo_direction", NbtTag::Int(0)),
                ("upside_down_bit", NbtTag::Byte(0)),
            ]),
        ),
        state("loom", compound([("direction", NbtTag::Int(0))])),
        state("carved_pumpkin", compound([("direction", NbtTag::Int(2))])),
        state("lit_pumpkin", compound([("direction", NbtTag::Int(1))])),
        state("anvil", compound([("direction", NbtTag::Int(3))])),
        state("lectern", compound([("direction", NbtTag::Int(2))])),
    ];
    for cx in [-1i32, 0] {
        let mut prefix = cx.to_le_bytes().to_vec();
        prefix.extend(0i32.to_le_bytes());
        let key = |tag| {
            let mut k = prefix.clone();
            k.push(tag);
            k
        };
        tx.put_raw_key(Bytes::from(key(0x2c)), Bytes::from(vec![42]));
        let mut k = key(0x2f);
        k.push(4);
        let mut bytes = vec![9, 1, 4, 8]; // 4-bit storage
        let mut words = [0u32; 512];
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..16 {
                    let wx = cx * 16 + x;
                    let wz = z;
                    let id = if y == 6 {
                        1
                    } else if y == 7 {
                        MARKERS
                            .iter()
                            .find(|&&(a, b, _)| a == wx && b == wz)
                            .map(|m| m.2)
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    let offset = (x * 256 + z * 16 + y) as usize;
                    words[offset / 8] |= (id as u32) << (4 * (offset % 8));
                }
            }
        }
        for word in words {
            bytes.extend(word.to_le_bytes())
        }
        bytes.extend((palette.len() as i32).to_le_bytes());
        for state in &palette {
            bytes.extend(bedrock_nbt::serialize_root(state).unwrap())
        }
        tx.put_raw_key(Bytes::from(k), Bytes::from(bytes));
        let x = if cx == -1 { -1 } else { 0 };
        let partner = if cx == -1 { 0 } else { -1 };
        let entities = [
            compound([
                ("id", tag_string("Bed")),
                ("x", NbtTag::Int(x)),
                ("y", NbtTag::Int(71)),
                ("z", NbtTag::Int(2)),
                ("color", NbtTag::Byte(11)),
            ]),
            compound([
                ("id", tag_string("Chest")),
                ("x", NbtTag::Int(x)),
                ("y", NbtTag::Int(71)),
                ("z", NbtTag::Int(5)),
                ("pairx", NbtTag::Int(partner)),
                ("pairz", NbtTag::Int(5)),
                ("pairlead", NbtTag::Byte(i8::from(cx == 0))),
            ]),
        ];
        tx.put_raw_key(
            Bytes::from(key(0x31)),
            Bytes::from(bedrock_nbt::serialize_consecutive_roots(&entities).unwrap()),
        );
    }
    tx.commit().unwrap();
    world.compact_storage().unwrap();
}

fn read_at(world: &JavaWorld, x: i32, z: i32) -> NbtTag {
    read_at_y(world, x, 71, z)
}
fn read_at_y(world: &JavaWorld, x: i32, y: i32, z: i32) -> NbtTag {
    let chunk = world
        .read_chunk(
            JeDimension::Overworld,
            JeChunkPos::new(x.div_euclid(16), z.div_euclid(16)),
        )
        .unwrap()
        .unwrap();
    let section = chunk
        .get_list("sections")
        .unwrap()
        .iter()
        .find(|s| s.get_int("Y") == Some(i64::from(y.div_euclid(16))))
        .unwrap();
    let storage = section.get("block_states").unwrap();
    let palette = storage.get_list("palette").unwrap();
    let bits = (usize::BITS - (palette.len() - 1).leading_zeros()).max(4);
    let lanes = 64 / bits as usize;
    let offset = ((y.rem_euclid(16) as usize) << 8)
        | ((z.rem_euclid(16) as usize) << 4)
        | x.rem_euclid(16) as usize;
    let data = storage.get_i64_array("data").unwrap();
    let index = ((data[offset / lanes] as u64) >> ((offset % lanes) * bits as usize))
        & ((1u64 << bits) - 1);
    palette[index as usize].clone()
}
fn expected(world: &JavaWorld) {
    for (x, z, id, props) in [
        (
            -1,
            2,
            "blue_bed",
            vec![("facing", "east"), ("part", "foot")],
        ),
        (0, 2, "blue_bed", vec![("facing", "east"), ("part", "head")]),
        (-1, 5, "chest", vec![("facing", "north"), ("type", "left")]),
        (0, 5, "chest", vec![("facing", "north"), ("type", "right")]),
        (-2, 7, "dark_prismarine_slab", vec![("type", "top")]),
        (1, 7, "red_nether_brick_slab", vec![("type", "double")]),
        (
            -3,
            9,
            "stone_stairs",
            vec![("facing", "west"), ("half", "top")],
        ),
        (
            2,
            9,
            "cobblestone_stairs",
            vec![("facing", "east"), ("half", "bottom")],
        ),
        (-5, 12, "loom", vec![("facing", "south")]),
        (3, 12, "carved_pumpkin", vec![("facing", "north")]),
        (-8, 10, "jack_o_lantern", vec![("facing", "west")]),
        (6, 10, "anvil", vec![("facing", "east")]),
        (8, 14, "lectern", vec![("facing", "north")]),
    ] {
        let entry = read_at(world, x, z);
        assert_eq!(
            worldport_core::je::chunk::palette_id(&entry),
            Some(format!("minecraft:{id}").as_str()),
            "{x},{z}: {entry:?}"
        );
        let actual = entry
            .get("properties")
            .or_else(|| entry.get("Properties"))
            .unwrap();
        for (key, value) in props {
            assert_eq!(actual.get_str(key), Some(value), "{x},{z} {key}: {entry:?}")
        }
    }
}

#[test]
fn legacy_and_modern_structural_states_survive_world_roundtrip() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let bedrock = root.join("bedrock");
    create(&bedrock);
    for version in ["1.21.8", "26.4"] {
        let java = root.join(format!("java-{version}"));
        let mut plan = ConversionPlan::new(&bedrock, &java);
        plan.target_version = Some(version.into());
        convert::run(&plan, &ConversionOptions::default()).unwrap();
        expected(&JavaWorld::open(&java).unwrap());
        let again = root.join(format!("bedrock-{version}"));
        convert::run(
            &ConversionPlan::new(&java, &again),
            &ConversionOptions::default(),
        )
        .unwrap();
        let back = root.join(format!("roundtrip-{version}"));
        let mut plan = ConversionPlan::new(&again, &back);
        plan.target_version = Some(version.into());
        convert::run(&plan, &ConversionOptions::default()).unwrap();
        expected(&JavaWorld::open(&back).unwrap());
    }
}

#[test]
#[ignore]
fn create_headless_structural_fixture() {
    let dir = std::env::var_os("WORLDPORT_HEADLESS_ROOT").unwrap();
    let output = Path::new(&dir).join("bedrock");
    assert!(!output.exists());
    create(&output);
}

const PISTONS: &[(i32, i32, i32, usize)] = &[
    (-10, 71, 2, 3),
    (-9, 71, 2, 4),
    (-11, 71, 2, 2),
    (-6, 71, 4, 5),
    (-7, 71, 4, 6),
    (-5, 71, 4, 2),
    (-12, 71, 7, 7),
    (-3, 71, 8, 8),
    (-3, 72, 8, 9),
    (-3, 70, 8, 2),
    (-11, 71, 11, 7),
    (-11, 71, 12, 10),
    (-8, 71, 13, 11),
];

fn create_piston_fixture(root: &Path) {
    let mut options = CreateOptions::new("WorldPort piston fixture", 148);
    options.spawn = Spawn { x: -1, y: 71, z: 1 };
    options.last_opened_with_version = Some([1, 26, 40, 5, 0]);
    let world = World::create(root, options).unwrap();
    let mut tx = world.import_transaction();
    let directed = |name: &str, facing: i32| {
        state(name, compound([("facing_direction", NbtTag::Int(facing))]))
    };
    let palette = [
        state("air", empty_compound()),
        state("stone", empty_compound()),
        state("redstone_block", empty_compound()),
        directed("piston", 4),
        directed("piston_arm_collision", 4),
        directed("sticky_piston", 5),
        directed("sticky_piston_arm_collision", 5),
        directed("piston", 2),
        directed("piston", 1),
        // Legacy resources differ on vertical head encoding; source base's
        // actual geometry resolves the ambiguity regardless.
        directed("piston_arm_collision", 1),
        directed("piston_arm_collision", 2),
        state("moving_block", empty_compound()),
    ];
    let mut prefix = (-1i32).to_le_bytes().to_vec();
    prefix.extend(0i32.to_le_bytes());
    let key = |tag| {
        let mut k = prefix.clone();
        k.push(tag);
        k
    };
    tx.put_raw_key(Bytes::from(key(0x2c)), Bytes::from(vec![42]));
    let mut k = key(0x2f);
    k.push(4);
    let mut bytes = vec![9, 1, 4, 8];
    let mut words = [0u32; 512];
    for x in 0..16 {
        for z in 0..16 {
            for y in 0..16 {
                let (wx, wy, wz) = (-16 + x, 64 + y, z);
                let id = PISTONS
                    .iter()
                    .find(|&&(a, b, c, _)| (a, b, c) == (wx, wy, wz))
                    .map(|marker| marker.3)
                    .unwrap_or(if y == 6 { 1 } else { 0 });
                let index = (x * 256 + z * 16 + y) as usize;
                words[index / 8] |= (id as u32) << (4 * (index % 8));
            }
        }
    }
    for word in words {
        bytes.extend(word.to_le_bytes())
    }
    bytes.extend((palette.len() as i32).to_le_bytes());
    for entry in &palette {
        bytes.extend(bedrock_nbt::serialize_root(entry).unwrap())
    }
    tx.put_raw_key(Bytes::from(k), Bytes::from(bytes));
    let piston = |x, y, z, s: i8, new: i8, sticky: i8| {
        compound([
            ("id", tag_string("PistonArm")),
            ("x", NbtTag::Int(x)),
            ("y", NbtTag::Int(y)),
            ("z", NbtTag::Int(z)),
            ("State", NbtTag::Byte(s)),
            ("NewState", NbtTag::Byte(new)),
            ("Sticky", NbtTag::Byte(sticky)),
            ("Progress", NbtTag::Float(if s == 2 { 1.0 } else { 0.0 })),
        ])
    };
    let moving = compound([
        ("id", tag_string("MovingBlock")),
        ("x", NbtTag::Int(-8)),
        ("y", NbtTag::Int(71)),
        ("z", NbtTag::Int(13)),
        ("movingBlock", state("gold_block", empty_compound())),
        ("movingBlockExtra", state("air", empty_compound())),
    ]);
    let entries = [
        piston(-10, 71, 2, 2, 2, 0),
        piston(-6, 71, 4, 2, 2, 1),
        piston(-12, 71, 7, 0, 0, 0),
        piston(-3, 71, 8, 2, 2, 0),
        piston(-11, 71, 11, 3, 0, 0),
        moving,
    ];
    tx.put_raw_key(
        Bytes::from(key(0x31)),
        Bytes::from(bedrock_nbt::serialize_consecutive_roots(&entries).unwrap()),
    );
    tx.commit().unwrap();
    world.compact_storage().unwrap();
}

fn expected_pistons(world: &JavaWorld) {
    for (x, y, z, id, props) in [
        (
            -10,
            71,
            2,
            "piston",
            vec![("facing", "east"), ("extended", "true")],
        ),
        (
            -9,
            71,
            2,
            "piston_head",
            vec![("facing", "east"), ("type", "normal"), ("short", "false")],
        ),
        (
            -6,
            71,
            4,
            "sticky_piston",
            vec![("facing", "west"), ("extended", "true")],
        ),
        (
            -7,
            71,
            4,
            "piston_head",
            vec![("facing", "west"), ("type", "sticky")],
        ),
        (
            -12,
            71,
            7,
            "piston",
            vec![("facing", "south"), ("extended", "false")],
        ),
        (
            -3,
            71,
            8,
            "piston",
            vec![("facing", "up"), ("extended", "true")],
        ),
        (
            -3,
            72,
            8,
            "piston_head",
            vec![("facing", "up"), ("type", "normal")],
        ),
        (
            -11,
            71,
            11,
            "piston",
            vec![("facing", "south"), ("extended", "false")],
        ),
        (-11, 71, 12, "air", vec![]),
        (-8, 71, 13, "gold_block", vec![]),
    ] {
        let entry = read_at_y(world, x, y, z);
        assert_eq!(
            worldport_core::je::chunk::palette_id(&entry),
            Some(format!("minecraft:{id}").as_str()),
            "{x},{y},{z}: {entry:?}"
        );
        for (key, value) in props {
            assert_eq!(
                entry
                    .get("Properties")
                    .or_else(|| entry.get("properties"))
                    .and_then(|p| p.get_str(key)),
                Some(value),
                "{x},{y},{z} {key}: {entry:?}"
            );
        }
    }
}
#[test]
fn static_and_moving_pistons_survive_bedrock_first_roundtrip() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let bedrock = root.join("bedrock");
    create_piston_fixture(&bedrock);
    for version in ["1.21.8", "26.4"] {
        let java = root.join(format!("java-{version}"));
        let mut plan = ConversionPlan::new(&bedrock, &java);
        plan.target_version = Some(version.into());
        let report = convert::run(&plan, &ConversionOptions::default()).unwrap();
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.key.starts_with("moving-block:"))
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.key.starts_with("piston-transition:"))
        );
        expected_pistons(&JavaWorld::open(&java).unwrap());
        let again = root.join(format!("bedrock-{version}"));
        convert::run(
            &ConversionPlan::new(&java, &again),
            &ConversionOptions::default(),
        )
        .unwrap();
        let back = root.join(format!("roundtrip-{version}"));
        let mut plan = ConversionPlan::new(&again, &back);
        plan.target_version = Some(version.into());
        convert::run(&plan, &ConversionOptions::default()).unwrap();
        expected_pistons(&JavaWorld::open(&back).unwrap());
    }
}
#[test]
#[ignore]
fn create_headless_piston_fixture() {
    let root = std::env::var_os("WORLDPORT_HEADLESS_ROOT").unwrap();
    let output = Path::new(&root).join("bedrock");
    assert!(!output.exists());
    create_piston_fixture(&output);
}
