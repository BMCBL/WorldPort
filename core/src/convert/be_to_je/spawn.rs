use super::*;

/// At most four chunks are read, only when the source spawn height is dynamic.
/// Prefer the original X/Z, then the closest converted nonempty column (stable
/// ties). Heightmaps hold one above the highest block relative to min Y.
pub(super) fn resolve_dynamic_spawn(
    root: &Path,
    target: &JavaTarget,
    origin: [i32; 3],
) -> Result<Option<[i32; 3]>> {
    let region = target
        .dimension_dir(root, JeDimension::Overworld)
        .join("region");
    let mut cache = crate::je::world::RegionCache::default();
    let mut heights: BTreeMap<(i32, i32), Option<Vec<i64>>> = BTreeMap::new();
    let mut offsets: Vec<_> = (-8i32..=8)
        .flat_map(|dz| {
            (-8i32..=8).filter_map(move |dx| {
                let distance = dx * dx + dz * dz;
                (distance <= 64).then_some((distance, dz, dx))
            })
        })
        .collect();
    offsets.sort_unstable();
    for (_, dz, dx) in offsets {
        let (Some(x), Some(z)) = (origin[0].checked_add(dx), origin[2].checked_add(dz)) else {
            continue;
        };
        let p = JeChunkPos::new(x.div_euclid(16), z.div_euclid(16));
        let key = (p.x, p.z);
        if let std::collections::btree_map::Entry::Vacant(entry) = heights.entry(key) {
            let (lx, lz) = p.local();
            let path = region.join(format!(
                "r.{}.{}.mca",
                p.x.div_euclid(32),
                p.z.div_euclid(32)
            ));
            let words = if let Some(bytes) = cache.read_chunk(&path, lx, lz)? {
                let chunk = je_nbt::decode(&bytes)?;
                match chunk
                    .tag
                    .get("Heightmaps")
                    .and_then(|hm| hm.get("WORLD_SURFACE"))
                {
                    Some(NbtTag::LongArray(words)) => Some(words.clone()),
                    _ => None,
                }
            } else {
                None
            };
            entry.insert(words);
        }
        let index = (z.rem_euclid(16) * 16 + x.rem_euclid(16)) as usize;
        if let Some(word) = heights[&key].as_ref().and_then(|w| w.get(index / 7)) {
            let y = ((word >> (9 * (index % 7))) & 511) as i32 - 64;
            if (-63..319).contains(&y) {
                return Ok(Some([x, y, z]));
            }
        }
    }
    Ok(None)
}
