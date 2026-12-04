// SPDX-License-Identifier: GPL-3.0-only
//! V07 retail compute descriptor planning, separate from the Leonida bindless map.
//! This is the CPU-side boundary for an immutable Vulkan descriptor write batch.
//! The caller must resolve and pin live resources under its session lock and keep
//! those pins until GPU completion. An ID is not a resource ownership reference.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(u32)]
pub enum Kind { SampledImage=0, StorageImage=1, UniformBuffer=2, Sampler=3 }

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Binding { pub set: u32, pub register: u32, pub kind: Kind }
impl Binding {
    pub fn vk_binding(self) -> Result<u32, Error> {
        if self.set > 1 || self.register >= 1024 { return Err(Error::Layout); }
        Ok(self.kind as u32 * 1024 + self.register)
    }
}

/// Byte offsets are relative to the actual bound guest table, not a logical
/// register index. The compiler must supply corroborated physical mappings.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Source {
    Table { root_parameter: u32, byte_offset: u32 },
    StaticSampler { space: u32, register: u32 },
    RootConstant { root_parameter: u32 },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dimension { D1, D2 }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shape { Image { dimension:Dimension, arrayed: bool, storage_format: Option<u32> }, Uniform, Sampler }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Requirement { pub binding: Binding, pub source: Source, pub shape: Shape }

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Resource { pub id: u64, pub generation: u64 }
impl Resource {
    fn valid(self) -> bool { self.id != 0 && self.generation != 0 }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum View {
    Image { resource: Resource, dimension:Dimension, writable: bool, arrayed: bool, format: u32,
            first_mip: u32, mips: u32, total_mips: u32,
            first_layer: u32, layers: u32, total_layers: u32 },
    Uniform { resource: Resource, offset: u64, bytes: u64, resource_bytes: u64 },
    Sampler { resource: Resource },
}
impl View {
    pub fn resource(self) -> Resource {
        match self { Self::Image {resource,..} | Self::Uniform {resource,..}
            | Self::Sampler {resource} => resource }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error { Layout, Duplicate, Source, Missing, Kind, Range, Format, Stale, Limit }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits { pub uniform_alignment: u64, pub max_uniform_range: u64 }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Write { pub set: u32, pub binding: u32, pub view: View }

#[derive(Clone,Debug)]
pub struct Plan { requirements: Vec<Requirement> }
#[derive(Debug)]
pub struct Snapshot {
    epoch: u64,
    writes: Vec<Write>,
    resources: BTreeSet<Resource>,
}
impl Snapshot {
    pub fn epoch(&self) -> u64 { self.epoch }
    pub fn writes(&self) -> &[Write] { &self.writes }
    pub fn resources(&self) -> &BTreeSet<Resource> { &self.resources }
    /// Recheck immediately before recording; this does not replace GPU pins.
    pub fn check_live(&self, mut live: impl FnMut(Resource) -> bool) -> Result<(), Error> {
        if self.resources.iter().copied().all(&mut live) { Ok(()) }
        else { Err(Error::Stale) }
    }
}
impl Plan {
    pub fn requirements(&self) -> &[Requirement] { &self.requirements }
    pub fn new(mut requirements: Vec<Requirement>) -> Result<Self, Error> {
        if requirements.is_empty() || requirements.len() > 32 { return Err(Error::Limit); }
        let mut keys = BTreeSet::new();
        let mut sources = BTreeSet::new();
        for r in &requirements {
            let b = r.binding;
            if !keys.insert((b.set,b.vk_binding()?)) || !sources.insert(r.source) {
                return Err(Error::Duplicate);
            }
            match (b.kind, r.shape, r.source) {
                (Kind::UniformBuffer, Shape::Uniform, Source::RootConstant{root_parameter})
                    if root_parameter<64=>{},
                (Kind::Sampler, Shape::Sampler, Source::StaticSampler {space, register})
                    if (space,register)==(b.set,b.register) => {},
                (Kind::SampledImage, Shape::Image {storage_format:None,..},
                    Source::Table {root_parameter,byte_offset})
                | (Kind::StorageImage, Shape::Image {storage_format:Some(1..),..},
                    Source::Table {root_parameter,byte_offset})
                | (Kind::UniformBuffer, Shape::Uniform,
                    Source::Table {root_parameter,byte_offset})
                    if root_parameter < 64 && byte_offset % 32 == 0
                        && byte_offset <= 32*1_048_575 => {},
                _ => return Err(Error::Source),
            }
        }
        requirements.sort_by_key(|r|(r.binding.set,r.binding.kind,r.binding.register));
        Ok(Self{requirements})
    }

    /// The resolver must operate on one consistent descriptor-heap snapshot.
    /// No missing descriptor becomes a dummy resource or a successful write.
    pub fn snapshot(&self, epoch: u64, limits: Limits,
                    mut resolve: impl FnMut(Source) -> Option<View>)
                    -> Result<Snapshot, Error> {
        if epoch == 0 { return Err(Error::Stale); }
        if !limits.uniform_alignment.is_power_of_two() || limits.max_uniform_range == 0 {
            return Err(Error::Limit);
        }
        let mut writes=Vec::with_capacity(self.requirements.len());
        let mut resources=BTreeSet::new();
        for r in &self.requirements {
            let view=resolve(r.source).ok_or(Error::Missing)?;
            let resource=view.resource();
            if !resource.valid() { return Err(Error::Stale); }
            if matches!(r.source,Source::RootConstant{..})&&
                !matches!(view,View::Uniform{offset:0,bytes:4,resource_bytes:4,..}){return Err(Error::Range);}
            match (r.shape,view) {
                (Shape::Uniform,View::Uniform{offset,bytes,resource_bytes,..}) => {
                    if offset % limits.uniform_alignment != 0 || bytes == 0
                        || bytes > limits.max_uniform_range
                        || offset.checked_add(bytes).is_none_or(|end|end>resource_bytes) {
                        return Err(Error::Range);
                    }
                }
                (Shape::Image{dimension,arrayed,storage_format},
                    View::Image{dimension:view_dimension,writable,arrayed:actual,format,first_mip,mips,total_mips,
                        first_layer,layers,total_layers,..}) => {
                    if dimension!=view_dimension || arrayed!=actual || (!arrayed && layers!=1) { return Err(Error::Kind); }
                    if mips==0 || layers==0
                        || first_mip.checked_add(mips).is_none_or(|end|end>total_mips)
                        || first_layer.checked_add(layers).is_none_or(|end|end>total_layers) {
                        return Err(Error::Range);
                    }
                    if let Some(expected)=storage_format {
                        if !writable { return Err(Error::Kind); }
                        if format!=expected { return Err(Error::Format); }
                        if mips!=1 { return Err(Error::Range); }
                    }
                }
                (Shape::Sampler,View::Sampler{..}) => {},
                _ => return Err(Error::Kind),
            }
            writes.push(Write{set:r.binding.set,binding:r.binding.vk_binding()?,view});
            resources.insert(resource);
        }
        Ok(Snapshot{epoch,writes,resources})
    }
}
/// Builds a bounded map from one guest descriptor-table read. Duplicate
/// addresses are errors; partial reads cannot be mistaken for null views.
pub fn table_views(entries: &[(Source,View)]) -> Result<BTreeMap<Source,View>, Error> {
    if entries.len()>32 { return Err(Error::Limit); }
    let mut result=BTreeMap::new();
    for &(source,view) in entries {
        if result.insert(source,view).is_some() { return Err(Error::Duplicate); }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(offset:u32)->Source { Source::Table{root_parameter:0,byte_offset:offset} }
    fn req(kind:Kind,reg:u32,offset:u32,shape:Shape)->Requirement {
        Requirement{binding:Binding{set:1,register:reg,kind},source:source(offset),shape}
    }
    fn resource(id:u64)->Resource { Resource{id,generation:1} }
    fn image(id:u64)->View {
        View::Image{resource:resource(id),dimension:Dimension::D2,writable:true,arrayed:false,format:109,
            first_mip:0,mips:1,total_mips:2,first_layer:0,layers:1,total_layers:1}
    }
    fn uniform(offset:u64,bytes:u64)->View {
        View::Uniform{resource:resource(2),offset,bytes,resource_bytes:1024}
    }
    const LIMITS:Limits=Limits{uniform_alignment:256,max_uniform_range:512};
    #[test] fn distinct_register_classes_and_physical_order() {
        let p=Plan::new(vec![
            req(Kind::UniformBuffer,27,96,Shape::Uniform),
            req(Kind::StorageImage,27,32,Shape::Image{dimension:Dimension::D2,arrayed:false,storage_format:Some(109)}),
            req(Kind::SampledImage,267,0,Shape::Image{dimension:Dimension::D2,arrayed:false,storage_format:None}),
        ]).unwrap();
        let mut map=table_views(&[(source(0),image(3)),(source(32),image(1)),
            (source(96),uniform(256,128))]).unwrap();
        let s=p.snapshot(8,LIMITS,|key|map.get(&key).copied()).unwrap();
        assert_eq!(s.writes().iter().map(|w|w.binding).collect::<Vec<_>>(),[267,1051,2075]);
        map.insert(source(96),uniform(0,256));
        assert_eq!(s.writes()[2].view,uniform(256,128));
        assert_eq!(s.epoch(),8);
        assert_eq!(s.resources().len(),3);
        assert_eq!(s.check_live(|r|r.id!=2),Err(Error::Stale));
        assert_eq!(s.check_live(|_|true),Ok(()));
    }
    #[test] fn rejects_missing_invalid_uniform_and_duplicate() {
        let r=req(Kind::UniformBuffer,27,96,Shape::Uniform);
        assert_eq!(Plan::new(vec![r,r]).unwrap_err(),Error::Duplicate);
        let p=Plan::new(vec![r]).unwrap();
        assert_eq!(p.snapshot(1,LIMITS,|_|None).unwrap_err(),Error::Missing);
        for v in [uniform(1,128),uniform(768,512),uniform(0,0),
            uniform(u64::MAX-255,512),uniform(0,513)] {
            assert_eq!(p.snapshot(1,LIMITS,|_|Some(v)).unwrap_err(),Error::Range);
        }
        assert_eq!(p.snapshot(1,LIMITS,|_|Some(image(1))).unwrap_err(),Error::Kind);
    }
    #[test] fn validates_array_format_and_storage_access() {
        let r=req(Kind::StorageImage,27,32,Shape::Image{dimension:Dimension::D2,arrayed:true,storage_format:Some(109)});
        let p=Plan::new(vec![r]).unwrap();
        assert_eq!(p.snapshot(1,LIMITS,|_|Some(image(1))).unwrap_err(),Error::Kind);
        let v=View::Image{resource:resource(1),dimension:Dimension::D2,writable:true,arrayed:true,format:37,
            first_mip:0,mips:1,total_mips:1,first_layer:0,layers:2,total_layers:2};
        assert_eq!(p.snapshot(1,LIMITS,|_|Some(v)).unwrap_err(),Error::Format);
    }
    #[test] fn inline_constant_uses_exact_immutable_word() {
        let r=Requirement{binding:Binding{set:0,register:17,kind:Kind::UniformBuffer},
            source:Source::RootConstant{root_parameter:1},shape:Shape::Uniform};
        let p=Plan::new(vec![r]).unwrap();
        let value=View::Uniform{resource:resource(9),offset:0,bytes:4,resource_bytes:4};
        assert_eq!(p.snapshot(1,LIMITS,|_|Some(value)).unwrap().writes()[0].binding,2065);
        assert_eq!(p.snapshot(1,LIMITS,|_|Some(uniform(0,4))).unwrap_err(),Error::Range);
        assert_eq!(p.snapshot(1,LIMITS,|_|None).unwrap_err(),Error::Missing);
    }
    #[test] fn static_sampler_must_match_root_register() {
        let mut r=Requirement{binding:Binding{set:1,register:3,kind:Kind::Sampler},
            source:Source::StaticSampler{space:1,register:3},shape:Shape::Sampler};
        let p=Plan::new(vec![r]).unwrap();
        assert_eq!(p.snapshot(1,LIMITS,|_|Some(View::Sampler{resource:resource(4)}))
            .unwrap().writes()[0].binding,3075);
        r.source=Source::StaticSampler{space:0,register:3};
        assert_eq!(Plan::new(vec![r]).unwrap_err(),Error::Source);
    }
}
