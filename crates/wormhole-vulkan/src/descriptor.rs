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

/// Exact CBV record emitted by the reviewed guest provider's
/// retail_cbv_record. This is not a generic GFX10 typed buffer decoder.
/// Decode the full guest address and extent, then relocate only its base.
/// Never pass the original guest address to a Vulkan physical load.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct PhysicalCbv{pub guest_address:u64,pub bytes:u64}
impl PhysicalCbv{
    const FORMAT:u32=0xfac|(77<<12)|(1<<24)|(1<<28);
    pub(crate) fn decode(record:Key)->Result<Self>{
        let address=u64::from(record[0])|(u64::from(record[1]&0xffff)<<32);
        let rows=record[2];
        if record[1]>>16!=16||record[3]!=Self::FORMAT||
            record[4..].iter().any(|&v|v!=0)||address==0||address%4!=0||
            !(1..=4096).contains(&rows){return Err("unsupported physical CBV record".into());}
        let bytes=u64::from(rows)*16;
        if address.checked_add(bytes).is_none_or(|end|end>1u64<<48){
            return Err("physical CBV guest address extent".into());
        }
        Ok(Self{guest_address:address,bytes})
    }
    /// Preserve the descriptor's reviewed stride, record count, component
    /// selectors and bounds mode. The caller has separately resolved and
    /// retained the exact guest allocation for the entire decoded extent.
    pub(crate) fn relocate(self,offset:u64)->Result<[u8;32]>{
        if offset==0||offset%4!=0||self.bytes==0||self.bytes%16!=0||self.bytes>65536||
            offset.checked_add(self.bytes).is_none_or(|end|end>u64::from(u32::MAX)){
            return Err("invalid relocated physical CBV extent".into());
        }
        let words=[offset as u32,16<<16,(self.bytes/16) as u32,Self::FORMAT,0,0,0,0];
        let mut result=[0u8;32];
        for (i,w) in words.into_iter().enumerate(){result[i*4..i*4+4].copy_from_slice(&w.to_le_bytes());}
        Ok(result)
    }
}

/// Single-mip RGBA8 texture identity for the reviewed 64 KiB
/// no-metadata profile. The first word is an opaque resource token.
/// Never interpret it as a physical or Vulkan device address.
pub fn retail_rgba8_key(
    id:u64,width:u32,height:u32
)->Result<Key>{
    let token=u32::try_from(id)
        .map_err(|_|"image identity overflow")?;

    if token==0||width==0||height==0||
        width>16384||height>16384{
        return Err("invalid image identity or extent".into());
    }

    let w=width-1;
    let h=height-1;

    Ok([
        token,
        ((w&3)<<30)|(56<<20),
        0x80000000|(h<<14)|(w>>2),
        (13<<28)|(27<<20)|0xfac,
        0,
        0x80400000,
        0,
        0,
    ])
}

