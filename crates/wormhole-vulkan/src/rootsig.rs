// SPDX-License-Identifier: GPL-3.0-only
//! Independent RTS0 1.0/1.1 wire decoder. Binding locations are metadata,
//! not Vulkan descriptor indices or a GPU execution authorization.
//! Offsets are relative to the payload, not the enclosing DXBC header.
const MAX_PARAMS:usize=4096;
const MAX_RANGES:usize=16384;
const MAX_SAMPLERS:usize=4096;

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Range {
    pub kind:u32,pub count:u32,pub register:u32,pub space:u32,
    pub flags:u32,pub offset:u32,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub enum Binding {
    Table(Vec<Range>),
    Constants{register:u32,space:u32,words:u32},
    Address{kind:u32,register:u32,space:u32,flags:u32},
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Parameter {pub visibility:u32,pub binding:Binding}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Signature {
    pub version:u32,pub flags:u32,pub parameters:Vec<Parameter>,
    pub static_samplers:Vec<[u32;13]>,
}
fn read<const N:usize>(bytes:&[u8])->Result<[u32;N],String>{
    let mut result=[0;N];
    for (i,dst) in result.iter_mut().enumerate(){
        let word=bytes.get(i*4..i*4+4).ok_or("truncated RTS0 word")?;
        *dst=u32::from_le_bytes(word.try_into().map_err(|_|"invalid word")?);
    }
    Ok(result)
}
fn slice(bytes:&[u8],offset:u32,count:u32,stride:usize)->Result<&[u8],String>{
    let start=offset as usize;
    if count==0{return Ok(&[]);}
    if start<24||start%4!=0{return Err("unaligned or header-overlapping RTS0 section".into());}
    let length=(count as usize).checked_mul(stride).ok_or("RTS0 section overflow")?;
    let end=start.checked_add(length).ok_or("RTS0 section overflow")?;
    bytes.get(start..end).ok_or("RTS0 section outside payload".into())
}
pub fn parse(bytes:&[u8])->Result<Signature,String>{
    let [version,np,po,ns,so,flags]=read::<6>(bytes)?;
    let v11=match version{1=>false,2=>true,_=>return Err("unsupported RTS0 version".into())};
    if np as usize>MAX_PARAMS||ns as usize>MAX_SAMPLERS{return Err("RTS0 record budget".into());}
    let headers=slice(bytes,po,np,12)?;
    let sampler_bytes=slice(bytes,so,ns,52)?;
    let mut parameters=Vec::with_capacity(np as usize);
    let mut remaining=MAX_RANGES;
    for header in headers.chunks_exact(12){
        let [tag,visibility,offset]=read::<3>(header)?;
        if visibility>7{return Err("unknown RTS0 visibility".into());}
        let binding=match tag{
            0=>{
                let [count,at]=read::<2>(slice(bytes,offset,1,8)?)?;
                remaining=remaining.checked_sub(count as usize).ok_or("RTS0 decoded range budget")?;
                let stride=if v11{24}else{20};
                let records=slice(bytes,at,count,stride)?;
                let mut ranges=Vec::with_capacity(count as usize);
                for record in records.chunks_exact(stride){
                    let [kind,count,register,space]=read::<4>(record)?;
                    if kind>3{return Err("unknown RTS0 range kind".into());}
                    let [offset]=read::<1>(&record[stride-4..])?;
                    let flags=if v11{read::<1>(&record[16..])?[0]}else{0};
                    ranges.push(Range{kind,count,register,space,flags,offset});
                }
                Binding::Table(ranges)
            }
            1=>{
                let [register,space,words]=read::<3>(slice(bytes,offset,1,12)?)?;
                Binding::Constants{register,space,words}
            }
            2..=4=>{
                let body=slice(bytes,offset,1,if v11{12}else{8})?;
                let [register,space]=read::<2>(body)?;
                let flags=if v11{read::<1>(&body[8..])?[0]}else{0};
                Binding::Address{kind:tag,register,space,flags}
            }
            _=>return Err("unknown RTS0 parameter kind".into()),
        };
        parameters.push(Parameter{visibility,binding});
    }
    let static_samplers=sampler_bytes.chunks_exact(52).map(read::<13>).collect::<Result<Vec<_>,_>>()?;
    Ok(Signature{version,flags,parameters,static_samplers})
}
/// A finite table span is not a descriptor allocation request. Explicit
/// offsets may follow unbounded ranges; APPEND after one is indeterminate.
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct TableSpan {pub start:u32,pub count:Option<u32>}
pub fn table_spans(ranges:&[Range])->Result<Vec<TableSpan>,String>{
    let mut cursor=Some(0u32);
    let mut spans=Vec::with_capacity(ranges.len());
    for r in ranges{
        if r.count==0{return Err("empty descriptor range".into());}
        let start=if r.offset==u32::MAX{cursor.ok_or("APPEND after unbounded range")?}else{r.offset};
        let count=(r.count!=u32::MAX).then_some(r.count);
        cursor=match count{Some(n)=>Some(start.checked_add(n).ok_or("descriptor span overflow")?),None=>None};
        if let Some(n)=count{r.register.checked_add(n-1).ok_or("register span overflow")?;}
        spans.push(TableSpan{start,count});
    }
    Ok(spans)
}
/// A logical shader register is not a Vulkan binding number. Resolve it
/// against the decoded signature first, preserving table offsets and space.
/// Stage values match D3D shader visibility (0 is all, 1..7 graphics stages).
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum RegisterClass { Srv,Uav,Cbv,Sampler }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum BindingLocation {
    Table{parameter:usize,descriptor:u32,flags:u32},
    Address{parameter:usize,flags:u32},
    Constants{parameter:usize,words:u32},
    StaticSampler{index:usize},
}
fn visible(visibility:u32,stage:u32)->bool {visibility==0||visibility==stage}
fn range_class(kind:u32)->Option<RegisterClass>{
    match kind{0=>Some(RegisterClass::Srv),1=>Some(RegisterClass::Uav),
        2=>Some(RegisterClass::Cbv),3=>Some(RegisterClass::Sampler),_=>None}
}
fn address_class(kind:u32)->Option<RegisterClass>{
    match kind{2=>Some(RegisterClass::Cbv),3=>Some(RegisterClass::Srv),
        4=>Some(RegisterClass::Uav),_=>None}
}
impl Signature {
    /// Resolve a single reflected register without materializing unbounded
    /// descriptor ranges. Ambiguous overlapping declarations fail closed.
    /// This does not assign physical SGPRs or authorize native execution.
    /// D3D12 IA permission and stage-specific root access restrictions.
    /// No semantics are inferred for local roots, stream output or bindless heaps.
    pub fn explicit_graphics_flags(&self)->bool{self.flags&!0x33f==0}
    pub fn stage_allowed(&self,stage:u32)->bool{
        let deny=match stage{0=>0,1=>2,2=>4,3=>8,4=>16,5=>32,6=>0x100,7=>0x200,_=>return false};
        self.flags&deny==0
    }
    pub fn resolve_register(&self,class:RegisterClass,space:u32,register:u32,stage:u32)
        ->Result<Option<BindingLocation>,String>{
        if stage>7{return Err("invalid shader visibility".into());}
        if !self.stage_allowed(stage){return Ok(None);}
        let mut result=None;
        let mut put=|value|->Result<(),String>{
            if result.is_some(){return Err("ambiguous root register".into());}
            result=Some(value);Ok(())
        };
        for (parameter,p) in self.parameters.iter().enumerate(){
            if !visible(p.visibility,stage){continue;}
            match &p.binding{
                Binding::Table(ranges)=>{
                    for (r,span) in ranges.iter().zip(table_spans(ranges)?){
                        if range_class(r.kind)!=Some(class)||r.space!=space||register<r.register{continue;}
                        let delta=register-r.register;
                        if span.count.is_some_and(|n|delta>=n){continue;}
                        let descriptor=span.start.checked_add(delta).ok_or("descriptor index overflow")?;
                        put(BindingLocation::Table{parameter,descriptor,flags:r.flags})?;
                    }
                },
                Binding::Address{kind,register:r,space:s,flags}
                    if address_class(*kind)==Some(class)&&*r==register&&*s==space=>
                        put(BindingLocation::Address{parameter,flags:*flags})?,
                Binding::Constants{register:r,space:s,words}
                    if class==RegisterClass::Cbv&&*r==register&&*s==space=>
                        put(BindingLocation::Constants{parameter,words:*words})?,
                _=>{}
            }
        }
        if class==RegisterClass::Sampler{
            for (index,s) in self.static_samplers.iter().enumerate(){
                if s[10]==register&&s[11]==space&&visible(s[12],stage){
                    put(BindingLocation::StaticSampler{index})?;
                }
            }
        }
        Ok(result)
    }
}
#[cfg(test)]
mod general_binding_tests {
    use super::*;
    #[test]fn general_register_resolution(){
        let mut sampler=[0;13];sampler[10]=3;sampler[11]=9;sampler[12]=5;
        let mut s=Signature{version:2,flags:0,static_samplers:vec![sampler],parameters:vec![
            Parameter{visibility:1,binding:Binding::Table(vec![
                Range{kind:0,count:4,register:10,space:2,flags:1,offset:8},
                Range{kind:1,count:u32::MAX,register:0,space:3,flags:2,offset:u32::MAX}])},
            Parameter{visibility:0,binding:Binding::Address{kind:3,register:10,space:4,flags:0}},
            Parameter{visibility:5,binding:Binding::Constants{register:7,space:2,words:8}},
        ]};
        assert_eq!(s.resolve_register(RegisterClass::Srv,2,12,1).unwrap(),Some(BindingLocation::Table{parameter:0,descriptor:10,flags:1}));
        assert_eq!(s.resolve_register(RegisterClass::Srv,2,12,5).unwrap(),None);
        assert_eq!(s.resolve_register(RegisterClass::Uav,3,200,1).unwrap(),Some(BindingLocation::Table{parameter:0,descriptor:212,flags:2}));
        assert!(s.resolve_register(RegisterClass::Uav,3,u32::MAX,1).is_err());
        assert_eq!(s.resolve_register(RegisterClass::Srv,4,10,5).unwrap(),Some(BindingLocation::Address{parameter:1,flags:0}));
        assert_eq!(s.resolve_register(RegisterClass::Cbv,2,7,5).unwrap(),Some(BindingLocation::Constants{parameter:2,words:8}));
        assert_eq!(s.resolve_register(RegisterClass::Sampler,9,3,5).unwrap(),Some(BindingLocation::StaticSampler{index:0}));
        assert_eq!(s.resolve_register(RegisterClass::Sampler,9,3,1).unwrap(),None);
        s.parameters.push(Parameter{visibility:0,binding:Binding::Address{kind:3,register:12,space:2,flags:0}});
        assert!(s.resolve_register(RegisterClass::Srv,2,12,1).is_err());
        assert!(s.resolve_register(RegisterClass::Srv,2,12,8).is_err());
    }
}

/// Descriptor type and D3D register class are distinct from the physical
/// Vulkan set/binding. The translator supplies both coordinates explicitly;
/// the root signature resolves only the logical register to its source.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum DescriptorKind {
    ConstantBuffer, ReadBuffer, WriteBuffer, SampledImage, StorageImage, Sampler,
}
impl DescriptorKind {
    fn class(self)->RegisterClass {
        match self {
            Self::ConstantBuffer=>RegisterClass::Cbv,
            Self::ReadBuffer|Self::SampledImage=>RegisterClass::Srv,
            Self::WriteBuffer|Self::StorageImage=>RegisterClass::Uav,
            Self::Sampler=>RegisterClass::Sampler,
        }
    }
    fn accepts(self,source:BindingLocation)->bool {
        match source {
            BindingLocation::Table{..}=>true,
            BindingLocation::Address{..}=>matches!(self,Self::ConstantBuffer|Self::ReadBuffer|Self::WriteBuffer),
            BindingLocation::StaticSampler{..}=>self==Self::Sampler,
            // Root constants require an explicit push-constant/inline ABI.
            BindingLocation::Constants{..}=>false,
        }
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct DescriptorUse {
    pub stage:u32, pub kind:DescriptorKind,
    pub space:u32, pub register:u32, pub set:u32, pub binding:u32,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct DescriptorBinding {
    pub set:u32, pub binding:u32, pub kind:DescriptorKind,
    pub array_element:u32,
    pub space:u32, pub register:u32, pub source:BindingLocation,
    /// Bit N corresponds to D3D shader visibility N. Bit zero is compute.
    pub stages:u32,
}
/// Canonical cross-stage layout plan. This deliberately does not infer a
/// descriptor-table byte stride, array extent, resource lifetime or driver
/// feature. Those contracts are enforced by the subsequent native materializer.
pub fn descriptor_plan(signature:&Signature,uses:&[DescriptorUse])->Result<Vec<DescriptorBinding>,String>{
    let counted:Vec<_>=uses.iter().copied().map(|u|(u,1)).collect();
    descriptor_array_plan(signature,&counted)
}
/// A runtime-sized SPIR-V descriptor array can use a fixed Vulkan layout
/// only when its original root signature supplies a unique finite extent.
/// An unbounded D3D range is NOT assigned a guessed capacity.
pub fn runtime_descriptor_extent(signature:&Signature,u:DescriptorUse)->Result<u32,String>{
    if u.stage>7||!signature.stage_allowed(u.stage){return Err("runtime descriptor stage denied".into());}
    let mut result=None;
    for p in &signature.parameters{
        if !visible(p.visibility,u.stage){continue;}
        let Binding::Table(ranges)=&p.binding else{continue;};
        for r in ranges{
            if range_class(r.kind)!=Some(u.kind.class())||r.space!=u.space||u.register<r.register{continue;}
            let delta=u.register-r.register;
            if r.count!=u32::MAX&&delta>=r.count{continue;}
            if result.is_some(){return Err("ambiguous runtime descriptor range".into());}
            if r.count==u32::MAX{return Err("unbounded root range requires actual heap capacity ABI".into());}
            // A shader starting at the middle of a range sees the remainder.
            result=Some(r.count-delta);
        }
    }
    let count=result.ok_or("runtime descriptor has no finite root table range")?;
    if count==0||count>128{return Err("runtime descriptor exceeds current snapshot budget".into());}
    if !matches!(signature.resolve_register(u.kind.class(),u.space,u.register,u.stage)?,
        Some(BindingLocation::Table{..})){return Err("runtime descriptor source is not a table".into());}
    Ok(count)
}
/// Expand finite reflected descriptor arrays into exact logical table slots.
/// The physical coordinate remains unchanged; only the array element varies.
/// All stages sharing a physical binding must declare the same extent.
pub fn descriptor_array_plan(signature:&Signature,uses:&[(DescriptorUse,u32)])->Result<Vec<DescriptorBinding>,String>{
    descriptor_array_plan_impl(signature,uses,false)
}
/// Graphics caller must independently verify each constant's packed shader
/// uniform layout. Ordinary compute and legacy callers retain their contract.
pub(crate) fn graphics_descriptor_array_plan(signature:&Signature,uses:&[(DescriptorUse,u32)])->Result<Vec<DescriptorBinding>,String>{
    if uses.iter().any(|(u,_)|!matches!(u.stage,1|5)){return Err("invalid graphics descriptor stage".into());}
    descriptor_array_plan_impl(signature,uses,true)
}
fn descriptor_array_plan_impl(signature:&Signature,uses:&[(DescriptorUse,u32)],constants:bool)->Result<Vec<DescriptorBinding>,String>{
    use std::collections::BTreeMap;
    if !signature.explicit_graphics_flags()||(uses.first().is_some_and(|(u,_)|u.stage==0)&&signature.flags!=0){
        return Err("descriptor plan requires explicit root flag semantics".into());
    }
    retained_root_cost(signature)?;
    if uses.len()>128{return Err("descriptor use budget".into());}
    let mut result=BTreeMap::<(u32,u32,u32),DescriptorBinding>::new();
    let mut logical=std::collections::BTreeSet::new();
    let mut extents=BTreeMap::new();
    let mut expanded=0u32;
    for &(u,declared_count) in uses{
        let count=if declared_count==0{runtime_descriptor_extent(signature,u)?}else{declared_count};
        expanded=expanded.checked_add(count).filter(|n|*n<=256).ok_or("descriptor element budget")?;
        if count==0||count>128{return Err("invalid descriptor array extent".into());}
        if extents.insert((u.set,u.binding),count).is_some_and(|old|old!=count){return Err("descriptor array extent mismatch across stages".into());}
        if u.stage>7||u.set>=32{return Err("descriptor stage or set limit".into());}
        // Compute and graphics are separate pipeline bind points.
        if (u.stage==0)!=(uses[0].0.stage==0){return Err("mixed compute and graphics stages".into());}
        let class=match u.kind.class(){RegisterClass::Cbv=>0,RegisterClass::Srv=>1,RegisterClass::Uav=>2,RegisterClass::Sampler=>3};
        let mut first_slot=None;
        for element in 0..count{
        let register=u.register.checked_add(element).ok_or("descriptor register overflow")?;
        if !logical.insert((u.stage,class,u.space,register)){
            return Err("duplicate logical descriptor use in stage".into());
        }
        let source=signature.resolve_register(u.kind.class(),u.space,register,u.stage)?
            .ok_or("missing or invisible root descriptor")?;
        let inline=constants&&count==1&&u.kind==DescriptorKind::ConstantBuffer&&
            matches!(source,BindingLocation::Constants{words:1..=64,..});
        if !u.kind.accepts(source)&&!inline{return Err("root descriptor kind/source mismatch".into());}
        if count>1{
            let BindingLocation::Table{parameter,descriptor,flags}=source else{return Err("descriptor array requires table source".into());};
            if let Some((p,d,f))=first_slot{
                if p!=parameter||f!=flags||d!=descriptor.checked_sub(element).ok_or("descriptor array slot underflow")?{return Err("descriptor array is not contiguous".into());}
            }else{first_slot=Some((parameter,descriptor,flags));}
        }
        let bit=1u32<<u.stage;
        let binding=DescriptorBinding{set:u.set,binding:u.binding,kind:u.kind,array_element:element,
            space:u.space,register,source,stages:bit};
        match result.entry((u.set,u.binding,element)){
            std::collections::btree_map::Entry::Vacant(e)=>{e.insert(binding);},
            std::collections::btree_map::Entry::Occupied(mut e)=>{
                let old=e.get_mut();
                if old.kind!=binding.kind||old.space!=binding.space||old.register!=binding.register||
                    old.source!=binding.source||old.stages&bit!=0{
                    return Err("incompatible native descriptor coordinate alias".into());
                }
                old.stages|=bit;
            },
        }
    }
    }
    if result.len()>128{return Err("descriptor snapshot element budget".into());}
    Ok(result.into_values().collect())
}
#[cfg(test)]
mod descriptor_plan_tests {
    use super::*;
    fn signature()->Signature{
        let mut sampler=[0;13];sampler[10]=6;sampler[11]=2;sampler[12]=5;
        Signature{version:2,flags:0,static_samplers:vec![sampler],parameters:vec![
            Parameter{visibility:0,binding:Binding::Address{kind:3,register:0,space:2,flags:0}},
            Parameter{visibility:1,binding:Binding::Address{kind:2,register:0,space:2,flags:0}},
            Parameter{visibility:5,binding:Binding::Table(vec![
                Range{kind:0,count:4,register:1,space:2,flags:0,offset:8},
                Range{kind:1,count:4,register:1,space:2,flags:0,offset:u32::MAX}])},
            Parameter{visibility:5,binding:Binding::Table(vec![
                Range{kind:3,count:4,register:8,space:2,flags:0,offset:2}])},
            Parameter{visibility:0,binding:Binding::Constants{register:7,space:2,words:4}},
        ]}
    }
    fn use_at(stage:u32,kind:DescriptorKind,register:u32,binding:u32)->DescriptorUse{
        DescriptorUse{stage,kind,space:2,register,set:2,binding}
    }
    #[test]fn mixed_descriptor_classes_and_shared_stages(){
        use DescriptorKind::*;
        let s=signature();
        let uses=[
            use_at(5,ReadBuffer,0,20),use_at(1,ReadBuffer,0,20),
            use_at(1,ConstantBuffer,0,10),use_at(5,SampledImage,2,30),
            use_at(5,StorageImage,2,40),use_at(5,Sampler,6,50),
            use_at(5,Sampler,9,60),use_at(5,WriteBuffer,3,70),
        ];
        let p=descriptor_plan(&s,&uses).unwrap();
        assert_eq!(p.iter().map(|b|b.binding).collect::<Vec<_>>(),[10,20,30,40,50,60,70]);
        assert_eq!(p[1].stages,(1<<1)|(1<<5));
        assert_eq!(p[0].source,BindingLocation::Address{parameter:1,flags:0});
        assert_eq!(p[2].source,BindingLocation::Table{parameter:2,descriptor:9,flags:0});
        assert_eq!(p[3].source,BindingLocation::Table{parameter:2,descriptor:13,flags:0});
        assert_eq!(p[4].source,BindingLocation::StaticSampler{index:0});
        assert_eq!(p[5].source,BindingLocation::Table{parameter:3,descriptor:3,flags:0});
        assert_eq!(p[6].source,BindingLocation::Table{parameter:2,descriptor:14,flags:0});
        let mut reversed=uses;reversed.reverse();
        assert_eq!(p,descriptor_plan(&s,&reversed).unwrap());
    }
    #[test]fn fixed_array_plan_maps_exact_slots(){
        use DescriptorKind::*;
        let mut s=signature();
        let u=use_at(5,SampledImage,1,30);
        let p=descriptor_array_plan(&s,&[(u,4)]).unwrap();
        assert_eq!(p.iter().map(|b|(b.binding,b.array_element,b.register,b.source)).collect::<Vec<_>>(),
            (0..4).map(|i|(30,i,1+i,BindingLocation::Table{parameter:2,descriptor:8+i,flags:0})).collect::<Vec<_>>());
        assert!(descriptor_array_plan(&s,&[(u,5)]).is_err());
        assert_eq!(descriptor_array_plan(&s,&[(u,0)]).unwrap(),p);
        assert_eq!(runtime_descriptor_extent(&s,DescriptorUse{register:2,..u}).unwrap(),3);
        let mut unbounded=s.clone();
        if let Binding::Table(ranges)=&mut unbounded.parameters[2].binding{ranges[0].count=u32::MAX;ranges[1].offset=12;}
        assert!(descriptor_array_plan(&unbounded,&[(u,0)]).is_err());
        assert!(runtime_descriptor_extent(&s,DescriptorUse{register:5,..u}).is_err());
        assert!(descriptor_array_plan(&s,&[(u,2),(use_at(5,ReadBuffer,2,31),1)]).is_err());
        assert!(descriptor_array_plan(&s,&[(use_at(1,ReadBuffer,0,20),2)]).is_err());
        s.parameters[2].visibility=0;
        let v=DescriptorUse{stage:1,..u};
        assert!(descriptor_array_plan(&s,&[(u,2),(v,3)]).is_err());
        let both=descriptor_array_plan(&s,&[(u,2),(v,2)]).unwrap();
        assert!(both.iter().all(|b|b.stages==34));
    }
    #[test]fn explicit_graphics_root_flags(){
        use DescriptorKind::*;
        let mut s=signature();let vs=use_at(1,ReadBuffer,0,20);let ps=use_at(5,ReadBuffer,0,20);
        for flags in 0..=0xfffu32{
            s.flags=flags;
            let vs_ok=flags&!0x33f==0&&flags&2==0;
            let ps_ok=flags&!0x33f==0&&flags&32==0;
            assert_eq!(descriptor_plan(&s,&[vs]).is_ok(),vs_ok,"flags {flags:x}");
            assert_eq!(descriptor_plan(&s,&[ps]).is_ok(),ps_ok,"flags {flags:x}");
            assert_eq!(descriptor_plan(&s,&[vs,ps]).is_ok(),vs_ok&&ps_ok,"flags {flags:x}");
        }
    }
    #[test]fn graphics_constants_require_explicit_plan(){
        let s=signature();let u=use_at(5,DescriptorKind::ConstantBuffer,7,10);
        assert!(descriptor_plan(&s,&[u]).is_err());
        let plan=graphics_descriptor_array_plan(&s,&[(u,1)]).unwrap();
        assert_eq!(plan[0].source,BindingLocation::Constants{parameter:4,words:4});
        assert!(graphics_descriptor_array_plan(&s,&[(u,2)]).is_err());
        assert!(graphics_descriptor_array_plan(&s,&[(DescriptorUse{stage:0,..u},1)]).is_err());
        assert!(graphics_descriptor_array_plan(&s,&[(DescriptorUse{kind:DescriptorKind::ReadBuffer,..u},1)]).is_err());
    }
    #[test]fn rejects_alias_visibility_and_unsupported_source(){
        use DescriptorKind::*;
        let s=signature();
        let read=use_at(1,ReadBuffer,0,20);
        for uses in [
            vec![read,read],
            vec![read,use_at(1,ConstantBuffer,0,20)],
            vec![use_at(5,ConstantBuffer,0,10)],
            vec![use_at(1,SampledImage,0,20)],
            vec![use_at(1,ConstantBuffer,7,10)],
            vec![read,use_at(0,ReadBuffer,0,20)],
            vec![use_at(8,ReadBuffer,0,20)],
            vec![DescriptorUse{set:32,..read}],
        ]{assert!(descriptor_plan(&s,&uses).is_err());}
        assert!(descriptor_plan(&s,&[]).unwrap().is_empty());
        let mut split=s.clone();
        split.parameters[0].visibility=1;
        split.parameters.push(Parameter{visibility:5,binding:Binding::Address{kind:3,register:0,space:2,flags:0}});
        assert!(descriptor_plan(&split,&[read,use_at(5,ReadBuffer,0,20)]).is_err());
        assert_eq!(descriptor_plan(&split,&[read,use_at(5,ReadBuffer,0,21)]).unwrap().len(),2);
    }
}

