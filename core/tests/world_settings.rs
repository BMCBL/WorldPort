use bedrock_nbt::NbtTag;
use std::path::Path;
use worldport_core::convert::settings::{self, Difficulty, GameMode, WorldSettings};
use worldport_core::je::{nbt, world::JavaWorld};
use worldport_core::nbt::{NbtExt, compound, tag_string};
use worldport_core::{ConversionOptions, ConversionPlan, convert};

fn run(src: &Path, dst: &Path, version: Option<&str>, settings: WorldSettings) {
    let mut p = ConversionPlan::new(src, dst);
    p.target_version = version.map(str::to_owned);
    p.settings = settings;
    p.jobs = 2;
    p.features.players = false;
    p.features.maps = false;
    p.chunk_limit = Some(4);
    convert::run(&p, &ConversionOptions::default()).unwrap();
}

#[test]
fn three_layouts_and_explicit_false() {
    let tmp = tempfile::tempdir().unwrap();
    let classic = tmp.path().join("classic");
    std::fs::create_dir_all(classic.join("region")).unwrap();
    nbt::write_gzip(
        &classic.join("level.dat"),
        "",
        &compound([(
            "Data",
            compound([
                ("DataVersion", NbtTag::Int(4189)),
                ("LevelName", tag_string("fixture")),
                ("GameType", NbtTag::Int(3)),
                ("Difficulty", NbtTag::Byte(3)),
                (
                    "GameRules",
                    compound([
                        ("keepInventory", tag_string("true")),
                        ("spawnRadius", tag_string("11")),
                        ("pack:custom", tag_string("true")),
                    ]),
                ),
            ]),
        )]),
    )
    .unwrap();
    let bed = tmp.path().join("bed");
    run(&classic, &bed, None, Default::default());
    let b = bedrock_world::level::read(&bed.join("level.dat"))
        .unwrap()
        .root;
    assert_eq!(b.get_int("GameType"), Some(6));
    assert_eq!(b.get("keepinventory"), Some(&NbtTag::Byte(1)));
    assert!(b.get("pack:custom").is_none());
    for (v, key, typed) in [
        ("1.21.8", "GameRules", false),
        ("1.21.11", "game_rules", true),
        ("26.4", "", true),
    ] {
        let output = tmp.path().join(v);
        run(
            &bed,
            &output,
            Some(v),
            WorldSettings {
                keep_inventory: Some(false),
                difficulty: Some(Difficulty::Easy),
                ..Default::default()
            },
        );
        let w = JavaWorld::open(&output).unwrap();
        let data = w.data();
        assert_eq!(data.get_int("GameType"), Some(3));
        let values = if key.is_empty() {
            nbt::read_gzip(&output.join("data/minecraft/game_rules.dat"))
                .unwrap()
                .tag
                .get("data")
                .unwrap()
                .clone()
        } else {
            data.get(key).unwrap().clone()
        };
        assert_eq!(
            values.get(if typed {
                "minecraft:keep_inventory"
            } else {
                "keepInventory"
            }),
            Some(&if typed {
                NbtTag::Byte(0)
            } else {
                tag_string("false")
            })
        );
        assert_eq!(
            values.get(if typed {
                "minecraft:respawn_radius"
            } else {
                "spawnRadius"
            }),
            Some(&if typed {
                NbtTag::Int(11)
            } else {
                tag_string("11")
            })
        );
        let display = settings::from_java(&output, data).unwrap();
        assert_eq!(
            (
                display.game_mode,
                display.difficulty,
                display.keep_inventory,
                display.spawn_radius
            ),
            (
                Some(GameMode::Spectator),
                Some(Difficulty::Easy),
                Some(false),
                Some(11)
            )
        );
    }
}

#[test]
fn rejects_invalid_settings_before_creating_output() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("never_created");
    let mut p = ConversionPlan::new(tmp.path(), &out);
    p.settings.spawn_radius = Some(-1);
    assert!(
        convert::run(&p, &Default::default())
            .unwrap_err()
            .to_string()
            .contains("radius")
    );
    p.settings.spawn_radius = Some(2);
    p.features.level_dat = false;
    assert!(
        convert::run(&p, &Default::default())
            .unwrap_err()
            .to_string()
            .contains("level.dat")
    );
    assert!(!out.exists());
}

#[test]
fn missing_is_not_false_and_corrupt_sidecar_is_not_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let d = compound([("GameType", NbtTag::Int(5))]);
    assert_eq!(settings::from_bedrock(&d), Default::default());
    let f = tmp.path().join("data/minecraft");
    std::fs::create_dir_all(&f).unwrap();
    std::fs::write(f.join("game_rules.dat"), b"broken").unwrap();
    // An old save must ignore a stray sidecar rather than using it.
    assert!(settings::from_java(tmp.path(), &d).is_ok());
    let modern = compound([("DataVersion", NbtTag::Int(5136))]);
    assert!(settings::from_java(tmp.path(), &modern).is_err());
    let bad_inline = compound([("GameRules", NbtTag::Byte(1))]);
    assert!(settings::from_java(tmp.path(), &bad_inline).is_err());
}

