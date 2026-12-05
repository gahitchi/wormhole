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
pub(crate) fn visible(visibility:u32,stage:u32)->bool {visibility==0||visibility==stage}
pub(crate) fn range_class(kind:u32)->Option<RegisterClass>{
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
mod independent_contract_tests {
    use super::*;
    fn bytes(w:&[u32])->Vec<u8>{w.iter().flat_map(|x|x.to_le_bytes()).collect()}
    #[test]
    fn wire_versions_and_truncated_sections() {
        let v10=bytes(&[1,2,24,0,0,0,1,5,48,4,0,60,3,2,4,9,1]);
        let s=parse(&v10).unwrap();
        assert_eq!(retained_root_cost(&s).unwrap(),6);
        assert_eq!(s.resolve_register(RegisterClass::Cbv,2,3,5).unwrap(),
                   Some(BindingLocation::Constants{parameter:0,words:4}));
        assert_eq!(s.resolve_register(RegisterClass::Cbv,2,3,1).unwrap(),None);
        for n in 0..v10.len(){assert!(parse(&v10[..n]).is_err());}
        let v11=bytes(&[2,1,24,0,0,0x400,0,0,36,2,44,0,4,2,1,3,0,1,6,8,2,2,u32::MAX]);
        let s=parse(&v11).unwrap();
        assert_eq!(retained_root_cost(&s).unwrap(),1);
        assert_eq!(s.resolve_register(RegisterClass::Uav,2,9,5).unwrap(),
                   Some(BindingLocation::Table{parameter:0,descriptor:5,flags:2}));
        for n in 0..v11.len(){assert!(parse(&v11[..n]).is_err());}
    }
    #[test]
    fn logical_offsets_and_retention_are_not_execution_admission() {
        let mut s=Signature{version:2,flags:0x0300_0000,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![
                Range{kind:0,count:4,register:10,space:2,flags:0,offset:8},
                Range{kind:1,count:4,register:10,space:2,flags:0,offset:u32::MAX}])}]};
        assert_eq!(retained_root_cost(&s).unwrap(),1);
        assert!(!s.explicit_graphics_flags());
        let Binding::Table(r)=&mut s.parameters[0].binding else{unreachable!()};
        r[1].offset=9;
        assert!(retained_root_cost(&s).is_err());
        let Binding::Table(r)=&mut s.parameters[0].binding else{unreachable!()};
        r[0].count=u32::MAX;r[1].offset=u32::MAX;
        assert!(retained_root_cost(&s).is_err());
    }
    #[test]
    fn deny_and_ambiguity_stay_distinct() {
        let p=Parameter{visibility:5,binding:Binding::Address{kind:3,register:1,space:0,flags:0}};
        let mut s=Signature{version:2,flags:32,parameters:vec![p.clone(),p],static_samplers:vec![]};
        assert_eq!(s.resolve_register(RegisterClass::Srv,0,1,5).unwrap(),None);
        s.flags=0;
        assert!(s.resolve_register(RegisterClass::Srv,0,1,5).is_err());
        s.parameters.pop();
        assert_eq!(s.resolve_register(RegisterClass::Srv,0,1,5).unwrap(),
                   Some(BindingLocation::Address{parameter:0,flags:0}));
    }
}

/// Resolve a finite logical table extent without guessing physical heap capacity.
/// The backend supplies its own maximum supported snapshot size.
pub fn finite_descriptor_extent(signature:&Signature,class:RegisterClass,space:u32,register:u32,stage:u32,max_count:u32)->Result<u32,String>{
    if stage>7||!signature.stage_allowed(stage){return Err("runtime descriptor stage denied".into());}
    let mut result=None;
    for p in &signature.parameters{
        if !visible(p.visibility,stage){continue;}
        let Binding::Table(ranges)=&p.binding else{continue;};
        for r in ranges{
            if range_class(r.kind)!=Some(class)||r.space!=space||register<r.register{continue;}
            let delta=register-r.register;
            if r.count!=u32::MAX&&delta>=r.count{continue;}
            if result.is_some(){return Err("ambiguous runtime descriptor range".into());}
            if r.count==u32::MAX{return Err("unbounded root range requires actual heap capacity ABI".into());}
            // A shader starting at the middle of a range sees the remainder.
            result=Some(r.count-delta);
        }
    }
    let count=result.ok_or("runtime descriptor has no finite root table range")?;
    if count==0||count>max_count{return Err("runtime descriptor exceeds current snapshot budget".into());}
    if !matches!(signature.resolve_register(class,space,register,stage)?,
        Some(BindingLocation::Table{..})){return Err("runtime descriptor source is not a table".into());}
    Ok(count)
}