/// Bounded metadata profile for root objects that have not yet been lowered
/// to a native pipeline layout. Never authorizes GPU execution.
pub(crate) fn retained_root_cost(s:&Signature)->Result<u32,String>{
    // Observed Xbox RTS0 1.1 flag combination. Preserve it as opaque
    // metadata only; no native binding or ray-tracing semantics are inferred.
    let opaque_console = s.version==2 && s.flags==0x0300_0000;
    if !opaque_console && (s.flags & !0xfff != 0 || (s.flags & 0x80 != 0 && s.flags != 0x80)){
        return Err("unsupported root flags".into());
    }
    let mut cost=0u32;
    for p in &s.parameters{
        let n=match &p.binding{
            Binding::Constants{words,..} if *words!=0=>*words,
            Binding::Address{..}=>2,
            Binding::Table(r) if !r.is_empty()=>{
                let sampler=r[0].kind==3;
                if r.iter().any(|v|(v.kind==3)!=sampler){return Err("mixed sampler/resource table".into());}
                let mut spans=table_spans(r)?;
                spans.sort_unstable_by_key(|s|s.start);
                let mut end=0u64;
                for a in spans{
                    if u64::from(a.start)<end{return Err("overlapping table spans".into());}
                    end=a.count.map(|n|u64::from(a.start)+u64::from(n)).unwrap_or(u64::MAX);
                }
                1
            },
            _=>return Err("empty root parameter".into()),
        };
        cost=cost.checked_add(n).filter(|v|*v<=64).ok_or("root DWORD limit")?;
    }
    if s.static_samplers.iter().any(|v|v[12]>7){return Err("static sampler visibility".into());}
    Ok(cost)
}

