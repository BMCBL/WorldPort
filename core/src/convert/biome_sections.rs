//! On disk Java 26.4 separates terrain noise (4³) from the actual biome at each
//! block (16³). Never put quart data in a per-block container, even if a
//! single-entry palette happens to make both encodings indistinguishable.
use bedrock_nbt::NbtTag;
use bedrock_world::BiomeStorage;
use bedrock_world::Dimension;
use crate::convert::UnknownDataPolicy;
use crate::error::{Result, WorldPortError};
use crate::mapping::biomes::{Availability, for_bedrock, for_java, java_biome_name};
use crate::report::{ReportBuilder, WarningCode};

/// A biome palette cannot have an empty cell. Drop discards the unsupported
/// identity, NOT terrain: it writes the dimension default. Fallback prefers a
/// known similar habitat; Error refuses any approximation.
#[derive(Clone, Copy)]
pub(super) struct BiomePolicy {
    pub dimension: Dimension,
    pub mode: UnknownDataPolicy,
}

impl BiomePolicy {
    pub(super) fn default_id(self) -> u32 {
        match self.dimension { Dimension::Nether => 8, Dimension::End => 9, _ => 1 }
    }
    fn resolve<T: Copy>(
        self, mapping: Availability<T>, default: T,
        source: impl FnOnce() -> String, label: impl Fn(T) -> &'static str,
        target: impl FnOnce() -> String, report: &mut ReportBuilder,
    ) -> Result<T> {
        if let Availability::Exact(value) = mapping { return Ok(value); }
        let source = source();
        let target = target();
        if self.mode == UnknownDataPolicy::Error {
            return Err(WorldPortError::unsupported(format!("biome {source} has no exact mapping in {target}")));
        }
        let is_drop = self.mode == UnknownDataPolicy::Drop;
        let value = match mapping {
            Availability::Approximate(v) if !is_drop => v,
            _ => default,
        };
        let action = if is_drop { "discarded source biome identity; wrote required dimension fallback" }
            else { "substituted biome" };
        let message = format!("{source} has no exact biome in {target}; {action} minecraft:{}", label(value));
        let code = if matches!(mapping, Availability::Unknown) {
            *report.unmapped().biomes.entry(source.clone()).or_default() += 1;
            WarningCode::UnmappedBiome
        } else if is_drop { WarningCode::Pruned } else { WarningCode::Lossy };
        // If a custom biome occurs in both Nether and End, its two replacement
        // biomes must not be conflated in the report.
        report.warn(code, format!("biome:{source}->minecraft:{}", label(value)), message);
        Ok(value)
    }
}
use crate::nbt::{NbtExt, TagValue, tag_list};
use indexmap::IndexMap;

pub(super) fn biome_bits(len: usize) -> u32 {
    usize::BITS - len.saturating_sub(1).leading_zeros()
}

pub(super) const FULL_RESOLUTION: i32 = 5136;

pub(super) fn emit(
    section: &mut IndexMap<String, NbtTag>,
    storages: Option<&[BiomeStorage]>, sy: i8, version: i32, policy: BiomePolicy, report: &mut ReportBuilder,
) -> Result<()> {
    let Some(storage) = storages.and_then(|all| {
        all.iter().find(|s| s.y == Some(i32::from(sy) * 16))
            .or_else(|| all.iter().find(|s| s.y.is_none()))
    }) else { return Ok(()) };
    if storage.palette.is_empty() || storage.palette.as_slice() == [u32::MAX] { return Ok(()) }
    // Compact duplicate IDs introduced by Bedrock→Java biome aliases first.
    let mut names = Vec::new();
    let default = java_biome_name(policy.default_id()).expect("dimension fallback is vanilla");
    let slots: Vec<u16> = storage.palette.iter().enumerate().map(|(index, id)| {
        let name = if storage.counts.get(index) == Some(&0) && storage.palette.len() > 1 {
            default
        } else {
            policy.resolve(for_java(*id, version), default,
                || format!("bedrock:{} ({})", id, java_biome_name(*id).unwrap_or("unregistered")),
                |name| name, || format!("Java DataVersion {version}"), report)?
        };
        let slot = names.iter().position(|n| *n == name).unwrap_or_else(|| {
            names.push(name); names.len() - 1
        });
        Ok(slot as u16)
    }).collect::<Result<_>>()?;
    let encode = |side: usize| {
        let mut palette = Vec::new();
        let mut used = vec![None; names.len()];
        let mut indices = Vec::new();
        if names.len() == 1 { palette.push(names[0]); } else {
            indices.reserve(side.pow(3));
            for y in 0..side { for z in 0..side { for x in 0..side {
                let sample = |n: usize| if side == 4 { (n*4+2) as u8 } else { n as u8 };
                let source = storage.palette_index_at(sample(x),sample(y),sample(z)).unwrap_or(0) as usize;
                let slot = slots.get(source).copied().unwrap_or(0) as usize;
                let slot = *used[slot].get_or_insert_with(|| {
                    palette.push(names[slot]); (palette.len()-1) as u16
                });
                indices.push(slot);
            }}}
        }
        let bits = biome_bits(palette.len());
        let mut out = IndexMap::new();
        out.insert("palette".into(), tag_list(palette.into_iter().map(|name| NbtTag::String(format!("minecraft:{name}"))).collect()));
        if bits != 0 { out.insert("data".into(), super::be_to_je::pack_indices(&indices,bits)); }
        NbtTag::Compound(out)
    };
    if version >= FULL_RESOLUTION {
        section.insert("noise_biomes".into(), encode(4));
        section.insert("biomes".into(), encode(16));
    } else {
        section.insert("biomes".into(), encode(4));
    }
    Ok(())
}