#[cfg(test)]
mod finite_extent_tests {
    use super::*;
    fn signature(count:u32)->Signature {
        Signature{version:2,flags:0,static_samplers:vec![],parameters:vec![
            Parameter{visibility:5,binding:Binding::Table(vec![Range{
                kind:0,count,register:10,space:2,flags:0,offset:8}])}]}
    }
    #[test] fn finite_extent_uses_logical_register_and_adapter_budget() {
        let s=signature(8);
        assert_eq!(finite_descriptor_extent(&s,RegisterClass::Srv,2,12,5,8).unwrap(),6);
        assert_eq!(finite_descriptor_extent(&s,RegisterClass::Srv,2,17,5,1).unwrap(),1);
        for (reg,stage,max) in [(12,5,5),(18,5,8),(12,1,8),(12,8,8),(12,5,0)] {
            assert!(finite_descriptor_extent(&s,RegisterClass::Srv,2,reg,stage,max).is_err());
        }
        assert!(finite_descriptor_extent(&s,RegisterClass::Uav,2,12,5,8).is_err());
        assert!(finite_descriptor_extent(&signature(u32::MAX),RegisterClass::Srv,2,12,5,8).is_err());
    }
    #[test] fn ambiguity_and_root_flags_reject() {
        let mut s=signature(8);
        s.parameters.push(s.parameters[0].clone());
        assert!(finite_descriptor_extent(&s,RegisterClass::Srv,2,12,5,8).is_err());
        s.parameters.pop();
        s.flags=32;
        assert!(finite_descriptor_extent(&s,RegisterClass::Srv,2,12,5,8).is_err());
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
    pub fn class(self)->RegisterClass {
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

/// Resolve and validate one logical descriptor element. Array callers supply
/// a fresh first_slot per declared array and visit elements in index order.
/// The backend must still validate its own physical coordinates, lifetime,
/// heap capacity and inline constant representation.
pub fn logical_descriptor_source(signature:&Signature,kind:DescriptorKind,space:u32,
    register:u32,stage:u32,count:u32,element:u32,constants:bool,
    first_slot:&mut Option<(usize,u32,u32)>)->Result<BindingLocation,String>{
    if count==0||element>=count{return Err("invalid logical descriptor element".into());}
    if count>1&&((element==0)!=first_slot.is_none()){
        return Err("descriptor array traversal order".into());
    }
        let source=signature.resolve_register(kind.class(),space,register,stage)?
            .ok_or("missing or invisible root descriptor")?;
        let inline=constants&&count==1&&kind==DescriptorKind::ConstantBuffer&&
            matches!(source,BindingLocation::Constants{words:1..=64,..});
        if !kind.accepts(source)&&!inline{return Err("root descriptor kind/source mismatch".into());}
        if count>1{
            let BindingLocation::Table{parameter,descriptor,flags}=source else{return Err("descriptor array requires table source".into());};
            if let Some((p,d,f))=*first_slot{
                if p!=parameter||f!=flags||d!=descriptor.checked_sub(element).ok_or("descriptor array slot underflow")?{return Err("descriptor array is not contiguous".into());}
            }else{*first_slot=Some((parameter,descriptor,flags));}
        }
    Ok(source)
}

#[cfg(test)]
mod logical_descriptor_tests {
    use super::*;
    fn signature()->Signature{
        Signature{version:2,flags:0,static_samplers:vec![],parameters:vec![
            Parameter{visibility:5,binding:Binding::Table(vec![
                Range{kind:0,count:2,register:10,space:2,flags:0,offset:8},
                Range{kind:0,count:2,register:12,space:2,flags:0,offset:20}])},
            Parameter{visibility:5,binding:Binding::Constants{register:1,space:0,words:4}},
            Parameter{visibility:5,binding:Binding::Address{kind:3,register:0,space:0,flags:0}},
        ]}
    }
    #[test]fn logical_array_rejects_noncontiguous_slots(){
        let s=signature();let mut first=None;
        for i in 0..2{
            assert_eq!(logical_descriptor_source(&s,DescriptorKind::SampledImage,2,10+i,5,4,i,false,&mut first).unwrap(),
                BindingLocation::Table{parameter:0,descriptor:8+i,flags:0});
        }
        assert!(logical_descriptor_source(&s,DescriptorKind::SampledImage,2,12,5,4,2,false,&mut first).is_err());
        assert!(logical_descriptor_source(&s,DescriptorKind::SampledImage,2,11,5,2,1,false,&mut None).is_err());
    }
    #[test]fn descriptor_kind_and_inline_policy(){
        let s=signature();
        assert!(logical_descriptor_source(&s,DescriptorKind::SampledImage,0,0,5,1,0,false,&mut None).is_err());
        assert!(logical_descriptor_source(&s,DescriptorKind::ReadBuffer,0,0,5,1,0,false,&mut None).is_ok());
        assert!(logical_descriptor_source(&s,DescriptorKind::ConstantBuffer,0,1,5,1,0,false,&mut None).is_err());
        assert!(logical_descriptor_source(&s,DescriptorKind::ConstantBuffer,0,1,5,1,0,true,&mut None).is_ok());
        assert!(logical_descriptor_source(&s,DescriptorKind::ConstantBuffer,0,1,5,0,0,true,&mut None).is_err());
    }
}