#[cfg(test)]
mod retained_tests{
    use super::*;
    #[test]fn local_root_metadata_is_not_inline_execution(){
        let mut s=Signature{version:1,flags:0x80,parameters:vec![Parameter{visibility:0,binding:Binding::Constants{register:0,space:0,words:1}}],static_samplers:vec![]};
        assert_eq!(retained_root_cost(&s).unwrap(),1);
        assert!(inline_compute_layout(&s).is_err());
        s.flags=0x81;assert!(retained_root_cost(&s).is_err());
        s.flags=0x80;s.parameters[0].binding=Binding::Constants{register:0,space:0,words:65};
        assert!(retained_root_cost(&s).is_err());
        s.parameters.clear();assert_eq!(retained_root_cost(&s).unwrap(),0);
    }
    #[test]fn observed_console_flags_are_metadata_only(){
        let mut s=Signature{version:2,flags:0x0300_0000,parameters:vec![
            Parameter{visibility:0,binding:Binding::Constants{register:0,space:0,words:1}},
            Parameter{visibility:0,binding:Binding::Constants{register:1,space:0,words:2}},
            Parameter{visibility:0,binding:Binding::Constants{register:2,space:0,words:3}},
        ],static_samplers:vec![]};
        assert_eq!(retained_root_cost(&s).unwrap(),6);
        assert!(inline_compute_layout_profile(&s,false).is_err());
        assert!(inline_compute_layout_profile(&s,true).is_err());
        s.version=1;assert!(retained_root_cost(&s).is_err());
        s.version=2;
        for flags in [0x0100_0000,0x0200_0000,0x0400_0000,0x0300_0080]{
            s.flags=flags;assert!(retained_root_cost(&s).is_err());
        }
        s.flags=0x0300_0000;
        s.parameters[0].binding=Binding::Constants{register:0,space:0,words:65};
        assert!(retained_root_cost(&s).is_err());
    }
    #[test]fn table_profile_bounds(){
        let mut s=Signature{version:2,flags:0,parameters:vec![Parameter{visibility:0,binding:Binding::Table(vec![
            Range{kind:0,count:8,register:0,space:0,flags:0,offset:0},
            Range{kind:1,count:4,register:0,space:0,flags:0,offset:8}])}],static_samplers:vec![]};
        assert_eq!(retained_root_cost(&s).unwrap(),1);
        let Binding::Table(r)=&mut s.parameters[0].binding else{unreachable!()};r[1].offset=7;
        assert!(retained_root_cost(&s).is_err());
    }
}

