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