pub(crate) fn uniform(id: u32) -> BiomeStorage {
    BiomeStorage { y: None, palette: vec![id], indices: None, counts: vec![4096] }
}

// Read the chunk's own version, not the enclosing level.dat: saved worlds can
// contain chunks last written by different versions.
pub(super) fn read(section: &NbtTag, version: i32, policy: BiomePolicy, report: &mut ReportBuilder) -> Result<Option<BiomeStorage>> {
    let Some((names, mut storage)) = read_storage(section, version) else { return Ok(None) };
    // Validate *used* entries against the actual stable Bedrock writer release,
    // not the source Java DataVersion and not an unfulfilled user target.
    let default = policy.default_id();
    let mut compact = Vec::new();
    let mut counts = Vec::new();
    let mut remap = vec![0; names.len()];
    for (i, name) in names.into_iter().enumerate() {
        if storage.counts[i] == 0 { continue; }
        let id = policy.resolve(for_bedrock(name), default, || name.to_string(),
            |id| java_biome_name(id).unwrap_or("unknown"),
            || format!("stable Bedrock {}", crate::mapping::schema::TARGET_BEDROCK_VERSION), report)?;
        let slot = compact.iter().position(|n| *n == id).unwrap_or_else(|| {
            compact.push(id); counts.push(0); compact.len() - 1
        });
        remap[i] = slot as u16;
        counts[slot] += storage.counts[i];
    }
    if compact.len() == 1 { return Ok(Some(uniform(compact[0]))); }
    if let Some(indices) = &mut storage.indices {
        indices.iter_mut().for_each(|index| *index = remap[*index as usize]);
    }
    storage.palette = compact;
    storage.counts = counts;
    Ok(Some(storage))
}