/// Register-resident compute arguments, starting after the four driver
/// SGPRs. Reject any ABI that needs spill memory or descriptor-table backing.
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct InlineComputeLayout{pub parameters:Vec<(u32,u32,u32)>,pub user_sgprs:u32}
pub fn inline_compute_layout(signature:&Signature)->Result<InlineComputeLayout,String>{
    inline_compute_layout_profile(signature,false)
}
/// The first table profile is intentionally restricted to one finite UAV
/// range containing one raw buffer view. Metadata does not authorize other
/// descriptor encodings or table extents.
pub fn inline_compute_layout_profile(signature:&Signature,allow_table:bool)->Result<InlineComputeLayout,String>{
    if signature.flags!=0||!signature.static_samplers.is_empty()||signature.parameters.is_empty(){
        return Err("unsupported inline compute signature flags/samplers".into());
    }
    let mut at=4u32;let mut parameters=Vec::new();let mut has_table=false;
    for p in &signature.parameters{
        if p.visibility!=0{return Err("non-compute visibility".into());}
        let (kind,n)=match &p.binding{
            Binding::Constants{words,..} if *words>0=>(1,*words),
            Binding::Address{kind,flags:0,..} if (2..=4).contains(kind)=>(*kind,2),
            Binding::Table(r) if allow_table&&!has_table&&r.len()==1&&r[0].kind==1&&r[0].count==1&&
                r[0].flags==0&&(r[0].offset==0||r[0].offset==u32::MAX)=>{
                    has_table=true;(0,1)
                },
            _=>return Err("descriptor table, flags or spill ABI unsupported".into()),
        };
        let end=at.checked_add(n).filter(|&v|v<=31).ok_or("inline compute SGPR overflow")?;
        parameters.push((kind,at,n));at=end;
    }
    Ok(InlineComputeLayout{parameters,user_sgprs:at})
}
#[cfg(test)]
mod tests{
    use super::*;
    fn bytes(w:&[u32])->Vec<u8>{w.iter().flat_map(|x|x.to_le_bytes()).collect()}
    #[test]fn v10_constants_and_address(){
        let b=bytes(&[1,2,24,0,0,0,1,5,48,4,0,60,3,2,4,9,1]);
        let s=parse(&b).unwrap();
        assert_eq!(s.parameters[0].binding,Binding::Constants{register:3,space:2,words:4});
        assert_eq!(s.parameters[1].binding,Binding::Address{kind:4,register:9,space:1,flags:0});
        for n in 0..b.len(){assert!(parse(&b[..n]).is_err());}
        let mut bad=b.clone();bad[32]=23;assert!(parse(&bad).is_err());
    }
    #[test]fn v11_table_flags_and_append(){
        let b=bytes(&[2,1,24,0,0,0x400,0,0,36,2,44,0,4,2,1,3,0,1,6,8,2,2,u32::MAX]);
        let s=parse(&b).unwrap();
        assert_eq!(s.flags,0x400);
        let Binding::Table(r)=&s.parameters[0].binding else{panic!()};
        assert_eq!(r[0].flags,3);assert_eq!(r[1].space,2);
        assert_eq!(table_spans(r).unwrap(),vec![TableSpan{start:0,count:Some(4)},TableSpan{start:4,count:Some(6)}]);
        let mut r=r.clone();r[0].count=u32::MAX;assert!(table_spans(&r).is_err());
        r[1].offset=20;assert_eq!(table_spans(&r).unwrap()[0].count,None);
        r[1].offset=u32::MAX-1;assert!(table_spans(&r).is_err());
        let mut bad=b.clone();bad[36..40].copy_from_slice(&u32::MAX.to_le_bytes());assert!(parse(&bad).is_err());
    }
    #[test]fn inline_compute_layout_order_and_spill(){
        let mut s=Signature{version:1,flags:0,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Constants{register:0,space:0,words:2}},
            Parameter{visibility:0,binding:Binding::Address{kind:4,register:0,space:0,flags:0}},
            Parameter{visibility:0,binding:Binding::Address{kind:4,register:1,space:0,flags:0}},
        ]};
        assert_eq!(inline_compute_layout(&s).unwrap(),InlineComputeLayout{parameters:vec![(1,4,2),(4,6,2),(4,8,2)],user_sgprs:10});
        s.parameters[0].binding=Binding::Constants{register:0,space:0,words:24};
        assert!(inline_compute_layout(&s).is_err());
    }
    #[test]fn inline_single_uav_table(){
        let mut s=Signature{version:1,flags:0,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![Range{kind:1,count:1,register:0,space:0,flags:0,offset:0}])},
            Parameter{visibility:0,binding:Binding::Constants{register:0,space:0,words:1}},
        ]};
        assert!(inline_compute_layout(&s).is_err());
        assert_eq!(inline_compute_layout_profile(&s,true).unwrap(),InlineComputeLayout{parameters:vec![(0,4,1),(1,5,1)],user_sgprs:6});
        s.parameters.push(s.parameters[0].clone());assert!(inline_compute_layout_profile(&s,true).is_err());s.parameters.pop();
        let Binding::Table(r)=&mut s.parameters[0].binding else{panic!()};r[0].count=2;
        assert!(inline_compute_layout_profile(&s,true).is_err());
    }
    #[test]fn static_sampler_raw_words(){
        let mut w=vec![2,0,0,1,24,7];w.extend(0..13);
        assert_eq!(parse(&bytes(&w)).unwrap().static_samplers[0][12],12);
        w.pop();assert!(parse(&bytes(&w)).is_err());
    }
}

