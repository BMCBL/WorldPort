use bedrock_nbt::NbtTag;
use bedrock_world::{ActorUid, ChunkPos, CreateOptions, Dimension, World};
use bytes::Bytes;
use std::path::PathBuf;
use worldport_core::convert::{self, ConversionOptions, ConversionPlan};
use worldport_core::nbt::{compound, empty_compound, tag_list, tag_string};

fn stack(name: &str, damage: i16) -> NbtTag {
    compound([("Name", tag_string(format!("minecraft:{name}"))),
        ("Count", NbtTag::Byte(1)), ("Damage", NbtTag::Short(damage))])
}

fn create_fixture(root: &std::path::Path) {
    let mut opts = CreateOptions::new("Synthetic entity codec fixture", 4189);
    opts.spawn.x=8; opts.spawn.y=71; opts.spawn.z=8;
    opts.last_opened_with_version=Some([1,26,40,5,0]);
    let world=World::create(root, opts).unwrap();
    let mut tx=world.import_transaction();
    let mut prefix=0i32.to_le_bytes().to_vec();
    prefix.extend(0i32.to_le_bytes());
    let mut key=prefix.clone();key.push(0x2c);
    tx.put_raw_key(Bytes::from(key),Bytes::from_static(&[42]));
    let mut key=prefix.clone();key.extend([0x2f,4]);
    let mut bytes=vec![9,1,4,4];
    let mut words=[0u32;256];
    for x in 0..16 {for z in 0..16 {for y in 0..16 {
        let index=x*256+z*16+y;
        let id=match(x,y,z){ (4,7,4)=>2, (5,7,4)=>3, (_,6,_)=>1, _=>0 };
        words[index/16]|=id << (2*(index%16));
    }}}
    for word in words {bytes.extend(word.to_le_bytes());}
    bytes.extend(4i32.to_le_bytes());
    for name in ["air","stone","chest","suspicious_sand"] {
        let tag=compound([("name",tag_string(format!("minecraft:{name}"))),("states",empty_compound()),
            ("version",NbtTag::Int(0x011a2800))]);
        bytes.extend(bedrock_nbt::serialize_root(&tag).unwrap());
    }
    tx.put_raw_key(Bytes::from(key),Bytes::from(bytes));
    let mut flower=stack("red_flower",4);
    if let NbtTag::Compound(c)=&mut flower {c.insert("Slot".into(),NbtTag::Byte(0));}
    let chest=compound([("id",tag_string("Chest")),("x",NbtTag::Int(4)),("y",NbtTag::Int(71)),("z",NbtTag::Int(4)),
        ("Items",tag_list(vec![flower]))]);
    let brush=compound([("id",tag_string("BrushableBlock")),("x",NbtTag::Int(5)),("y",NbtTag::Int(71)),("z",NbtTag::Int(4)),
        ("brush_direction",NbtTag::Byte(3)),("item",stack("emerald",0))]);
    let mut record=bedrock_nbt::serialize_root(&chest).unwrap();
    record.extend(bedrock_nbt::serialize_root(&brush).unwrap());
    let mut key=prefix.clone();key.push(0x31);
    tx.put_raw_key(Bytes::from(key),Bytes::from(record));
    let actor=compound([("identifier",tag_string("minecraft:zombie")),("UniqueID",NbtTag::Long(1234567)),
        ("Pos",tag_list(vec![NbtTag::Float(8.5),NbtTag::Float(71.0),NbtTag::Float(8.5)])),
        ("NoAI",NbtTag::Byte(1)),("PersistenceRequired",NbtTag::Byte(1)),
        ("Invulnerable",NbtTag::Byte(1)),
        ("Mainhand",tag_list(vec![stack("iron_sword",0)])),
        ("Armor",tag_list(vec![stack("iron_helmet",0),empty_compound(),empty_compound(),stack("golden_boots",0)])),
        ("Attributes",tag_list(vec![
            compound([("Name",tag_string("minecraft:health")),("Base",NbtTag::Float(20.0)),("Current",NbtTag::Float(20.0))]),
            compound([("Name",tag_string("minecraft:movement")),("Base",NbtTag::Float(0.25))]),
            compound([("Name",tag_string("minecraft:underwater_movement")),("Base",NbtTag::Float(0.1))])
        ]))]);
    tx.put_actor(ChunkPos{x:0,z:0,dimension:Dimension::Overworld},ActorUid(1234567),
        Bytes::from(bedrock_nbt::serialize_root(&actor).unwrap())).unwrap();
    // Independent persistent Bedrock actor records: no converter-generated
    // entity payload. Replacing either non-sand material with default sand
    // would still "load", so the headless check asserts the landed material.
    for (i, name, states) in [
        (0, "sand", vec![("sand_type", tag_string("red"))]),
        (1, "gravel", vec![]),
        (2, "yellow_concrete_powder", vec![]),
    ] {
        let falling=compound([("identifier",tag_string("minecraft:falling_block")),
            ("UniqueID",NbtTag::Long(55555+i)),("Time",NbtTag::Byte(2)),
            ("Pos",tag_list(vec![NbtTag::Float(9.5+i as f32),NbtTag::Float(77.),NbtTag::Float(8.5)])),
            ("Motion",tag_list(vec![NbtTag::Float(0.),NbtTag::Float(-0.05),NbtTag::Float(0.)])),
            ("FallingBlock",compound([("name",tag_string(format!("minecraft:{name}"))),
                ("states",NbtTag::Compound(states.into_iter().map(|(k,v)|(k.to_owned(),v)).collect())),
                ("version",NbtTag::Int(0x011a2800))]))]);
        tx.put_actor(ChunkPos{x:0,z:0,dimension:Dimension::Overworld},ActorUid(55555+i),
            Bytes::from(bedrock_nbt::serialize_root(&falling).unwrap())).unwrap();
    }
    tx.commit().unwrap();
    world.compact_storage().unwrap();
}

#[test]
#[ignore = "Run with WORLDPORT_ENTITY_FIXTURE_ROOT, followed by scripts/headless_entity_probe.py"]
fn synthetic_entity_fixture() {
    let root=PathBuf::from(std::env::var_os("WORLDPORT_ENTITY_FIXTURE_ROOT").unwrap());
    assert!(!root.join("source").exists() && !root.join("converted").exists());
    create_fixture(&root.join("source"));
    let mut plan=ConversionPlan::new(&root.join("source"),&root.join("converted"));
    let version=std::env::var("WORLDPORT_ENTITY_VERSION").unwrap_or_else(|_| "26.4".into());
    plan.target_version=Some(version.clone());
    let report=convert::run(&plan,&ConversionOptions::default()).unwrap();
    assert_eq!(report.counters.chunks,1);
    assert_eq!(report.counters.entities,4);
    assert_eq!(report.counters.block_entities,2);
    if std::env::var_os("WORLDPORT_ENTITY_ROUNDTRIP").is_some() {
        let to_be=ConversionPlan::new(&root.join("converted"),&root.join("back-to-bedrock"));
        let reverse=convert::run(&to_be,&ConversionOptions::default()).unwrap();
        assert_eq!(reverse.counters.entities,4);
        let mut to_java=ConversionPlan::new(&root.join("back-to-bedrock"),&root.join("roundtrip"));
        to_java.target_version=Some(version);
        assert_eq!(convert::run(&to_java,&ConversionOptions::default()).unwrap().counters.entities,4);
    }
}
