// SPDX-License-Identifier: GPL-3.0-only
//! Immutable set-0 descriptor map compatible with the reviewed Leonida ABI.
//! See pinned tools/rdna2spirv.py desc_probe and runtime/src/descriptor_table.h.
//! Independent Rust implementation: rebuild snapshots, no live-slot mutation.
use crate::Result;
use std::collections::BTreeSet;
pub type Key=[u32;8];
const PROBES:usize=8;
const OCCUPIED:u32=0xa11ca7ed;
const MAX_CAPACITY:usize=1<<20;

/// GFX10 raw (stride-zero) V# for untyped DWORD access. The arena offset
/// is intentionally not a host device address. NUM_RECORDS is a byte count;
/// OOB_SELECT=3 selects raw bounds. Identity component selectors are set,
/// but typed formats are not authorized by this profile.
pub fn raw_buffer_vsharp(offset:u64,bytes:u64)->Result<[u8;32]>{
    if offset==0||offset%4!=0||bytes==0||bytes%4!=0||
        offset.checked_add(bytes).is_none_or(|end|end>u32::MAX as u64){
        return Err("invalid raw descriptor aperture".into());
    }
    let mut result=[0u8;32];
    for (i,w) in [offset as u32,0,bytes as u32,0x3000_0fac].into_iter().enumerate(){
        result[i*4..i*4+4].copy_from_slice(&w.to_le_bytes());
    }
    Ok(result)
}
pub fn hash(key:&Key)->u32{
    key.iter().fold(2166136261u32,|h,w|(h^w).wrapping_mul(16777619))
}
pub fn sampler_key(words:[u32;4])->Key{
    [words[0],words[1],words[2],words[3],u32::MAX,u32::MAX,u32::MAX,u32::MAX]
}
#[derive(Debug)]
pub struct Snapshot{slots:Vec<Option<(Key,u32)>>}
impl Snapshot{
    pub fn build(entries:&[(Key,u32)],descriptor_count:u32,min_capacity:usize)->Result<Self>{
        if descriptor_count==0 || min_capacity>MAX_CAPACITY || entries.len()>MAX_CAPACITY/2{
            return Err("descriptor capacity limit".into());
        }
        let mut keys=BTreeSet::new();
        for &(key,index) in entries{
            // The shader does not examine the occupancy marker. Empty zero
            // keys must stay fallback index 0, never a live entry.
            if key==[0;8] || index==0 || index>=descriptor_count || !keys.insert(key){
                return Err("invalid or duplicate descriptor mapping".into());
            }
        }
        let mut cap=min_capacity.max(16).max(entries.len()*2).next_power_of_two();
        loop{
            if cap>MAX_CAPACITY{return Err("descriptor probe capacity exhausted".into());}
            let mut slots=vec![None;cap];let mut fits=true;
            for &(key,index) in entries{
                let base=hash(&key) as usize;
                if let Some(i)=(0..PROBES).map(|p|base.wrapping_add(p)&(cap-1)).find(|&i|slots[i].is_none()){
                    slots[i]=Some((key,index));
                }else{fits=false;break;}
            }
            if fits{return Ok(Self{slots});}
            cap*=2;
        }
    }
    /// One shared hash namespace, independent descriptor-array bounds.
    pub fn build_bindless(images:&[(Key,u32)],image_count:u32,samplers:&[([u32;4],u32)],sampler_count:u32,min_capacity:usize)->Result<Self>{
        if image_count==0 || sampler_count==0{return Err("missing descriptor fallback".into());}
        let mut entries=Vec::new();
        for &(key,index) in images{
            if index>=image_count || key[4..]==[u32::MAX;4]{return Err("invalid image namespace/index".into());}
            entries.push((key,index));
        }
        for &(key,index) in samplers{
            if index>=sampler_count{return Err("invalid sampler index".into());}
            entries.push((sampler_key(key),index));
        }
        Self::build(&entries,image_count.max(sampler_count),min_capacity)
    }
    pub fn capacity(&self)->usize{self.slots.len()}
    pub fn lookup(&self,key:&Key)->u32{
        let base=hash(key) as usize;
        for p in 0..PROBES{
            if let Some((k,index))=&self.slots[base.wrapping_add(p)&(self.capacity()-1)]{
                if k==key{return *index;}
            }
        }
        0
    }
    pub fn words(&self)->Vec<u32>{
        let mut out=Vec::with_capacity(1+self.capacity()*10);
        out.push((self.capacity()-1) as u32);
        for slot in &self.slots{
            if let Some((key,index))=slot{out.extend_from_slice(key);out.push(*index);out.push(OCCUPIED);}
            else{out.extend_from_slice(&[0;10]);}
        }
        out
    }
    pub fn bytes(&self)->Vec<u8>{self.words().into_iter().flat_map(u32::to_le_bytes).collect()}
}
#[cfg(test)]
mod tests{
    use super::*;
    // Independent reader uses the actual shader-visible serialized format,
    // including the shader's decision not to test the occupancy marker.
    fn read(words:&[u32],key:&Key)->u32{
        let mut h=2166136261u32;
        for &w in key{h=(h^w).wrapping_mul(16777619);}
        for p in 0..8{
            let i=1+((h.wrapping_add(p)&words[0]) as usize)*10;
            if words[i..i+8]==key[..]{return words[i+8];}
        }
        0
    }
    #[test]fn raw_buffer_encoding(){
        let bytes=raw_buffer_vsharp(0x123400,256).unwrap();
        let w:Vec<u32>=bytes.chunks_exact(4).map(|s|u32::from_le_bytes(s.try_into().unwrap())).collect();
        assert_eq!(w,[0x123400,0,256,0x30000fac,0,0,0,0]);
        for (off,n) in [(0,4),(1,4),(4,0),(4,2),(0xffff_fffc,4),(u64::MAX-3,8)]{
            assert!(raw_buffer_vsharp(off,n).is_err());
        }
    }
    #[test]fn collision_miss_and_layout(){
        let a=[0x10,22<<20,0,0,0,0,0,0];let b=[0x20,22<<20,0,0,0,0,0,0];
        let miss=[0x30,22<<20,0,0,0,0,0,0];
        assert_eq!(hash(&a)&15,hash(&b)&15);
        let s=Snapshot::build(&[(a,1),(b,2)],3,16).unwrap();
        let w=s.words();assert_eq!(w.len(),161);assert_eq!(w[0],15);
        for (key,index) in [(a,1),(b,2),(miss,0),([0;8],0)]{assert_eq!(s.lookup(&key),index);assert_eq!(read(&w,&key),index);}
        assert_eq!(w[1+(hash(&a) as usize&15)*10+9],OCCUPIED);
        assert_eq!(sampler_key([1,2,3,4]),[1,2,3,4,u32::MAX,u32::MAX,u32::MAX,u32::MAX]);
    }
    #[test]fn mixed_namespaces(){
        let image=[1,2,3,4,0,0,0,0];let sampler=[1,2,3,4];
        let s=Snapshot::build_bindless(&[(image,1)],2,&[(sampler,2)],3,16).unwrap();
        assert_eq!(s.lookup(&image),1);assert_eq!(s.lookup(&sampler_key(sampler)),2);
        assert!(Snapshot::build_bindless(&[(image,2)],2,&[(sampler,1)],3,16).is_err());
        assert!(Snapshot::build_bindless(&[(image,1)],2,&[(sampler,3)],3,16).is_err());
        assert!(Snapshot::build_bindless(&[(sampler_key(sampler),1)],2,&[],3,16).is_err());
    }
    #[test]fn growth_and_rejection(){
        let entries:Vec<_>=(1..=128u32).map(|i|([i,i*7,i*11,0,0,0,0,0],i)).collect();
        let s=Snapshot::build(&entries,129,16).unwrap();
        assert!(s.capacity()>=256);
        let w=s.words();for (k,i) in entries{assert_eq!(read(&w,&k),i);}
        let k=[1;8];
        for e in [vec![([0;8],1)],vec![(k,0)],vec![(k,3)],vec![(k,1),(k,2)]]{
            assert!(Snapshot::build(&e,3,16).is_err());
        }
        assert!(Snapshot::build(&[],1,MAX_CAPACITY+1).is_err());
    }
}