/// CPU-side command-list root constant state. Root constants are values,
/// never descriptor addresses. Snapshots own their words and can outlive
/// subsequent writes. GPU upload/retirement is a separate responsibility.
#[derive(Clone,Debug,Default)]
pub struct RootConstantState {
    signature:Option<Signature>,
    words:std::collections::BTreeMap<usize,Vec<Option<u32>>>,
}
impl RootConstantState {
    pub fn reset(&mut self){*self=Self::default();}
    /// A compatible (identical decoded) root signature retains values.
    /// A different signature invalidates every previous root argument.
    pub fn bind(&mut self,signature:&Signature)->Result<(),String>{
        retained_root_cost(signature)?;
        if signature.parameters.iter().any(|p|p.visibility!=0){
            return Err("unsupported compute root visibility".into());
        }
        if self.signature.as_ref()==Some(signature){return Ok(());}
        let mut words=std::collections::BTreeMap::new();
        for (index,p) in signature.parameters.iter().enumerate(){
            if let Binding::Constants{words:n,..}=&p.binding{
                if !(1..=64).contains(n){return Err("invalid root constant extent".into());}
                words.insert(index,vec![None;*n as usize]);
            }
        }
        self.signature=Some(signature.clone());self.words=words;Ok(())
    }
    /// Validate the complete update before modifying any word.
    pub fn write(&mut self,parameter:usize,offset:u32,values:&[u32])->Result<(),String>{
        let target=self.words.get_mut(&parameter).ok_or("not a bound root constant parameter")?;
        if values.is_empty(){return Err("empty root constant write".into());}
        let start=offset as usize;
        let end=start.checked_add(values.len()).filter(|&end|end<=target.len()).ok_or("root constant write extent")?;
        for (slot,value) in target[start..end].iter_mut().zip(values){*slot=Some(*value);}
        Ok(())
    }
    /// Missing words are not silently zero-filled. Caller selects only
    /// the root parameters actually consumed by the shader.
    pub fn snapshot(&self,parameter:usize)->Result<Vec<u32>,String>{
        self.words.get(&parameter).ok_or("not a bound root constant parameter")?
            .iter().copied().collect::<Option<Vec<_>>>().ok_or_else(||"uninitialized root constants".into())
    }
    pub fn compatible(&self,signature:&Signature)->bool{self.signature.as_ref()==Some(signature)}
}
#[cfg(test)]
mod root_constant_state_tests{
    use super::*;
    fn signature(words:u32)->Signature{
        Signature{version:2,flags:0,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![Range{kind:1,count:1,register:5,space:1,flags:1,offset:u32::MAX}])},
            Parameter{visibility:0,binding:Binding::Constants{register:7,space:0,words}},
        ]}
    }
    #[test]fn root_constant_partial_write_and_snapshot(){
        let sig=signature(3);let mut s=RootConstantState::default();
        assert!(s.write(1,0,&[1]).is_err());s.bind(&sig).unwrap();
        assert!(s.write(0,0,&[1]).is_err());s.write(1,1,&[22,33]).unwrap();
        assert!(s.snapshot(1).is_err());s.write(1,0,&[11]).unwrap();
        let old=s.snapshot(1).unwrap();assert_eq!(old,[11,22,33]);
        assert!(s.write(1,2,&[44,55]).is_err());assert!(s.write(1,u32::MAX,&[1]).is_err());
        assert!(s.write(1,0,&[]).is_err());assert_eq!(s.snapshot(1).unwrap(),old);
        s.bind(&sig).unwrap();s.write(1,1,&[99]).unwrap();
        assert_eq!(s.snapshot(1).unwrap(),[11,99,33]);assert_eq!(old,[11,22,33]);
        s.bind(&signature(2)).unwrap();assert!(!s.compatible(&sig));assert!(s.snapshot(1).is_err());
        s.reset();assert!(s.write(1,0,&[1]).is_err());
    }
    #[test]fn root_constant_failed_bind_is_transactional(){
        let sig=signature(1);let mut s=RootConstantState::default();s.bind(&sig).unwrap();
        s.write(1,0,&[42]).unwrap();
        assert!(s.bind(&signature(65)).is_err());assert!(s.compatible(&sig));
        assert_eq!(s.snapshot(1).unwrap(),[42]);
    }
}

