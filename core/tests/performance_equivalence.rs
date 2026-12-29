//! Compare benchmark outputs after normalizing the *single* representation
//! change introduced by the optimization (fully uniform block palettes).
//! This checks every chunk's NBT tree, not just histograms or sample cells.
use bedrock_nbt::NbtTag;
use std::path::PathBuf;
use worldport_core::je::{JavaWorld,JeDimension};
use worldport_core::je::world::RegionCache;
use worldport_core::nbt::{NbtExt,compound,tag_list};

fn normalize(mut chunk:NbtTag)->NbtTag {
    let Some(NbtTag::List(sections))=chunk.get_mut("sections") else {return chunk};
    for section in sections {
        let Some(states)=section.get("block_states") else {continue};
        let Some(palette)=states.get_list("palette") else {continue};
        if palette.len()<=1 {continue;}
        let Some(longs)=states.get_i64_array("data") else {panic!("invalid non-singleton block palette")};
        let bits=(usize::BITS-(palette.len()-1).leading_zeros()).max(4) as usize;
        let lanes=64/bits;
        assert_eq!(longs.len(),4096_usize.div_ceil(lanes));
        let mask=(1_u64<<bits)-1;
        let idx=|i:usize|((longs[i/lanes] as u64>>((i%lanes)*bits))&mask) as usize;
        let first=idx(0);assert!(first<palette.len());
        if (1..4096).all(|i|idx(i)==first) {
            section.set("block_states",compound([("palette",tag_list(vec![palette[first].clone()]))]));
        }
    }
    chunk
}
#[test]
#[ignore="Set WP_EQUIVALENCE_A/B to independently generated benchmark outputs"]
fn benchmark_outputs_are_semantically_equal() {
    let a=JavaWorld::open(&PathBuf::from(std::env::var_os("WP_EQUIVALENCE_A").unwrap())).unwrap();
    let b=JavaWorld::open(&PathBuf::from(std::env::var_os("WP_EQUIVALENCE_B").unwrap())).unwrap();
    assert_eq!(a.game_rules(),b.game_rules());
    assert_eq!(a.data_version(),b.data_version());
    assert_eq!(a.seed(),b.seed());
    assert_eq!(a.world_gen_settings(),b.world_gen_settings());
    assert_eq!(a.total_ticks(),b.total_ticks());
    assert_eq!(a.day_ticks(),b.day_ticks());
    let mut ca=RegionCache::default();let mut cb=RegionCache::default();
    let mut checked=0u64;
    for dim in [JeDimension::Overworld,JeDimension::Nether,JeDimension::End] {
        let first=a.chunk_positions(dim).unwrap();let second=b.chunk_positions(dim).unwrap();
        assert_eq!(first,second,"chunk coordinates differ");
        for pos in first {
            let left=normalize(a.read_chunk_cached(&mut ca,dim,pos).unwrap().unwrap());
            let right=normalize(b.read_chunk_cached(&mut cb,dim,pos).unwrap().unwrap());
            assert!(left==right,"different chunk at {dim:?}/{pos:?}");
            assert_eq!(a.read_entity_chunk_cached(&mut ca,dim,pos).unwrap(),
                       b.read_entity_chunk_cached(&mut cb,dim,pos).unwrap());
            checked+=1;
        }
    }
    assert!(checked>0);println!("semantic equality: all {checked} chunk NBT trees, all dimensions and game rules");
}
