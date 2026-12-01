// SPDX-License-Identifier: GPL-3.0-only
//! V02F narrow, source-reviewed heap/placed-buffer adapter. Accepts copied
//! x64 D3D12 descriptor bytes, not COM pointers. No host D3D12 dependency.
//! The transport is Wormhole-specific; this is not an Xbox vtable.
use crate::{runtime,Result};
use std::collections::{BTreeMap,BTreeSet};
pub const MAX_INPUT:usize=16+256*88+256*32;
const ALIGN:u64=65536;
const MAGIC:u32=0x57484252;
const DEFAULT:u32=1;
const ALLOW_ONLY_BUFFERS:u32=0xc0;
const UAV:u32=4;
fn u32_at(b:&[u8],p:usize)->u32{u32::from_le_bytes(b[p..p+4].try_into().unwrap())}
fn u64_at(b:&[u8],p:usize)->u64{u64::from_le_bytes(b[p..p+8].try_into().unwrap())}
fn u16_at(b:&[u8],p:usize)->u16{u16::from_le_bytes(b[p..p+2].try_into().unwrap())}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct HeapDesc{pub size:u64,pub alignment:u64,pub flags:u32}
impl HeapDesc{
    pub fn parse(b:&[u8])->Result<Self>{
        if b.len()!=48{return Err("heap descriptor size".into());}
        let size=u64_at(b,0);let alignment=u64_at(b,32);let flags=u32_at(b,40);
        // Only ordinary DEFAULT heap, unknown CPU page/pool, one node.
        if u32_at(b,8)!=DEFAULT || u32_at(b,12)!=0 || u32_at(b,16)!=0 ||
            u32_at(b,20)!=1 || u32_at(b,24)!=1 || !matches!(flags,0|ALLOW_ONLY_BUFFERS){
            return Err("unsupported heap properties or flags".into());
        }
        if size==0 || size%ALIGN!=0 || size>runtime::BUDGET || !matches!(alignment,0|ALIGN){
            return Err("invalid or unsupported heap size/alignment".into());
        }
        Ok(Self{size,alignment:ALIGN,flags})
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct BufferDesc{pub width:u64,pub flags:u32}
impl BufferDesc{
    pub fn parse(b:&[u8])->Result<Self>{
        if b.len()!=56{return Err("resource descriptor size".into());}
        let width=u64_at(b,16);let flags=u32_at(b,48);
        // BUFFER, UNKNOWN format, ROW_MAJOR, one sample, one mip, one slice.
        if u32_at(b,0)!=1 || !matches!(u64_at(b,8),0|ALIGN) || u32_at(b,24)!=1 ||
            u16_at(b,28)!=1 || u16_at(b,30)!=1 || u32_at(b,32)!=0 ||
            u32_at(b,36)!=1 || u32_at(b,40)!=0 || u32_at(b,44)!=1 || flags & !UAV !=0{
            return Err("unsupported resource description".into());
        }
        if width==0 || width%4!=0 || width>runtime::BUDGET{return Err("invalid buffer width".into());}
        Ok(Self{width,flags})
    }
}
#[derive(Debug)]
struct Heap{desc:HeapDesc,live:bool,regions:BTreeMap<u64,(u64,u32)>}
#[derive(Clone,Copy,Debug)]
struct Resource{heap:u32,offset:u64,flags:u32}
#[derive(Debug,Default)]
pub struct HeapBridge {
    owner:Option<u32>,ids:BTreeSet<u32>,heaps:BTreeMap<u32,Heap>,
    resources:BTreeMap<u32,Resource>,records:Vec<[u32;8]>,
}
impl HeapBridge{
    fn check_owner(&self,owner:u32)->Result<()>{
        if owner==0 || self.owner.is_some_and(|x|x!=owner){return Err("foreign or null device owner".into());}
        Ok(())
    }
    fn new_id(&self,id:u32)->Result<()>{
        if id==0 || self.ids.contains(&id){return Err("duplicate or stale object identity".into());}
        Ok(())
    }
    pub fn create_heap(&mut self,owner:u32,id:u32,desc:HeapDesc)->Result<()>{
        self.check_owner(owner)?;self.new_id(id)?;
        // Validate also for direct typed callers, not only raw descriptor parser.
        if desc.size==0 || desc.size%ALIGN!=0 || desc.size>runtime::BUDGET || desc.alignment!=ALIGN ||
            !matches!(desc.flags,0|ALLOW_ONLY_BUFFERS){return Err("invalid normalized heap".into());}
        self.owner=Some(owner);self.ids.insert(id);
        self.heaps.insert(id,Heap{desc,live:true,regions:BTreeMap::new()});
        self.records.push([1,id,desc.size as u32,0,0,0,0,0]);Ok(())
    }
    pub fn place(&mut self,owner:u32,id:u32,heap:u32,offset:u64,desc:BufferDesc,initial:u32)->Result<()>{
        self.check_owner(owner)?;self.new_id(id)?;
        if initial!=0{return Err("unsupported initial resource state".into());}
        if desc.width==0 || desc.width%4!=0 || desc.width>runtime::BUDGET || desc.flags & !UAV !=0{
            return Err("invalid normalized buffer".into());
        }
        let h=self.heaps.get_mut(&heap).filter(|h|h.live).ok_or("unknown or released heap")?;
        let padded=desc.width.checked_add(ALIGN-1).ok_or("placement overflow")? & !(ALIGN-1);
        let end=offset.checked_add(padded).ok_or("placement overflow")?;
        if offset%ALIGN!=0 || end>h.desc.size{return Err("placement out of heap or unaligned".into());}
        // Conservative subset: no overlapping live placed resources. Xbox alias
        // barriers and texture placement need distinct semantics in V04/V05.
        if h.regions.range(..end).next_back().is_some_and(|(&start,&(size,_))|start+size>offset){
            return Err("overlapping placed resources unsupported".into());
        }
        h.regions.insert(offset,(padded,id));self.ids.insert(id);
        self.resources.insert(id,Resource{heap,offset,flags:desc.flags});
        self.records.push([2,id,heap,offset as u32,desc.width as u32,0,0,0]);Ok(())
    }
    pub fn release_heap(&mut self,owner:u32,id:u32)->Result<()>{
        self.check_owner(owner)?;
        let h=self.heaps.get_mut(&id).filter(|h|h.live).ok_or("unknown or released heap")?;
        h.live=false;
        // A placed-resource mapping retains backing even after heap handle release.
        self.records.push([4,id,0,0,0,0,0,0]);Ok(())
    }
    pub fn release_resource(&mut self,owner:u32,id:u32)->Result<()>{
        self.check_owner(owner)?;
        let r=self.resources.remove(&id).ok_or("unknown or released resource")?;
        self.heaps.get_mut(&r.heap).expect("resource owns heap").regions.remove(&r.offset);
        self.records.push([4,id,0,0,0,0,0,0]);Ok(())
    }
    fn resource(&self,id:u32,write_uav:bool)->Result<()>{
        let r=self.resources.get(&id).ok_or("command references non-resource or released object")?;
        if write_uav && r.flags & UAV==0{return Err("resource lacks unordered-access flag".into());}
        Ok(())
    }
    pub fn finish(mut self,commands:&[[u32;8]])->Result<Vec<u8>>{
        for r in commands{
            match r[0]{
                10|15|20=>self.resource(r[1],false)?,
                11=>{self.resource(r[1],false)?;self.resource(r[3],false)?;},
                12=>self.resource(r[1],true)?,
                14=>{self.resource(r[1],false)?;self.resource(r[3],true)?;},
                _=>return Err("unsupported heap bridge command".into()),
            }
            self.records.push(*r);
        }
        if self.records.len()>256{return Err("lowered record limit".into());}
        let wire=runtime::encode(&self.records);
        runtime::decode(&wire)?; // bounds, residency, sequencing, and total budget
        Ok(wire)
    }
}
/// Transport: 16-byte header, 88-byte descriptor events, 32-byte command records.
/// Event: opcode/id/owner/parent/state/reserved (u32), offset (u64), payload[56].
pub fn lower(input:&[u8])->Result<Vec<u8>>{
    if input.len()<16 || input.len()>MAX_INPUT || u32_at(input,0)!=MAGIC || u32_at(input,4)!=1{
        return Err("invalid heap bridge header".into());
    }
    let n=u32_at(input,8) as usize;let m=u32_at(input,12) as usize;
    if n>256 || m>256 || n+m>256 || input.len()!=16+n*88+m*32{return Err("invalid heap bridge length".into());}
    let mut bridge=HeapBridge::default();
    for e in input[16..16+n*88].chunks_exact(88){
        let (op,id,owner,parent,state,reserved,offset)=(u32_at(e,0),u32_at(e,4),u32_at(e,8),u32_at(e,12),u32_at(e,16),u32_at(e,20),u64_at(e,24));
        let payload=&e[32..];
        if reserved!=0{return Err("nonzero reserved field".into());}
        match op{
            1 if parent==0 && state==0 && offset==0 && payload[48..].iter().all(|&x|x==0)=>
                bridge.create_heap(owner,id,HeapDesc::parse(&payload[..48])?)?,
            2=>bridge.place(owner,id,parent,offset,BufferDesc::parse(payload)?,state)?,
            3 if parent==0 && state==0 && offset==0 && payload.iter().all(|&x|x==0)=>bridge.release_heap(owner,id)?,
            4 if parent==0 && state==0 && offset==0 && payload.iter().all(|&x|x==0)=>bridge.release_resource(owner,id)?,
            _=>return Err("unsupported heap event".into()),
        }
    }
    let commands:Vec<[u32;8]>=input[16+n*88..].chunks_exact(32).map(|r|std::array::from_fn(|i|u32_at(r,i*4))).collect();
    bridge.finish(&commands)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn placement_and_lifetime(){
        let mut b=HeapBridge::default();
        let heap=HeapDesc{size:2*ALIGN,alignment:ALIGN,flags:ALLOW_ONLY_BUFFERS};
        let desc=BufferDesc{width:128,flags:UAV};
        b.create_heap(1,1,heap).unwrap();
        b.place(1,2,1,0,desc,0).unwrap();
        for (owner,id,off,state) in [(2,3,ALIGN,0),(1,3,4,0),(1,3,0,0),(1,3,2*ALIGN,0),(1,3,ALIGN,1)]{
            assert!(b.place(owner,id,1,off,desc,state).is_err());
        }
        b.place(1,3,1,ALIGN,desc,0).unwrap();
        b.release_resource(1,2).unwrap();
        assert!(b.place(1,2,1,0,desc,0).is_err());
        b.place(1,4,1,0,desc,0).unwrap();
        b.release_heap(1,1).unwrap();
        assert!(b.place(1,5,1,0,desc,0).is_err());
        let wire=b.finish(&[[10,3,0,128,7,0,0,0],[20,3,0,128,0,0,0,0]]).unwrap();
        assert_eq!(runtime::decode(&wire).unwrap().memory().resident_bytes(),2*ALIGN);
    }
    #[test] fn command_checks(){
        let mut b=HeapBridge::default();
        b.create_heap(1,1,HeapDesc{size:ALIGN,alignment:ALIGN,flags:0}).unwrap();
        b.place(1,2,1,0,BufferDesc{width:32,flags:0},0).unwrap();
        assert!(b.resource(1,false).is_err());assert!(b.resource(2,true).is_err());
        assert!(b.finish(&[[10,2,0,36,0,0,0,0],[20,2,0,32,0,0,0,0]]).is_err());
    }
}