/// Fixed-size wire profile for the metadata-only compute root path. Each
/// parameter has its own count; non-constant parameters have zero. The
/// total root cost bounds the flattened storage to 64 DWORDs.
pub(crate) fn retail_constant_profile(signature:&Signature)->Result<[u32;64],String>{
    retained_root_cost(signature)?;
    if signature.parameters.len()>64{return Err("root parameter limit".into());}
    let mut profile=[0u32;64];
    for (i,p) in signature.parameters.iter().enumerate(){
        if let Binding::Constants{words,..}=&p.binding{
            if p.visibility==0{profile[i]=*words;}
        }
    }
    Ok(profile)
}
#[cfg(test)]
mod retail_constant_profile_tests{
    use super::*;
    #[test]fn profile_preserves_parameter_indices(){
        let sig=Signature{version:2,flags:0,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![Range{kind:1,count:1,register:5,space:1,flags:1,offset:u32::MAX}])},
            Parameter{visibility:0,binding:Binding::Constants{register:7,space:0,words:3}},
            Parameter{visibility:0,binding:Binding::Constants{register:8,space:0,words:2}},
        ]};
        let profile=retail_constant_profile(&sig).unwrap();
        assert_eq!(&profile[..4],&[0,3,2,0]);
        let mut bad=sig.clone();bad.parameters[1].binding=Binding::Constants{register:7,space:0,words:64};
        assert!(retail_constant_profile(&bad).is_err());
    }
}