fn read_storage(section: &NbtTag, version: i32) -> Option<(Vec<&str>, BiomeStorage)> {
    let (container, side) = match (section.get("biomes"), version >= FULL_RESOLUTION) {
        (Some(c), true) => (c, 16usize),
        (Some(c), false) => (c, 4),
        (None, true) => (section.get("noise_biomes")?, 4),
        _ => return None,
    };
    let palette = container.get_list("palette")?;
    let names: Vec<&str> = palette.iter().map(|item| item.as_str_value()).collect::<Option<_>>()?;
    if names.is_empty() || names.len() > side.pow(3) { return None; }
    if names.len() == 1 { return Some((names, uniform(0))); }
    let bits = biome_bits(names.len());
    let longs = container.get_i64_array("data")?;
    let lanes = 64 / bits as usize;
    if longs.len() != side.pow(3).div_ceil(lanes) { return None; }
    let mask=(1u64 << bits)-1;
    let mut counts=vec![0; names.len()];
    let mut indices=Vec::with_capacity(4096);
    for x in 0..16 { for z in 0..16 { for y in 0..16 {
        let i = ((y*side/16*side + z*side/16)*side) + x*side/16;
        let src=((longs[i/lanes] as u64 >> (i%lanes * bits as usize)) & mask) as usize;
        *counts.get_mut(src)? += 1;
        indices.push(u16::try_from(src).ok()?);
    }}}
    Some((names, BiomeStorage { y: None, palette: Vec::new(), indices: Some(indices), counts }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_biomes_have_distinct_wire_sizes_and_axes() {
        let policy = BiomePolicy { dimension: Dimension::Overworld, mode: UnknownDataPolicy::Fallback };
        let mut report = ReportBuilder::new("", "", "", "");
        let mut indices=vec![0;4096];
        // Two blocks within the SAME quart must stay different in 26.4.
        indices[9*256 + 3*16 + 5]=1;
        indices[10*256 + 2*16 + 6]=1;
        let source=BiomeStorage{y:Some(-16),palette:vec![1,2],indices:Some(indices),counts:vec![4094,2]};
        for (version, old) in [(5023,true),(5136,false)] {
            let mut s=IndexMap::new();
            emit(&mut s,Some(std::slice::from_ref(&source)),-1,version,policy,&mut report).unwrap();
            let s=NbtTag::Compound(s);
            assert_eq!(s.get("biomes").unwrap().get_i64_array("data").unwrap().len(),if old {1} else {64});
            assert_eq!(s.get("noise_biomes").map(|t|t.get_i64_array("data").unwrap().len()),(!old).then_some(1));
            let mut got=read(&s,version,policy,&mut report).unwrap().unwrap();got.y=Some(-16);
            assert_eq!(got.biome_id_at(9,5,3),Some(2));
            assert_eq!(got.biome_id_at(8,4,0),Some(if old {2} else {1}));
            if old {assert!(read(&s,FULL_RESOLUTION,policy,&mut report).unwrap().is_none());}
        }
    }
    fn policies(mode: UnknownDataPolicy, dimension: Dimension) -> BiomePolicy {
        BiomePolicy { dimension, mode }
    }

    fn written(source: u32, version: i32, policy: BiomePolicy, report: &mut ReportBuilder) -> Result<NbtTag> {
        let mut section = IndexMap::new();
        emit(&mut section, Some(&[uniform(source)]), 0, version, policy, report)?;
        Ok(NbtTag::Compound(section))
    }

    fn first_id(section: &NbtTag) -> &str {
        section.get("biomes").unwrap().get_list("palette").unwrap()[0].as_str_value().unwrap()
    }

    #[test]
    fn release_boundaries_gate_names_before_chunk_encoding() {
        let policy = policies(UnknownDataPolicy::Fallback, Dimension::Overworld);
        let mut report = ReportBuilder::new("bedrock", "java", "", "");
        // Tuple = Bedrock source, Java release immediately before/at availability,
        // emitted approximate/retained names. No terrain or dimension is erased.
        for (id, old, new, approximate, exact) in [
            (190, 2975, 3105, "dripstone_caves", "deep_dark"),
            (191, 2975, 3105, "swamp", "mangrove_swamp"),
            (192, 3337, 3463, "meadow", "cherry_grove"),
            (193, 4082, 4189, "dark_forest", "pale_garden"),
            (194, 4790, 4903, "dripstone_caves", "sulfur_caves"),
            (195, 4903, 5023, "forest", "dappled_forest"),
            (196, 5023, 5136, "frozen_peaks", "ice_caves"),
        ] {
            assert_eq!(first_id(&written(id, old, policy, &mut report).unwrap()), format!("minecraft:{approximate}"));
            assert_eq!(first_id(&written(id, new, policy, &mut report).unwrap()), format!("minecraft:{exact}"));
        }
        let rows = report.finish().warnings;
        assert_eq!(rows.len(), 7);
        assert!(rows.iter().all(|row| row.code == WarningCode::Lossy && row.count == 1));
    }

    #[test]
    fn drop_and_error_never_serialize_unknown_registry_entries() {
        let mut report = ReportBuilder::new("", "", "", "");
        let unknown = written(30001, 4440, policies(UnknownDataPolicy::Drop, Dimension::Nether), &mut report).unwrap();
        assert_eq!(first_id(&unknown), "minecraft:nether_wastes");
        let dropped = written(196, 4440, policies(UnknownDataPolicy::Drop, Dimension::Overworld), &mut report).unwrap();
        assert_eq!(first_id(&dropped), "minecraft:plains");
        assert!(written(196, 4440, policies(UnknownDataPolicy::Error, Dimension::Nether), &mut report).is_err());
        assert!(written(196, 5136, policies(UnknownDataPolicy::Error, Dimension::Overworld), &mut report).is_ok());
        let end = policies(UnknownDataPolicy::Fallback, Dimension::End);
        let make = |name: &str| crate::nbt::compound([("biomes", crate::nbt::compound([("palette", tag_list(vec![NbtTag::String(name.into())]))]))]);
        assert_eq!(read(&make("minecraft:end_highlands"), 4440, end, &mut report).unwrap().unwrap(), uniform(9));
        assert_eq!(read(&make("pack:plains"), 4440, end, &mut report).unwrap().unwrap(), uniform(9));
        assert_eq!(read(&make("minecraft:ice_caves"), 5136, end, &mut report).unwrap().unwrap(), uniform(183)); // no experimental output
        assert!(read(&make("pack:rainforest"), 4440, policies(UnknownDataPolicy::Error, Dimension::End), &mut report).is_err());
        let rows = report.finish();
        assert_eq!(rows.unmapped.biomes.get("pack:plains"), Some(&1));
        assert!(rows.warnings.iter().any(|r| r.code == WarningCode::Pruned));
    }

}