// The new registry stores VkImageViews separately. The key carries shape,
// format, sample count and component selection for guest inspection/copy.
// No bit is a native or console GPU address, and native sampling is not
// qualified merely by generating this identity. Legacy RGBA8 keys stay intact.
pub(crate) fn retail_color_encoding(dxgi:u32)->Option<(u32,u32)>{
    crate::retail_format::info(dxgi).map(|f|(f.gfx,f.components))
}
// Mapping uses logical channels (0..3), constant 0/1 (4/5). The physical
// GFX selects and Vulkan channel mapping are derived from the same swizzle.
pub(crate) fn retail_view_selectors(mapping:u32,channels:[u32;4])->Result<[u32;4]>{
    if mapping&!0xfff!=0x1000{return Err("invalid component mapping".into());}
    let mut out=[0;4];
    for (i,dst) in out.iter_mut().enumerate(){
        *dst=match (mapping>>(3*i))&7{n@0..=3=>channels[n as usize],4=>0,5=>1,_=>return Err("invalid component selector".into())};
    }
    Ok(out)
}
#[cfg(test)]
pub(crate) fn retail_native_view_key(id:u64,width:u32,height:u32,depth:u32,samples:u32,kind:u32,format:u32,select:[u32;4])->Result<Key>{
    retail_native_view_range_key(id,width,height,depth,samples,kind,format,select,0,depth)
}
// kind 16 is an internal VkImageView type discriminator. GFX10 uses type 11
// for both cube and cube array; synthetic registry keys need distinct identities
// even for a one-cube array. Word 7 tags only the native synthetic key.
pub(crate) fn retail_native_view_range_key(id:u64,width:u32,height:u32,depth:u32,samples:u32,kind:u32,format:u32,select:[u32;4],base:u32,count:u32)->Result<Key>{
    let token=u32::try_from(id).map_err(|_|"image identity overflow")?;
    if token==0||width==0||height==0||width>16384||height>16384||depth==0||depth>2048||format==0||format>511||
        select.iter().any(|&v|!matches!(v,0|1|4..=7))||
        !matches!((kind,samples),(8|9|10|11|12|13|16,1)|(14|15,2|4|8))||
        count==0||base.checked_add(count).is_none_or(|end|end>depth)||
        (matches!(kind,8|12)&&height!=1)||(matches!(kind,8|9|14)&&(depth!=1||base!=0||count!=1))||(kind==10&&(base!=0||count!=depth))||
        (matches!(kind,11|16)&&(width!=height||base%6!=0||count%6!=0||(kind==11&&count!=6))){return Err("invalid native view profile".into());}
    let w=width-1;let h=height-1;let level=samples.trailing_zeros();
    let selectors=select.iter().enumerate().fold(0u32,|a,(i,v)|a|(*v<<(3*i)));
    Ok([token,((w&3)<<30)|(format<<20),0x80000000|(h<<14)|(w>>2),
        ((if kind==16{11}else{kind})<<28)|(level<<16)|selectors,
        if matches!(kind,10|11|12|13|15|16){(base+count-1)|(base<<16)}else{0},4<<20,0,u32::from(kind==16)])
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
/// One native graphics image index namespace, shared across every typed
/// sampled bank. Assigning indices separately per bank would change the
/// result of the compiler's shared descriptor hash lookup.
use crate::shader_reflection::SampledBank;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct GraphicsHeapLimits{
    pub per_bank:u32,pub total_sampled:u32,pub samplers:u32,
}
#[derive(Debug)]
pub(crate) struct GraphicsHeapPlan{
    pub lookup:Snapshot,
    pub banks:Vec<SampledBank>,
    pub image_count:u32,
    pub sampler_count:u32,
    // These are sparse writes, NOT permission to sample an unbound slot.
    // Index zero and every hole require an explicit native null/fallback
    // policy and compatible image view before dispatch can be admitted.
    pub images:Vec<(SampledBank,u32,Key)>,
    pub samplers:Vec<(u32,[u32;4])>,
}
impl GraphicsHeapPlan{
    pub(crate) fn new(required:&[SampledBank],images:&[(Key,SampledBank)],samplers:&[[u32;4]],
        limits:GraphicsHeapLimits)->Result<Self>{
        if required.len()>6||images.len()>MAX_CAPACITY/2||samplers.len()>MAX_CAPACITY/2{
            return Err("graphics heap plan extent".into());
        }
        let banks:BTreeSet<_>=required.iter().copied().collect();
        if banks.len()!=required.len()||banks.iter().any(|b|!(1..=3).contains(&b.scalar)||
            b.binding!=16+3*u32::from(b.arrayed)+b.scalar-1){
            return Err("invalid graphics sampled bank".into());
        }
        let image_count=u32::try_from(images.len()).map_err(|_|"graphics image count")?.checked_add(1)
            .ok_or("graphics image count")?;
        let sampler_count=u32::try_from(samplers.len()).map_err(|_|"graphics sampler count")?.checked_add(1)
            .ok_or("graphics sampler count")?;
        if (!banks.is_empty()&&(image_count>limits.per_bank||
            image_count.checked_mul(banks.len() as u32).is_none_or(|n|n>limits.total_sampled)))||
            sampler_count>limits.samplers{
            return Err("graphics heap descriptor limits".into());
        }
        let mut image_keys=BTreeSet::new();let mut sampler_keys=BTreeSet::new();
        let mut entries=images.to_vec();entries.sort_unstable_by_key(|(key,_)|*key);
        let mut sampler_entries=samplers.to_vec();sampler_entries.sort_unstable();
        let mut image_writes=Vec::new();let mut sampler_writes=Vec::new();
        for (i,(key,bank)) in entries.into_iter().enumerate(){
            if !banks.contains(&bank)||!image_keys.insert(key){return Err("duplicate or incompatible graphics image key".into());}
            image_writes.push((bank,i as u32+1,key));
        }
        for (i,key) in sampler_entries.into_iter().enumerate(){
            if !sampler_keys.insert(key){return Err("duplicate graphics sampler key".into());}
            sampler_writes.push((i as u32+1,key));
        }
        let image_map:Vec<_>=image_writes.iter().map(|(_,i,key)|(*key,*i)).collect();
        let sampler_map:Vec<_>=sampler_writes.iter().map(|(i,key)|(*key,*i)).collect();
        let lookup=Snapshot::build_bindless(&image_map,image_count,&sampler_map,sampler_count,16)?;
        Ok(Self{lookup,banks:banks.into_iter().collect(),image_count,sampler_count,
            images:image_writes,samplers:sampler_writes})
    }
    /// Validate a whole inclusive index interval against the sorted live
    /// slot arrays. The contiguous sampler namespace needs no linear scan.
    /// Image slots may contain holes belonging to other typed banks.
    pub(crate) fn populated_range(&self,binding:u32,lo:u64,hi:u64)->bool{
        if lo==0||lo>hi{return false;}
        if binding==1{return hi<u64::from(self.sampler_count);}
        if hi>=u64::from(self.image_count){return false;}
        self.images.get(lo as usize-1..hi as usize).is_some_and(|rows|
            rows.iter().enumerate().all(|(i,(bank,slot,_))|bank.binding==binding&&u64::from(*slot)==lo+i as u64))
    }
    /// Validate the index/type pair when the caller can establish it.
    /// Missing and mismatched keys are never treated as a valid live view.
    pub(crate) fn image_index(&self,key:&Key,bank:SampledBank)->Option<u32>{
        let index=self.lookup.lookup(key);
        if index==0{return None;}
        self.images.get(index as usize-1)
            .filter(|(actual,i,k)|*actual==bank&&*i==index&&k==key).map(|(_,i,_)|*i)
    }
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
    #[test]fn graphics_typed_banks_share_lookup_indices(){
        let a=SampledBank{binding:16,arrayed:false,scalar:1};
        let b=SampledBank{binding:18,arrayed:false,scalar:3};
        let c=SampledBank{binding:19,arrayed:true,scalar:1};
        let keys=[[8,2,3,4,0,0,0,0],[4,2,3,4,0,0,0,0],[9,2,3,4,0,0,0,0]];
        let entries=[(keys[0],a),(keys[1],b),(keys[2],c)];
        let samplers=[[5,6,7,8],[1,2,3,4]];
        let limits=GraphicsHeapLimits{per_bank:4,total_sampled:12,samplers:3};
        let p=GraphicsHeapPlan::new(&[a,b,c],&entries,&samplers,limits).unwrap();
        assert_eq!((p.image_count,p.sampler_count),(4,3));
        assert_eq!(p.banks,[a,b,c]);
        assert_eq!(p.image_index(&keys[0],a),Some(2));
        assert_eq!(p.image_index(&keys[1],b),Some(1));
        assert_eq!(p.image_index(&keys[2],c),Some(3));
        assert_eq!(p.image_index(&keys[0],b),None);
        assert!(p.populated_range(16,2,2));
        assert!(p.populated_range(1,1,2));
        for (binding,lo,hi) in [(16,0,2),(16,1,2),(16,2,3),(18,1,2),(1,1,3),(1,2,1),(19,3,u64::MAX)]{
            assert!(!p.populated_range(binding,lo,hi));
        }
        assert_eq!(p.image_index(&[0;8],a),None);
        assert_eq!(p.lookup.lookup(&sampler_key(samplers[0])),2);
        let mut reversed=entries;reversed.reverse();
        assert_eq!(p.lookup.bytes(),GraphicsHeapPlan::new(&[c,b,a],&reversed,&samplers,limits).unwrap().lookup.bytes());
        assert!(GraphicsHeapPlan::new(&[a,b,c],&entries,&samplers,GraphicsHeapLimits{total_sampled:11,..limits}).is_err());
        assert!(GraphicsHeapPlan::new(&[a,b,c],&entries,&samplers,GraphicsHeapLimits{per_bank:3,..limits}).is_err());
        assert!(GraphicsHeapPlan::new(&[a,b],&entries,&samplers,limits).is_err());
        assert!(GraphicsHeapPlan::new(&[a,b],&[(keys[0],a),(keys[0],b)],&samplers,limits).is_err());
    }
    #[test]fn physical_cbv_preserves_stride_and_relocates_only_address(){
        let record=[0x1234_5678,(16<<16)|0x1234,256,0x1104dfac,0,0,0,0];
        let cbv=PhysicalCbv::decode(record).unwrap();
        assert_eq!(cbv.guest_address,0x1234_1234_5678);
        assert_eq!(cbv.bytes,4096);
        let bytes=cbv.relocate(0x0010_0100).unwrap();
        let words:Vec<u32>=bytes.chunks_exact(4).map(|s|u32::from_le_bytes(s.try_into().unwrap())).collect();
        assert_eq!(words,[0x0010_0100,16<<16,256,0x1104dfac,0,0,0,0]);
        for (index,value) in [(0,1),(1,8<<16),(2,0),(2,4097),(3,0x30000fac),(7,1)]{
            let mut bad=record;bad[index]=value;
            assert!(PhysicalCbv::decode(bad).is_err());
        }
        let mut bad=record;bad[0]=0xffff_fffc;bad[1]=(16<<16)|0xffff;
        assert!(PhysicalCbv::decode(bad).is_err());
        assert!(cbv.relocate(0).is_err());
        assert!(cbv.relocate(3).is_err());
        assert!(cbv.relocate(0xffff_ff00).is_err());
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


#[cfg(test)]
mod retail_image_tests{
    use super::*;

    #[test]
    fn exact_extent_and_identity(){
        let a=retail_rgba8_key(1,3840,2160).unwrap();
        let b=retail_rgba8_key(2,3840,2160).unwrap();

        assert_ne!(a,b);
        assert_eq!(a[0],1);
        assert_eq!((a[1]>>20)&511,56);

        assert_eq!(
            1+((a[2]&0x3fff)<<2|(a[1]>>30)),
            3840
        );

        assert_eq!(1+((a[2]>>14)&0xffff),2160);
        assert_eq!(a[3]>>28,13);
        assert_eq!((a[3]>>20)&31,27);

        let snapshot=Snapshot::build(
            &[(a,1),(b,2)],3,16
        ).unwrap();

        assert_eq!(snapshot.lookup(&a),1);
        assert_eq!(snapshot.lookup(&b),2);

        let mut damaged=a;
        damaged[5]^=1;
        assert_eq!(snapshot.lookup(&damaged),0);
    }

    #[test]
    fn invalid_identity_and_extent(){
        for (id,w,h) in [
            (0,1,1),
            (u64::MAX,1,1),
            (1,0,1),
            (1,1,0),
            (1,16385,1),
            (1,1,16385)
        ]{
            assert!(retail_rgba8_key(id,w,h).is_err());
        }
    }
}

#[cfg(test)]
mod retail_native_view_tests{
    use super::*;
    #[test] fn retail_array_view_ranges(){
        let sw=[4,5,6,7];
        let key=|kind,base,count|retail_native_view_range_key(8,1,1,12,1,kind,56,sw,base,count);
        let full=key(16,0,12).unwrap();assert_eq!(full[3]>>28,11);assert_eq!(full[4],11);
        let sub=key(16,6,6).unwrap();assert_eq!(sub[4],(6<<16)|11);
        assert_ne!(key(11,0,6).unwrap(),key(16,0,6).unwrap());
        assert_eq!(key(13,2,3).unwrap()[4],(2<<16)|4);
        for (b,c) in [(0,0),(1,6),(6,12),(u32::MAX,6),(0,u32::MAX),(0,7)]{assert!(key(16,b,c).is_err());}
        assert!(key(11,0,12).is_err());assert!(key(13,12,1).is_err());
    }
    #[test] fn retail_native_view_shape_and_mapping(){
        let sw=retail_view_selectors(5768,[4,5,6,7]).unwrap();assert_eq!(sw,[4,5,6,7]);
        let ms=retail_native_view_key(8,1,1,1,4,14,56,sw).unwrap();
        assert_eq!(ms[3]>>28,14);assert_eq!((ms[3]>>16)&15,2);
        assert_eq!(ms[3]&0xfff,0xfac);
        let v=retail_native_view_key(8,2,3,4,1,10,60,sw).unwrap();assert_eq!(v[4],3);assert_ne!(v,ms);
        assert!(retail_native_view_key(8,1,1,1,4,9,56,sw).is_err());
        assert!(retail_native_view_key(0,1,1,1,4,14,56,sw).is_err());
        assert!(retail_native_view_key(8,1,1,2,4,14,56,sw).is_err());
        let cube=retail_native_view_key(8,1,1,6,1,11,56,sw).unwrap();assert_eq!(cube[4],5);
        let array=retail_native_view_key(8,1,1,6,1,13,56,sw).unwrap();assert_ne!(cube,array);assert_eq!(array[4],5);
        assert!(retail_native_view_key(8,1,2,6,1,11,56,sw).is_err());
        assert!(retail_view_selectors(0x1fff,[4,5,6,7]).is_err());
        assert_eq!(retail_view_selectors(5768,[4,0,0,1]).unwrap(),[4,0,0,1]);
        assert_eq!(retail_color_encoding(65),Some((1,1)));
        assert_eq!(retail_color_encoding(67),Some((132,3)));
        assert_eq!(retail_view_selectors(5768,[4,5,6,1]).unwrap(),[4,5,6,1]);
        assert_eq!(retail_view_selectors(5768,[0,0,0,4]).unwrap(),[0,0,0,4]);
        assert_eq!(retail_view_selectors(5768,[0,0,0,7]).unwrap(),[0,0,0,7]);
        // A caller can select alpha into any logical output or use constants.
        let custom=0x1000|3|(4<<3)|(5<<6)|(3<<9);
        assert_eq!(retail_view_selectors(custom,[0,0,0,4]).unwrap(),[4,0,1,4]);
        assert_eq!(retail_view_selectors(custom,[0,0,0,7]).unwrap(),[7,0,1,7]);
        assert_eq!(retail_view_selectors(5768,[0,4,0,1]).unwrap(),[0,4,0,1]);
        for f in crate::retail_format::FORMATS{assert!(retail_color_encoding(f.dxgi).is_some());}
        assert_ne!(retail_color_encoding(28),retail_color_encoding(30));
    }
}