/// Compiler ABI word coordinates, NOT original SGPR numbers. The producer
/// must independently establish the mapping from original shader metadata
/// and exact translated module accesses before using this plan.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) enum GraphicsWordSource{
    Constant{parameter:usize,word:u32},
    TableWord{parameter:usize,descriptor:u32,word:u32},
    AddressWord{parameter:usize,word:u32},
    /// The relocated low-32-bit pointer to a retained physical table.
    PhysicalTablePointer{parameter:usize},
    /// Directly indexed sampler heap, packed at its shader-visible stride.
    DirectSamplerPointer,
    /// Native arena BDA, never a guest-supplied scalar.
    ArenaBaseWord{word:u32},
    /// A separately verified runtime input, not a guest descriptor.
    RuntimeWord{slot:u32},
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct GraphicsWordMapping{
    pub destination:u32,pub stages:u32,pub source:GraphicsWordSource,
}
#[derive(Clone,Debug,Eq,PartialEq)]
pub(crate) struct GraphicsAbiPayload{pub push:[u32;32],pub tail:[u32;4]}
impl GraphicsAbiPayload{
    pub(crate) fn push_bytes(&self)->[u8;128]{
        let mut bytes=[0;128];
        for (i,w) in self.push.iter().enumerate(){bytes[4*i..4*i+4].copy_from_slice(&w.to_le_bytes());}
        bytes
    }
    pub(crate) fn tail_bytes(&self)->[u8;16]{
        let mut bytes=[0;16];
        for (i,w) in self.tail.iter().enumerate(){bytes[4*i..4*i+4].copy_from_slice(&w.to_le_bytes());}
        bytes
    }
}
#[derive(Clone,Debug,Eq,PartialEq)]
pub(crate) struct GraphicsStagePayloads{
    pub vertex:GraphicsAbiPayload,
    pub fragment:GraphicsAbiPayload,
}
/// An immutable draw argument plan. Shared push/UBO words must agree
/// between both stages; an unsupported stage-dependent value is rejected.
/// No original root flag, heap capability, pointer translation or shader
/// semantic correctness is inferred from this structural plan.
pub(crate) struct GraphicsArgumentPlan{
    signature:Signature,mappings:Vec<GraphicsWordMapping>,
}
impl GraphicsArgumentPlan{
    /// Decode a versioned, bounded argument-source record. Read masks must
    /// come from independent module qualification, NOT from the wire plan.
    /// The caller must bind this data to the exact original/translated pair.
    /// No guest address or scalar value is supplied by the mapping.
    pub(crate) fn decode(signature:&Signature,vertex_reads:u64,fragment_reads:u64,data:&[u8])->Result<Self,String>{
        if data.len()<16||&data[..8]!=b"WHGABI1\0"{return Err("invalid graphics argument envelope".into());}
        let at=|i:usize|u32::from_le_bytes(data[i..i+4].try_into().unwrap());
        let count=at(8) as usize;
        if count>72||at(12)!=0||data.len()!=16+24*count{return Err("graphics argument wire extent".into());}
        let mut mappings=Vec::with_capacity(count);
        for i in 0..count{
            let p=16+24*i;
            let [destination,stages,kind,a,b,c]=std::array::from_fn(|j|at(p+4*j));
            let source=match kind{
                1 if c==0=>GraphicsWordSource::Constant{parameter:a as usize,word:b},
                2=>GraphicsWordSource::TableWord{parameter:a as usize,descriptor:b,word:c},
                3 if c==0=>GraphicsWordSource::AddressWord{parameter:a as usize,word:b},
                4 if b==0&&c==0=>GraphicsWordSource::PhysicalTablePointer{parameter:a as usize},
                5 if a==0&&b==0&&c==0=>GraphicsWordSource::DirectSamplerPointer,
                6 if b==0&&c==0=>GraphicsWordSource::ArenaBaseWord{word:a},
                7 if b==0&&c==0=>GraphicsWordSource::RuntimeWord{slot:a},
                _=>return Err("unknown graphics argument source or reserved field".into()),
            };
            mappings.push(GraphicsWordMapping{destination,stages,source});
        }
        Self::new(signature,vertex_reads,fragment_reads,&mappings)
    }
    pub(crate) fn new(signature:&Signature,vertex_reads:u64,fragment_reads:u64,
        mappings:&[GraphicsWordMapping])->Result<Self,String>{
        retained_root_cost(signature)?;
        if (vertex_reads|fragment_reads)>>36!=0||mappings.len()>72{
            return Err("graphics argument word budget".into());
        }
        let mut covered=[0u64;2];
        for m in mappings{
            if m.destination>=36||m.stages==0||m.stages&!34!=0{return Err("graphics argument coordinate".into());}
            let check=|stage:u32|->Result<(),String>{
                if !signature.stage_allowed(stage){return Err("graphics root stage denied".into());}
                let parameter=match m.source{
                    GraphicsWordSource::Constant{parameter,..}|GraphicsWordSource::TableWord{parameter,..}|
                    GraphicsWordSource::AddressWord{parameter,..}|
                    GraphicsWordSource::PhysicalTablePointer{parameter}=>parameter,
                    GraphicsWordSource::DirectSamplerPointer=>{
                        if signature.flags&0x800==0||m.destination>=32{return Err("direct sampler pointer contract".into());}
                        return Ok(());
                    },
                    GraphicsWordSource::ArenaBaseWord{word}=>{
                        if word>=2||m.destination!=32+word{return Err("native arena tail contract".into());}
                        return Ok(());
                    },
                    GraphicsWordSource::RuntimeWord{slot}=>{
                        if slot>=64{return Err("graphics runtime word index".into());}return Ok(());
                    },
                };
                let p=signature.parameters.get(parameter).ok_or("graphics root parameter index")?;
                if !visible(p.visibility,stage){return Err("graphics argument visibility".into());}
                match (m.source,&p.binding){
                    (GraphicsWordSource::Constant{word,..},Binding::Constants{words,..}) if word<*words=>{},
                    (GraphicsWordSource::AddressWord{word,..},Binding::Address{..}) if word<2=>{},
                    (GraphicsWordSource::PhysicalTablePointer{..},Binding::Table(ranges))
                        if m.destination<32&&!ranges.is_empty()&&ranges.iter().all(|r|r.kind!=3)=>{},
                    (GraphicsWordSource::TableWord{descriptor,word,..},Binding::Table(ranges))=>{
                        let spans=table_spans(ranges)?;
                        let mut matches=0;
                        for (r,span) in ranges.iter().zip(spans){
                            if descriptor>=span.start&&span.count.is_none_or(|n|descriptor-span.start<n){
                                // Native raw resource records contain eight DWORDs;
                                // CBV and sampler records expose only four here.
                                let extent=if matches!(r.kind,2|3){4}else{8};
                                if word>=extent{return Err("graphics table word extent".into());}
                                matches+=1;
                            }
                        }
                        if matches!=1{return Err("graphics table slot unresolved".into());}
                    },
                    _=>return Err("graphics argument source mismatch".into()),
                }
                Ok(())
            };
            for (i,stage,reads) in [(0,1,vertex_reads),(1,5,fragment_reads)]{
                if m.stages&(1<<stage)==0{continue;}
                let bit=1u64<<m.destination;
                if reads&bit==0||covered[i]&bit!=0{return Err("graphics argument read coverage".into());}
                check(stage)?;covered[i]|=bit;
            }
        }
        if covered!=[vertex_reads,fragment_reads]{return Err("unmapped graphics argument read".into());}
        Ok(Self{signature:signature.clone(),mappings:mappings.to_vec()})
    }
    /// Independently derive coverage from the exact pre-split translated
    /// modules. The mapping remains a host-reviewed semantic description,
    /// not a source of read masks. Conservative reads must also be covered.
    pub(crate) fn decode_reflected(signature:&Signature,vs:&[u32],ps:&[u32],data:&[u8])->Result<Self,String>{
        let v=crate::shader_reflection::graphics_argument_reads(vs,0)?;
        let p=crate::shader_reflection::graphics_argument_reads(ps,4)?;
        Self::decode(signature,v.mask,p.mask,data)
    }
    /// Generate a candidate for the original single-table graphics ABI.
    /// FSSM resource records accepted by GraphicsPairBindings identify the
    /// table base at s8, inline parameter 1 at s9, and the optional class-6
    /// sampler base at s11. Tail 32/33 belongs to the pinned translator.
    /// Every read must resolve; no fallback to zero or root-order guessing.
    /// This is structural qualification, not permission to issue a draw.
    pub(crate) fn from_pair_metadata(signature:&Signature,pair:&crate::containers::GraphicsPairBindings,
        vertex_reads:u64,fragment_reads:u64)->Result<Self,String>{
        let requirements=pair.source_requirements(signature)?;
        pair.logical_slots(signature)?;
        let mut mappings=Vec::new();
        for (stage,reads) in [(1,vertex_reads),(5,fragment_reads)]{
            if reads>>36!=0{return Err("graphics metadata read extent".into());}
            let tables:std::collections::BTreeSet<_>=requirements.iter().filter(|r|r.stage==stage)
                .filter_map(|r|match r.location{Some(BindingLocation::Table{parameter,..})=>Some(parameter),_=>None}).collect();
            for destination in 0..36{
                if reads&(1u64<<destination)==0{continue;}
                let source=match destination{
                    8 if tables.len()==1=>GraphicsWordSource::PhysicalTablePointer{parameter:*tables.iter().next().unwrap()},
                    9|10 if pair.stage_inline(stage).is_some_and(|(_,n)|destination-9<n)=>{
                        let (parameter,_)=pair.stage_inline(stage).unwrap();
                        GraphicsWordSource::Constant{parameter,word:destination-9}
                    },
                    d if pair.sampler_word()==Some(d)&&signature.flags&0x800!=0=>GraphicsWordSource::DirectSamplerPointer,
                    32|33=>GraphicsWordSource::ArenaBaseWord{word:destination-32},
                    _=>return Err(format!("unresolved graphics metadata argument stage={stage} destination={destination}")),
                };
                mappings.push(GraphicsWordMapping{destination,stages:1<<stage,source});
            }
        }
        let plan=Self::new(signature,vertex_reads,fragment_reads,&mappings)?;
        plan.validate_pair_sources(signature,pair)?;
        Ok(plan)
    }
    /// Cross-check each declared source against consumed original-stage
    /// metadata, not merely a root range that happens to contain it.
    /// This does not establish destination SGPR semantics or sampler indices.
    pub(crate) fn validate_pair_sources(&self,signature:&Signature,
        pair:&crate::containers::GraphicsPairBindings)->Result<(),String>{
        if self.signature!=*signature{return Err("graphics argument signature mismatch".into());}
        let required=pair.source_requirements(signature)?;
        // The current physical materializer only supports fully resolved
        // table sources. Unmapped original resources must not disappear.
        pair.logical_slots(signature)?;
        for m in &self.mappings{
            for stage in [1,5]{
                if m.stages&(1<<stage)==0{continue;}
                let valid=match m.source{
                    GraphicsWordSource::Constant{parameter,word}=>
                        pair.stage_inline(stage).is_some_and(|(p,n)|p==parameter&&word<n),
                    GraphicsWordSource::PhysicalTablePointer{parameter}=>
                        required.iter().any(|r|r.stage==stage&&matches!(r.location,
                            Some(BindingLocation::Table{parameter:p,..}) if p==parameter)),
                    GraphicsWordSource::TableWord{parameter,descriptor,word}=>
                        required.iter().any(|r|r.stage==stage&&matches!(r.location,
                            Some(BindingLocation::Table{parameter:p,descriptor:d,..}) if p==parameter&&d==descriptor)&&
                            word<if r.resource.class==2{4}else{8}),
                    GraphicsWordSource::ArenaBaseWord{..}=>true,
                    // Exact original sampler base metadata plus root
                    // permission; execution still requires index/stride proof.
                    GraphicsWordSource::DirectSamplerPointer=>pair.sampler_word()==Some(m.destination)&&signature.flags&0x800!=0,
                    GraphicsWordSource::AddressWord{..}|GraphicsWordSource::RuntimeWord{..}=>false,
                };
                if !valid{return Err(format!("unverified graphics argument source stage={stage} destination={}",m.destination));}
            }
        }
        Ok(())
    }
    /// Stage-specific snapshots preserve distinct register values even if
    /// the compiler uses identical destination coordinates in both stages.
    /// The caller must bind the corresponding distinct shader ABI layouts.
    pub(crate) fn snapshot_stages(&self,signature:&Signature,
        mut resolve:impl FnMut(u32,GraphicsWordSource)->Option<u32>)->Result<GraphicsStagePayloads,String>{
        if self.signature!=*signature{return Err("graphics argument signature mismatch".into());}
        let mut pack=|stage:u32|->Result<GraphicsAbiPayload,String>{
            let mut words=[0;36];
            let mut cached=Vec::<(GraphicsWordSource,u32)>::new();
            for m in self.mappings.iter().filter(|m|m.stages&(1<<stage)!=0){
                let value=if let Some((_,v))=cached.iter().find(|(source,_)|*source==m.source){*v}else{
                    let v=resolve(stage,m.source).ok_or("uninitialized stage graphics argument")?;
                    cached.push((m.source,v));v
                };
                words[m.destination as usize]=value;
            }
            Ok(GraphicsAbiPayload{push:words[..32].try_into().unwrap(),tail:words[32..].try_into().unwrap()})
        };
        Ok(GraphicsStagePayloads{vertex:pack(1)?,fragment:pack(5)?})
    }
    pub(crate) fn snapshot(&self,signature:&Signature,
        mut resolve:impl FnMut(GraphicsWordSource)->Option<u32>)->Result<GraphicsAbiPayload,String>{
        if self.signature!=*signature{return Err("graphics argument signature mismatch".into());}
        let mut words=[None;36];
        let mut cached=Vec::<(GraphicsWordSource,u32)>::new();
        for m in &self.mappings{
            let value=if let Some((_,v))=cached.iter().find(|(source,_)|*source==m.source){*v}else{
                let v=resolve(m.source).ok_or("uninitialized graphics argument")?;
                cached.push((m.source,v));v
            };
            let slot=&mut words[m.destination as usize];
            if slot.is_some_and(|v|v!=value){return Err("shared graphics argument stage conflict".into());}
            *slot=Some(value);
        }
        // Only words outside the independently supplied read masks are
        // zeroed. All consumed words must have a resolved source.
        let packed=words.map(|v|v.unwrap_or(0));
        Ok(GraphicsAbiPayload{push:packed[..32].try_into().unwrap(),tail:packed[32..].try_into().unwrap()})
    }
}
#[cfg(test)]
mod graphics_argument_plan_tests{
    use super::*;
    #[test]fn graphics_arguments_are_bounded_and_immutable(){
        let sig=Signature{version:2,flags:0x801,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![
                Range{kind:0,count:1,register:2,space:1,flags:1,offset:u32::MAX},
                Range{kind:2,count:1,register:0,space:1,flags:1,offset:u32::MAX}])},
            Parameter{visibility:0,binding:Binding::Constants{register:500,space:0,words:2}},
        ]};
        let c=GraphicsWordSource::Constant{parameter:1,word:0};
        let t=GraphicsWordSource::TableWord{parameter:0,descriptor:1,word:3};
        let mappings=[GraphicsWordMapping{destination:4,stages:34,source:c},
            GraphicsWordMapping{destination:35,stages:32,source:t}];
        let plan=GraphicsArgumentPlan::new(&sig,1<<4,(1<<4)|(1u64<<35),&mappings).unwrap();
        let mut wire=b"WHGABI1\0".to_vec();
        for w in [2u32,0,4,34,1,1,0,0,35,32,2,0,1,3]{wire.extend(w.to_le_bytes());}
        let decoded=GraphicsArgumentPlan::decode(&sig,1<<4,(1<<4)|(1u64<<35),&wire).unwrap();
        assert_eq!(decoded.snapshot_stages(&sig,|stage,_|Some(stage)).unwrap(),
            plan.snapshot_stages(&sig,|stage,_|Some(stage)).unwrap());
        for len in 0..wire.len(){assert!(GraphicsArgumentPlan::decode(&sig,1<<4,(1<<4)|(1u64<<35),&wire[..len]).is_err());}
        for (offset,value) in [(12,1u32),(8,73),(24,99),(36,1),(16,36),(20,1),(28,99),(60,4)]{
            let mut bad=wire.clone();bad[offset..offset+4].copy_from_slice(&value.to_le_bytes());
            assert!(GraphicsArgumentPlan::decode(&sig,1<<4,(1<<4)|(1u64<<35),&bad).is_err());
        }
        assert!(GraphicsArgumentPlan::decode(&sig,0,(1<<4)|(1u64<<35),&wire).is_err());
        let mut value=9;
        let mut resolve=|source|Some(if source==c{value}else{7});
        let first=plan.snapshot(&sig,&mut resolve).unwrap();
        assert_eq!(first.push[4],9);assert_eq!(first.tail,[0,0,0,7]);
        assert_eq!(first.tail_bytes()[12..],7u32.to_le_bytes());
        value=11;
        let second=plan.snapshot(&sig,|source|Some(if source==c{value}else{7})).unwrap();
        assert_eq!(first.push[4],9);assert_eq!(second.push[4],11);
        assert!(plan.snapshot(&sig,|_|None).is_err());
        assert!(GraphicsArgumentPlan::new(&sig,1<<4,1<<4,&mappings).is_err());
        assert!(GraphicsArgumentPlan::new(&sig,1<<4,(1<<4)|(1u64<<35),&mappings[..1]).is_err());
        let bad=[mappings[0],GraphicsWordMapping{source:GraphicsWordSource::TableWord{
            parameter:0,descriptor:1,word:4},..mappings[1]}];
        assert!(GraphicsArgumentPlan::new(&sig,1<<4,(1<<4)|(1u64<<35),&bad).is_err());
        let alias=[GraphicsWordMapping{destination:4,stages:2,source:c},
            GraphicsWordMapping{destination:4,stages:32,source:t}];
        let p=GraphicsArgumentPlan::new(&sig,1<<4,1<<4,&alias).unwrap();
        assert!(p.snapshot(&sig,|source|Some(if source==c{1}else{2})).is_err());
        assert!(p.snapshot(&sig,|_|Some(1)).is_ok());
        let stages=p.snapshot_stages(&sig,|stage,_|Some(stage)).unwrap();
        assert_eq!(stages.vertex.push[4],1);
        assert_eq!(stages.fragment.push[4],5);
        assert_eq!(stages.vertex.push_bytes()[16..20],1u32.to_le_bytes());
        assert_eq!(stages.fragment.push_bytes()[16..20],5u32.to_le_bytes());
        assert!(p.snapshot_stages(&sig,|stage,_|(stage==1).then_some(1)).is_err());
        let stages=plan.snapshot_stages(&sig,|stage,_|Some(stage)).unwrap();
        assert_eq!(stages.vertex.tail,[0;4]);
        assert_eq!(stages.fragment.tail,[0,0,0,5]);
    }
}