#[test]
fn player_spectator_is_mapped_not_overridden() {
    let be = compound([("PlayerGameType", NbtTag::Int(6))]);
    let je = worldport_core::player::bedrock_to_java(&be, [0, 0, 0, 1], 5136);
    assert_eq!(je.get_int("playerGameType"), Some(3));
    assert_eq!(
        worldport_core::player::java_to_bedrock(&je).get_int("PlayerGameType"),
        Some(6)
    );
}

#[test]
fn clamps_unrepresentable_source_values_only_for_bedrock_and_warns() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("java");
    std::fs::create_dir_all(src.join("region")).unwrap();
    nbt::write_gzip(
        &src.join("level.dat"),
        "",
        &compound([(
            "Data",
            compound([
                ("DataVersion", NbtTag::Int(4189)),
                ("LevelName", tag_string("limits")),
                (
                    "GameRules",
                    compound([
                        ("spawnRadius", tag_string("500")),
                        ("randomTickSpeed", tag_string("5000")),
                        ("pack:levelname", tag_string("true")),
                    ]),
                ),
            ]),
        )]),
    )
    .unwrap();
    let tgt = tmp.path().join("bed");
    let mut plan = ConversionPlan::new(&src, &tgt);
    plan.settings.spawn_radius = Some(129);
    assert!(
        convert::run(&plan, &Default::default())
            .unwrap_err()
            .to_string()
            .contains("128")
    );
    assert!(!tgt.exists());
    plan.settings = Default::default();
    let report = convert::run(&plan, &Default::default()).unwrap();
    let b = bedrock_world::level::read(&tgt.join("level.dat"))
        .unwrap()
        .root;
    assert_eq!(b.get_int("spawnradius"), Some(128));
    assert_eq!(b.get_int("randomtickspeed"), Some(4096));
    assert!(b.get("pack:levelname").is_none());
    assert_eq!(b.get_str("LevelName"), Some("limits"));
    for key in ["spawnRadius", "randomTickSpeed", "pack:levelname"] {
        assert!(
            report.warnings.iter().any(|w| w.key == key),
            "missing warning for {key}"
        );
    }
    let j = tmp.path().join("modern");
    run(
        &tgt,
        &j,
        Some("26.4"),
        WorldSettings {
            spawn_radius: Some(500),
            ..Default::default()
        },
    );
    let modern = JavaWorld::open(&j).unwrap();
    assert_eq!(
        settings::from_java(&j, modern.data()).unwrap().spawn_radius,
        Some(500)
    );
}

/// scripts/headless_world_settings.py supplies a private, newly generated world.
#[test]
#[ignore = "requires a disposable vanilla world from headless_world_settings.py"]
fn vanilla_settings_round_trip() {
    let base = std::path::PathBuf::from(std::env::var_os("WORLDPORT_SETTINGS_FIXTURE").unwrap());
    let v = std::env::var("WORLDPORT_SETTINGS_VERSION").unwrap();
    let original = base.join("fixture");
    let be = base.join("bedrock");
    let output = base.join("result");
    assert!(!be.exists() && !output.exists());
    let expect = WorldSettings {
        game_mode: Some(GameMode::Creative),
        difficulty: Some(Difficulty::Easy),
        keep_inventory: Some(true),
        mob_griefing: Some(false),
        spawn_radius: Some(7),
        ..Default::default()
    };
    let w = JavaWorld::open(&original).unwrap();
    let src = settings::from_java(&original, w.data()).unwrap();
    assert_eq!(
        (
            src.game_mode,
            src.difficulty,
            src.keep_inventory,
            src.mob_griefing,
            src.spawn_radius
        ),
        (
            expect.game_mode,
            expect.difficulty,
            expect.keep_inventory,
            expect.mob_griefing,
            expect.spawn_radius
        )
    );
    run(&original, &be, None, Default::default());
    let b = settings::from_bedrock(
        &bedrock_world::level::read(&be.join("level.dat"))
            .unwrap()
            .root,
    );
    assert_eq!(
        src, b,
        "all eight editable source defaults should survive Java -> Bedrock"
    );
    run(
        &be,
        &output,
        Some(&v),
        WorldSettings {
            game_mode: Some(GameMode::Adventure),
            difficulty: Some(Difficulty::Hard),
            keep_inventory: Some(false),
            spawn_radius: Some(2),
            ..Default::default()
        },
    );
    let w = JavaWorld::open(&output).unwrap();
    let result = settings::from_java(&output, w.data()).unwrap();
    assert_eq!(
        result,
        WorldSettings {
            game_mode: Some(GameMode::Adventure),
            difficulty: Some(Difficulty::Hard),
            keep_inventory: Some(false),
            spawn_radius: Some(2),
            ..b
        }
    );
}
