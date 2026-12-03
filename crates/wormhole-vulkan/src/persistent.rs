// SPDX-License-Identifier: GPL-3.0-only
//! V06C: bounded persistent coherent buffers on one Vulkan device.
//! The buffer API is independent of the batch-local V04 fixture handles.
use ash::{vk,Device,Instance};
use std::collections::{BTreeMap,VecDeque};
pub(crate) const MAX_BYTES:u64=16*1024*1024;
const MAX_ALLOCATED:u64=64*1024*1024;
const MIB:u64=1024*1024;
const MAX_RUNTIME_RESOURCE:u64=1024*MIB;
// Driver usage is an estimate of this process, not incremental memory.
// Keep at least our independently accounted backing bytes in the estimate.
// Never subtract our allocations a second time from driver headroom.
fn live_headroom(budget:u64,usage:u64,accounted:u64,reserve:u64)->u64{
    budget.saturating_sub(usage.max(accounted)).saturating_sub(reserve)
}
#[cfg(test)]
mod budget_tests{
    use super::*;
    #[test]fn live_pressure_is_conservative(){
        assert_eq!(live_headroom(100,40,30,10),50);
        assert_eq!(live_headroom(100,20,40,10),50);
        assert_eq!(live_headroom(100,110,30,10),0);
        assert_eq!(live_headroom(100,95,0,10),0);
        assert_eq!(live_headroom(0,0,0,0),0);
        assert_eq!(live_headroom(u64::MAX,u64::MAX-1,0,1),0);
    }
}
// The existing admission policy counts both resource records and backing
// arena slots. First use of an arena must reserve both slots atomically.
fn slots_fit(used:usize,additional:usize,limit:usize)->bool{
    used.checked_add(additional).is_some_and(|total|total<=limit)
}
#[cfg(test)]
mod slot_budget_tests{
    use super::*;
    #[test]fn first_arena_requires_two_slots(){
        assert!(slots_fit(62,2,64));
        assert!(!slots_fit(63,2,64));
        assert!(slots_fit(63,1,64));
        assert!(!slots_fit(64,1,64));
        assert!(!slots_fit(usize::MAX,1,usize::MAX));
        assert!(!slots_fit(0,1,0));
    }
}
// An explicit buffer heap is backing for multiple bounded resources.
// Only the existing single-aperture arena permits a larger heap.
fn buffer_heap_limit(resource:u64,arena:Option<u64>)->u64{
    arena.map_or(resource,|n|n.saturating_sub(PLACEMENT_ALIGN))
}
#[cfg(test)]
mod heap_capacity_tests{
    use super::*;
    #[test]fn explicit_heap_limit_is_distinct_from_resource_limit(){
        assert_eq!(buffer_heap_limit(MAX_BYTES,None),MAX_BYTES);
        assert_eq!(buffer_heap_limit(MAX_RUNTIME_RESOURCE,Some(32*MIB)),32*MIB-PLACEMENT_ALIGN);
        assert_eq!(buffer_heap_limit(MAX_RUNTIME_RESOURCE,Some(2048*MIB)),2048*MIB-PLACEMENT_ALIGN);
        assert_eq!(buffer_heap_limit(MAX_RUNTIME_RESOURCE,Some(4095*MIB)),4095*MIB-PLACEMENT_ALIGN);
        assert_eq!(buffer_heap_limit(MAX_RUNTIME_RESOURCE,Some(0)),0);
    }
}
fn runtime_budget()->Result<Option<u64>>{
    match std::env::var("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB"){
        Ok(s)=>s.parse::<u64>().ok().filter(|n|(64..=8192).contains(n)).map(|n|Some(n*MIB)).ok_or(Error::Invalid),
        Err(std::env::VarError::NotPresent)=>Ok(None),Err(_)=>Err(Error::Invalid),
    }
}
#[derive(Debug)]
pub(crate) enum Error{Invalid,Limit,Backend}
type Result<T>=std::result::Result<T,Error>;
impl From<vk::Result> for Error{fn from(e:vk::Result)->Self{eprintln!("V06C Vulkan error: {e:?}");match e{vk::Result::ERROR_OUT_OF_DEVICE_MEMORY|vk::Result::ERROR_OUT_OF_HOST_MEMORY|vk::Result::ERROR_TOO_MANY_OBJECTS=>Self::Limit,_=>Self::Backend}}}
struct Buffer{handle:vk::Buffer,memory:vk::DeviceMemory,size:u64,allocated:u64,address:u64,heap:usize,offset:u64,arena_slot:Option<u64>,mapped:Option<std::ptr::NonNull<u8>>}
// A dedicated coherent mapping belongs exclusively to this buffer and
// remains valid until explicit destruction. Moving it between threads
// does not move the underlying Vulkan allocation. The session registry
// serializes Store access and drains pending GPU work before CPU access.
// No reference into mapped memory escapes; Buffer is not Sync.
unsafe impl Send for Buffer{}
impl Buffer{
    fn mapping(&self)->Result<*mut u8>{self.mapped.map(|p|p.as_ptr()).ok_or(Error::Invalid)}
    // Caller owns this backing and has retired all GPU uses.
    unsafe fn free_owned(&self,d:&Device){
        debug_assert!(self.arena_slot.is_none());
        if self.mapped.is_some(){d.unmap_memory(self.memory);}
        d.destroy_buffer(self.handle,None);
        d.free_memory(self.memory,None);
    }
}
struct DeviceArena{backing:Buffer,ranges:crate::recycle::Arena,reservation:crate::recycle::Allocation}
#[derive(Clone,Copy)]
enum SparsePage{Owned(vk::DeviceMemory),Tile{pool:u64,index:u64}}
// True means a new binding is needed; false is an exact, consistent no-op.
fn tile_transition(id:u64,at:u64,pool:u64,index:u64,old:Option<SparsePage>,occupant:Option<(u64,u64)>)->Result<bool>{
    match old{
        Some(SparsePage::Owned(_))=>Err(Error::Invalid),
        Some(SparsePage::Tile{pool:p,index:i}) if p==pool&&i==index=>{
            if occupant==Some((id,at)){Ok(false)}else{Err(Error::Backend)}
        },
        _ if occupant.is_some()=>Err(Error::Invalid),
        _=>Ok(true),
    }
}
struct SparseBuffer{handle:vk::Buffer,size:u64,ty:u32,heap:usize,pages:BTreeMap<u64,SparsePage>}
struct TilePool{memory:vk::DeviceMemory,ty:u32,heap:usize,bytes:u64,mapped:BTreeMap<u64,(u64,u64)>}
struct TileView{handle:vk::Buffer,pool:u64,offset:u64,size:u64,reserved:u64}
struct Heap{open:bool,views:usize,ranges:BTreeMap<u64,(u64,u64)>}
// Nonoverlapping half-open ranges: only the predecessor of end can overlap.
fn placement_conflicts(ranges:&BTreeMap<u64,(u64,u64)>,offset:u64,end:u64)->bool{
    ranges.range(..end).next_back().is_some_and(|(_, &(limit,_))|limit>offset)
}
#[cfg(test)]
mod placement_index_tests{
    use super::*;
    #[test]fn indexed_placement_matches_scan(){
        let mut ranges=BTreeMap::new();
        for i in 0..4096u64{ranges.insert(i*4*PLACEMENT_ALIGN,(i*4*PLACEMENT_ALIGN+PLACEMENT_ALIGN,i));}
        let mut seed=123u32;
        for _ in 0..8192{
            seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let start=(seed as u64%16384)*PLACEMENT_ALIGN;
            let end=start+(1+(seed>>16) as u64%8)*PLACEMENT_ALIGN;
            assert_eq!(placement_conflicts(&ranges,start,end),
                ranges.iter().any(|(&base,&(limit,_))|base<end&&start<limit));
        }
        let base=4*PLACEMENT_ALIGN;
        ranges.remove(&base);
        assert!(!placement_conflicts(&ranges,base,base+PLACEMENT_ALIGN));
        assert!(placement_conflicts(&ranges,0,PLACEMENT_ALIGN));
        assert!(!placement_conflicts(&ranges,PLACEMENT_ALIGN,4*PLACEMENT_ALIGN));
    }
}
// Each image heap owns its nonoverlapping physical extents. The range
// inventory is also the retention count; no separate counter can drift.
struct ImageHeap{memory:vk::DeviceMemory,ty:u32,heap:usize,bytes:u64,open:bool,ranges:BTreeMap<u64,(u64,u64)>}
struct Placed{heap:u64,offset:u64,size:u64,reserved:u64}
const PLACEMENT_ALIGN:u64=65536;
struct Image{handle:vk::Image,view:vk::ImageView,memory:vk::DeviceMemory,width:u32,height:u32,format:vk::Format,texel:u64,allocated:u64,initialized:bool,heap:usize,placement:Option<(u64,u64,u64)>}
#[derive(Clone,Copy)]
enum ImageCommand{Clear(vk::ImageView,u32,u32,[f32;4],bool,vk::Image),Read(vk::Image,vk::Buffer,u64,u32,u32,u32),
    Upload(vk::Image,vk::Buffer,u64,u32,u32,u32,bool),Copy(vk::Image,vk::Image,u32,u32,bool),
    Draw(vk::Image,vk::ImageView,u32,u32,vk::Pipeline,vk::PipelineLayout,[u8;128],[u32;4])}
// Dynamic state reuse is limited to the exact same persistent pipeline.
// A pipeline change or non-draw command resets every tracked value.
#[derive(Clone,Copy,PartialEq,Eq)]
struct DrawState{pipeline:vk::Pipeline,layout:vk::PipelineLayout,extent:[u32;2],rect:[u32;4],push:[u8;128]}
fn draw_reuse(previous:Option<&DrawState>,next:&DrawState)->[bool;4]{
    let Some(p)=previous.filter(|p|p.pipeline==next.pipeline&&p.layout==next.layout)else{return [false;4];};
    [true,p.extent==next.extent,p.rect==next.rect,p.push==next.push]
}
#[cfg(test)]
mod draw_state_tests{
    use super::*;
    use ash::vk::Handle;
    #[test]fn reuse_is_exact_and_resettable(){
        let a=DrawState{pipeline:vk::Pipeline::from_raw(1),layout:vk::PipelineLayout::from_raw(2),extent:[8,8],rect:[0,0,8,8],push:[0;128]};
        assert_eq!(draw_reuse(None,&a),[false;4]);
        assert_eq!(draw_reuse(Some(&a),&a),[true;4]);
        let mut b=a;b.rect[0]=1;b.push[0]=1;
        assert_eq!(draw_reuse(Some(&a),&b),[true,true,false,false]);
        b=a;b.extent[0]=16;
        assert_eq!(draw_reuse(Some(&a),&b),[true,false,true,true]);
        b=a;b.pipeline=vk::Pipeline::from_raw(3);
        assert_eq!(draw_reuse(Some(&a),&b),[false;4]);
        b=a;b.layout=vk::PipelineLayout::from_raw(4);
        assert_eq!(draw_reuse(Some(&a),&b),[false;4]);
    }
}
type NativeCopy=(vk::Buffer,vk::Buffer,vk::BufferCopy);
// Union of half-open ranges; adjacent ranges are merged too. Queries need
// only the last range whose start precedes the requested end.
#[derive(Default)]
struct CopyRanges(BTreeMap<u64,u64>);
impl CopyRanges{
    fn intersects(&self,start:u64,end:u64)->bool{
        self.0.range(..end).next_back().is_some_and(|(_, &last)|last>start)
    }
    fn insert(&mut self,mut start:u64,mut end:u64){
        if let Some((&a,&b))=self.0.range(..=start).next_back(){
            if b>=start{start=a;end=end.max(b);self.0.remove(&a);}
        }
        while let Some((&a,&b))=self.0.range(start..=end).next(){
            end=end.max(b);self.0.remove(&a);
        }
        self.0.insert(start,end);
    }
}
#[derive(Default)]
struct CopyHazards{
    reads:BTreeMap<u64,CopyRanges>,
    writes:BTreeMap<u64,CopyRanges>,
}
impl CopyHazards{
    fn conflicts(&self,src:vk::Buffer,dst:vk::Buffer,r:vk::BufferCopy)->bool{
        use ash::vk::Handle;
        let (a,b)=(src.as_raw(),dst.as_raw());
        let (se,de)=(r.src_offset+r.size,r.dst_offset+r.size);
        self.writes.get(&a).is_some_and(|ranges|ranges.intersects(r.src_offset,se))||
        self.writes.get(&b).is_some_and(|ranges|ranges.intersects(r.dst_offset,de))||
        self.reads.get(&b).is_some_and(|ranges|ranges.intersects(r.dst_offset,de))
    }
    fn record(&mut self,src:vk::Buffer,dst:vk::Buffer,r:vk::BufferCopy){
        use ash::vk::Handle;
        self.reads.entry(src.as_raw()).or_default().insert(r.src_offset,r.src_offset+r.size);
        self.writes.entry(dst.as_raw()).or_default().insert(r.dst_offset,r.dst_offset+r.size);
    }
    fn clear(&mut self){self.reads.clear();self.writes.clear();}
}
// Preserve the exact existing transfer dependency boundaries while grouping
// consecutive independent copies with the same physical buffer pair.
// A shared buffer's source and destination unions therefore cannot overlap.
fn visit_copy_batches(native:&[NativeCopy],indexed:bool,mut visit:impl FnMut(bool,&[NativeCopy])){
    let overlap=|a:u64,an:u64,b:u64,bn:u64|a<b+bn&&b<a+an;
    let (mut first,mut start,mut barrier)=(0,0,false);
    // Keep the low-overhead allocation-free scan for small batches. Large
    // independent batches avoid the quadratic all-prior-record scan.
    let mut ranges=(indexed&&native.len()>64).then(CopyHazards::default);
    for (i,&(src,dst,region)) in native.iter().enumerate(){
        let hazard=if let Some(index)=&ranges{index.conflicts(src,dst,region)}else{
            native[first..i].iter().any(|&(ps,pd,pr)|
                (pd==src&&overlap(pr.dst_offset,pr.size,region.src_offset,region.size))||
                (pd==dst&&overlap(pr.dst_offset,pr.size,region.dst_offset,region.size))||
                (ps==dst&&overlap(pr.src_offset,pr.size,region.dst_offset,region.size)))
        };
        if i!=start&&(hazard||native[start].0!=src||native[start].1!=dst){
            visit(barrier,&native[start..i]);start=i;barrier=false;
        }
        if hazard{
            first=i;barrier=true;
            if let Some(index)=&mut ranges{index.clear();}
        }
        if let Some(index)=&mut ranges{index.record(src,dst,region);}
    }
    if start<native.len(){visit(barrier,&native[start..]);}
}
// Only fuse within one already-proven independent physical-buffer group.
// Both source and destination must be exactly adjacent in the same order.
// Emit discontiguous ranges separately: large Vulkan region arrays can
// impose substantial driver/validation overhead.
fn visit_coalesced_regions(group:&[NativeCopy],mut emit:impl FnMut(vk::BufferCopy)){
    let Some((_,_,mut current))=group.first().copied() else{return;};
    for &(_,_,next) in &group[1..]{
        if current.src_offset.checked_add(current.size)==Some(next.src_offset)&&
            current.dst_offset.checked_add(current.size)==Some(next.dst_offset){
            if let Some(size)=current.size.checked_add(next.size){current.size=size;continue;}
        }
        emit(current);current=next;
    }
    emit(current);
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum CopyPolicy{ScanSingle,IndexedSingle,IndexedMulti,Coalesced}
impl CopyPolicy{
    fn configured()->Result<Self>{
        match std::env::var("WORMHOLE_NATIVE_COPY_POLICY").as_deref(){
            Ok("scan-single")=>Ok(Self::ScanSingle),
            Ok("indexed-single")=>Ok(Self::IndexedSingle),
            Ok("indexed-multi")=>Ok(Self::IndexedMulti),
            Ok("coalesced")|Err(std::env::VarError::NotPresent)=>Ok(Self::Coalesced),
            _=>Err(Error::Invalid),
        }
    }
    fn label(self)->&'static str{match self{
        Self::ScanSingle=>"scan-single",Self::IndexedSingle=>"indexed-single",
        Self::IndexedMulti=>"indexed-multi",Self::Coalesced=>"coalesced",
    }}
}
#[cfg(test)]
mod copy_batch_tests{
    use super::*;
    use ash::vk::Handle;
    fn copy(src:u64,dst:u64,so:u64,doff:u64,size:u64)->NativeCopy{
        (vk::Buffer::from_raw(src),vk::Buffer::from_raw(dst),
         vk::BufferCopy::default().src_offset(so).dst_offset(doff).size(size))
    }
    fn batches(copies:&[NativeCopy])->Vec<(bool,usize)>{
        let mut result=Vec::new();
        visit_copy_batches(copies,true,|barrier,group|result.push((barrier,group.len())));
        result
    }
    #[test]fn groups_independent_copies_and_preserves_hazards(){
        let records=[copy(1,2,0,0,4),copy(1,2,4,4,4),copy(3,4,0,0,4),
                     copy(2,5,0,0,4),copy(2,5,4,4,4),copy(6,5,0,4,4)];
        assert_eq!(batches(&records),[(false,2),(false,1),(true,2),(true,1)]);
        assert_eq!(batches(&[]),[]);
        assert_eq!(batches(&records[..1]),[(false,1)]);
        let war=[copy(1,2,0,0,4),copy(3,1,0,0,4)];
        assert_eq!(batches(&war),[(false,1),(true,1)]);
        let same_buffer=[copy(1,1,0,32,4),copy(1,1,4,36,4),copy(1,1,32,40,4)];
        assert_eq!(batches(&same_buffer),[(false,2),(true,1)]);
    }
    #[test]fn range_index_matches_original_scan(){
        // Deterministic varied buffer pairs and ranges, including same-buffer
        // copies with disjoint ranges. Check every barrier position against
        // the original quadratic scan, not only the number of barriers.
        let overlap=|a:u64,an:u64,b:u64,bn:u64|a<b+bn&&b<a+an;
        let mut seed=0x9e3779b9u32;
        let mut random=||{seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);(seed>>16) as u64};
        for scenario in 0..8{
            let mut records=Vec::new();
            for i in 0..4096u64{
                let src=1+random()%8;let dst=1+random()%8;
                let so=if scenario%2==0{random()%512*4}else{i*16};
                let mut doff=if scenario%2==0{random()%512*4}else{i*16+8};
                let size=4*(1+random()%2);
                if src==dst&&overlap(so,size,doff,size){doff=so+size;}
                records.push(copy(src,dst,so,doff,size));
            }
            let mut first=0;let mut expected=Vec::new();
            for (i,&(src,dst,r)) in records.iter().enumerate(){
                if records[first..i].iter().any(|&(a,b,p)|
                    (b==src&&overlap(p.dst_offset,p.size,r.src_offset,r.size))||
                    (b==dst&&overlap(p.dst_offset,p.size,r.dst_offset,r.size))||
                    (a==dst&&overlap(p.src_offset,p.size,r.dst_offset,r.size))){
                    expected.push(i);first=i;
                }
            }
            let mut actual=Vec::new();let mut offset=0;
            visit_copy_batches(&records,true,|barrier,group|{
                if barrier{actual.push(offset);}
                assert!(group.iter().all(|r|r.0==group[0].0&&r.1==group[0].1));
                offset+=group.len();
            });
            assert_eq!(offset,records.len());assert_eq!(actual,expected);
        }
    }
    #[test]fn merged_ranges_preserve_half_open_boundaries(){
        let mut ranges=CopyRanges::default();
        for (start,end) in [(12,16),(0,4),(4,8),(6,13),(24,28),(20,24)]{ranges.insert(start,end);}
        assert_eq!(ranges.0.iter().map(|(&a,&b)|(a,b)).collect::<Vec<_>>(),[(0,16),(20,28)]);
        assert!(ranges.intersects(15,16));assert!(!ranges.intersects(16,20));
        assert!(ranges.intersects(19,21));assert!(!ranges.intersects(28,32));
    }
    #[test]fn coalescing_preserves_exact_bytes_and_hazard_boundaries(){
        let records=[copy(1,2,0,16,4),copy(1,2,4,20,4),
            copy(1,2,8,32,4),copy(1,2,12,36,4),
            copy(2,1,16,0,4),copy(2,1,20,4,4),
            copy(1,1,0,64,4),copy(1,1,4,68,4)];
        let mut actual=Vec::new();
        visit_copy_batches(&records,true,|barrier,group|{
            let mut first=true;
            visit_coalesced_regions(group,|r|{
                actual.push((barrier&&first,group[0].0,group[0].1,r.src_offset,r.dst_offset,r.size));first=false;
            });
        });
        let mut expected=Vec::new();
        for (barrier,src,dst,so,doff,size) in actual{
            for i in 0..size/4{expected.push((barrier&&i==0,src,dst,so+i*4,doff+i*4,4));}
        }
        let mut original=Vec::new();
        visit_copy_batches(&records,false,|barrier,group|{
            for (i,&(src,dst,r)) in group.iter().enumerate(){original.push((barrier&&i==0,src,dst,r.src_offset,r.dst_offset,r.size));}
        });
        assert_eq!(expected,original);
        let contiguous:Vec<_>=(0..4096).map(|i|copy(1,2,i*4,i*4,4)).collect();
        let mut merged=Vec::new();
        visit_coalesced_regions(&contiguous,|r|merged.push((r.src_offset,r.dst_offset,r.size)));
        assert_eq!(merged,[(0,0,16384)]);
        let gapped=[copy(1,2,0,0,4),copy(1,2,4,8,4),copy(1,2,12,12,4)];
        let mut count=0;visit_coalesced_regions(&gapped,|_|count+=1);assert_eq!(count,3);
    }
    #[test]fn large_independent_batch_collapses_to_one_call(){
        let records:Vec<_>=(0..4096).map(|i|copy(1,2,i*4,i*4,4)).collect();
        assert_eq!(batches(&records),[(false,4096)]);
    }
}
type NativeDispatch=(vk::Pipeline,vk::PipelineLayout,vk::DescriptorSet,u32,[u8;128]);
// Only consecutive dispatches with identical pipeline and layout can
// reuse push state here. A new recording group always starts unbound.
fn same_compute_push(previous:Option<&NativeDispatch>,next:&NativeDispatch)->bool{
    previous.is_some_and(|p|p.0==next.0&&p.1==next.1&&p.4==next.4)
}
#[cfg(test)]
mod compute_record_state_tests{
    use super::*;
    use ash::vk::Handle;
    #[test]fn push_reuse_requires_exact_pipeline_layout_and_bytes(){
        let a=(vk::Pipeline::from_raw(1),vk::PipelineLayout::from_raw(2),vk::DescriptorSet::from_raw(3),0,[0;128]);
        let mut b=a;b.3=256;
        assert!(!same_compute_push(None,&a));
        assert!(same_compute_push(Some(&a),&b));
        b.4[127]=1;
        assert!(!same_compute_push(Some(&a),&b));
        b=a;b.1=vk::PipelineLayout::from_raw(4);
        assert!(!same_compute_push(Some(&a),&b));
        b=a;b.0=vk::Pipeline::from_raw(5);
        assert!(!same_compute_push(Some(&a),&b));
        let mut previous=None;
        let batch=[a,a,a,b,b,a];
        let mut writes=0;
        for next in &batch{
            if !same_compute_push(previous,next){writes+=1;}
            previous=Some(next);
        }
        assert_eq!(writes,3);
    }
}
type RootData=(u64,[u8;128]);
enum OrderedGroup{
    Copy(Vec<NativeCopy>),Compute(Vec<NativeDispatch>),Image(Vec<ImageCommand>),
}
// Idle objects have no guest handle. Retain only a small bounded FIFO of
// recently retired identities; taking a hit transfers exclusive ownership.
struct IdlePipelines<K,V>{limit:usize,entries:VecDeque<(K,V)>}
// Keep timing opt-in: no clock sampling or per-request profiling output
// during ordinary execution. Separate shader resolution and driver create.
fn pipeline_timing(enabled:bool)->Option<std::time::Instant>{
    enabled.then(std::time::Instant::now)
}
fn report_pipeline_timing(start:Option<std::time::Instant>,kind:&str,stage:&str){
    if let Some(start)=start{
        println!("V06 PIPELINE_TIMING kind={kind} stage={stage} elapsed_ns={}",start.elapsed().as_nanos());
    }
}
impl<K:Eq,V> IdlePipelines<K,V>{
    fn new(limit:usize)->Self{Self{limit,entries:VecDeque::new()}}
    fn len(&self)->usize{self.entries.len()}
    fn take(&mut self,key:&K)->Option<V>{
        let index=self.entries.iter().position(|(k,_)|k==key)?;
        self.entries.remove(index).map(|(_,value)|value)
    }
    fn retire(&mut self,key:K,value:V){
        if self.limit==0{return;}
        debug_assert!(!self.entries.iter().any(|(k,_)|k==&key));
        if self.entries.len()==self.limit{self.entries.pop_front();}
        self.entries.push_back((key,value));
    }
    fn evict_oldest(&mut self){self.entries.pop_front();}
    fn clear(&mut self){self.entries.clear();}
}
#[cfg(test)]
mod idle_pipeline_tests{
    use super::*;
    #[test]fn bounded_fifo_and_exclusive_reactivation(){
        let mut idle=IdlePipelines::new(2);
        idle.retire(1,10);idle.retire(2,20);
        assert_eq!(idle.take(&1),Some(10));
        assert_eq!(idle.take(&1),None);
        idle.retire(1,11);idle.retire(3,30);
        assert_eq!(idle.take(&2),None);
        assert_eq!(idle.len(),2);
        idle.evict_oldest();
        assert_eq!(idle.take(&1),None);
        assert_eq!(idle.take(&3),Some(30));
        assert_eq!(idle.len(),0);
    }
    #[test]fn disabled_and_drop_boundaries(){
        use std::{cell::Cell,rc::Rc};
        struct Probe(Rc<Cell<usize>>);
        impl Drop for Probe{fn drop(&mut self){self.0.set(self.0.get()+1);}}
        let drops=Rc::new(Cell::new(0));
        let mut disabled=IdlePipelines::new(0);
        disabled.retire(1,Probe(drops.clone()));
        assert_eq!(drops.get(),1);
        let mut idle=IdlePipelines::new(1);
        idle.retire(1,Probe(drops.clone()));idle.retire(2,Probe(drops.clone()));
        assert_eq!(drops.get(),2);
        let live=idle.take(&2).unwrap();idle.clear();assert_eq!(drops.get(),2);
        drop(live);assert_eq!(drops.get(),3);
    }
}
// The Store owns the queue's timeline during persistent operations. A
// successful wait proves completion; an issued ticket alone never does.
// Context's independent batch backend invalidates the cached observation
// before handing the same semaphore to another producer.
#[derive(Debug)]
struct TimelineProgress{completed:Option<u64>,pending:Option<u64>}
impl TimelineProgress{
    fn new()->Self{Self{completed:None,pending:None}}
    fn observe(&mut self,value:u64)->Result<()>{
        if self.pending.is_some()||self.completed.is_some_and(|old|value<old){return Err(Error::Backend);}
        self.completed=Some(value);Ok(())
    }
    fn next(&self)->Result<(u64,u64)>{
        if self.pending.is_some(){return Err(Error::Backend);}
        let current=self.completed.ok_or(Error::Backend)?;
        Ok((current,current.checked_add(1).ok_or(Error::Backend)?))
    }
    fn issued(&mut self,ticket:u64){debug_assert_eq!(self.next().ok().map(|(_,n)|n),Some(ticket));self.pending=Some(ticket);}
    fn finish(&mut self){if let Some(ticket)=self.pending.take(){self.completed=Some(ticket);}}
    fn needs_wait(&self,ticket:u64)->Result<bool>{
        let current=self.completed.ok_or(Error::Backend)?;
        if ticket==0||ticket>self.pending.unwrap_or(current){return Err(Error::Invalid);}
        Ok(ticket>current)
    }
}
#[cfg(test)]
mod timeline_progress_tests{
    use super::*;
    #[test]fn issued_tickets_are_not_completed(){
        let mut p=TimelineProgress::new();
        assert!(p.next().is_err());p.observe(1).unwrap();
        assert_eq!(p.next().unwrap(),(1,2));p.issued(2);
        assert!(p.next().is_err());assert!(p.observe(2).is_err());
        assert!(!p.needs_wait(1).unwrap());assert!(p.needs_wait(2).unwrap());
        assert!(p.needs_wait(0).is_err());assert!(p.needs_wait(3).is_err());
        p.finish();assert!(!p.needs_wait(2).unwrap());assert_eq!(p.next().unwrap(),(2,3));
        assert!(p.observe(1).is_err());
        p.completed=None;assert!(p.next().is_err());p.observe(7).unwrap();
        assert_eq!(p.next().unwrap(),(7,8));assert!(!p.needs_wait(2).unwrap());
        p.observe(u64::MAX).unwrap();assert!(p.next().is_err());
    }
}
// Physical-device format properties and limits are immutable for this
// device. Query supported color formats once, not for each texture/PSO.
const COLOR_FORMATS:[(u32,vk::Format,u64);6]=[
    (10,vk::Format::R16G16B16A16_SFLOAT,8),
    (24,vk::Format::A2B10G10R10_UNORM_PACK32,4),
    (28,vk::Format::R8G8B8A8_UNORM,4),
    (29,vk::Format::R8G8B8A8_SRGB,4),
    (87,vk::Format::B8G8R8A8_UNORM,4),
    (91,vk::Format::B8G8R8A8_SRGB,4),
];
fn color_capabilities(mut properties:impl FnMut(vk::Format)->vk::FormatFeatureFlags)->u8{
    let required=vk::FormatFeatureFlags::COLOR_ATTACHMENT|vk::FormatFeatureFlags::TRANSFER_SRC|vk::FormatFeatureFlags::TRANSFER_DST;
    COLOR_FORMATS.iter().enumerate().fold(0,|mask,(i,&(_,format,_))|
        if properties(format).contains(required){mask|(1u8<<i)}else{mask})
}
fn supported_color_format(mask:u8,dxgi:u32)->Result<(vk::Format,u64)>{
    let (i,&(_,format,texel))=COLOR_FORMATS.iter().enumerate().find(|(_,entry)|entry.0==dxgi).ok_or(Error::Invalid)?;
    if mask&(1u8<<i)==0{return Err(Error::Invalid);}
    Ok((format,texel))
}
#[cfg(test)]
mod color_capability_tests{
    use super::*;
    #[test]fn cached_formats_preserve_exact_device_support(){
        let required=vk::FormatFeatureFlags::COLOR_ATTACHMENT|vk::FormatFeatureFlags::TRANSFER_SRC|vk::FormatFeatureFlags::TRANSFER_DST;
        let mut calls=0;
        let mask=color_capabilities(|format|{
            calls+=1;
            if format==vk::Format::R8G8B8A8_UNORM||format==vk::Format::R16G16B16A16_SFLOAT{required}
            else{required&!vk::FormatFeatureFlags::TRANSFER_DST}
        });
        assert_eq!(calls,6);
        for _ in 0..4096{
            assert_eq!(supported_color_format(mask,28).unwrap(),(vk::Format::R8G8B8A8_UNORM,4));
            assert_eq!(supported_color_format(mask,10).unwrap(),(vk::Format::R16G16B16A16_SFLOAT,8));
            for code in [0,24,29,87,91,255]{assert!(supported_color_format(mask,code).is_err());}
        }
        assert_eq!(calls,6);
    }
}
// Configuration is fixed for the lifetime of a device/session, matching
// the guest provider's feature snapshot. Never consult or allocate an
// environment string during a resource or shader-table operation.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct SessionPolicy{residency:bool,buffer_tables:bool,inline_roots:bool}
impl SessionPolicy{
    fn read(mut enabled:impl FnMut(&str)->bool)->Self{
        Self{residency:enabled("WORMHOLE_NATIVE_RESIDENCY"),
            buffer_tables:enabled("WORMHOLE_NATIVE_BUFFER_TABLES"),
            inline_roots:enabled("WORMHOLE_NATIVE_INLINE_ROOTS")}
    }
}
#[cfg(test)]
mod session_policy_tests{
    use super::*;
    #[test]fn flags_are_independent_and_read_once(){
        let mut calls=0;
        let policy=SessionPolicy::read(|key|{calls+=1;key!="WORMHOLE_NATIVE_RESIDENCY"});
        assert_eq!(calls,3);
        for _ in 0..4096{
            assert!(policy.buffer_tables&&policy.inline_roots&&!policy.residency);
        }
        assert_eq!(calls,3);
        assert_eq!(SessionPolicy::read(|_|false),SessionPolicy{residency:false,buffer_tables:false,inline_roots:false});
    }
}
pub(crate) struct Store{
    presenter:Option<crate::presentation::Presenter>,present_loaders:Option<crate::presentation::Loaders>,family:u32,
    device:Device,instance:Instance,physical:vk::PhysicalDevice,cache:Option<vk::PipelineCache>,pipeline_timings:bool,graphics:bool,bda:bool,translated:bool,props:vk::PhysicalDeviceMemoryProperties,max_image_dimension:u32,max_buffer_size:u64,software:bool,color_mask:u8,policy:SessionPolicy,
    library:Option<crate::programs::Library>,compute_library:Option<crate::programs::ComputeLibrary>,compute:BTreeMap<crate::programs::ComputeIdentity,(crate::gpu::PersistentCompute,usize)>,compute_handles:BTreeMap<u64,crate::programs::ComputeIdentity>,pipelines:BTreeMap<(usize,u32),(crate::gpu::PersistentGraphics,usize)>,graphics_handles:BTreeMap<u64,(usize,u32)>,idle_compute:IdlePipelines<crate::programs::ComputeIdentity,crate::gpu::PersistentCompute>,idle_graphics:IdlePipelines<(usize,u32),crate::gpu::PersistentGraphics>,
    queue:vk::Queue,timeline:vk::Semaphore,pool:vk::CommandPool,cb:vk::CommandBuffer,progress:TimelineProgress,copy_policy:CopyPolicy,
    live:BTreeMap<u64,Buffer>,heaps:BTreeMap<u64,Heap>,placed:BTreeMap<u64,Placed>,table_snapshots:BTreeMap<u64,(u64,u64,u64,crate::recycle::Allocation)>,images:BTreeMap<u64,Image>,image_heaps:BTreeMap<u64,ImageHeap>,evicted:BTreeMap<u64,Vec<u8>>,evicted_bytes:u64,residency_refs:BTreeMap<u64,u32>,next:u64,logical:u64,allocated:u64,max_count:usize,logical_limit:u64,allocation_limit:u64,resource_limit:u64,heap_usage:[u64;16],heap_limits:[u64;16],sparse_enabled:bool,sparse_limit:u64,sparse:BTreeMap<u64,SparseBuffer>,sparse_pages:usize,tile_pools:BTreeMap<u64,TilePool>,tile_views:BTreeMap<u64,TileView>,live_reserve:Option<u64>,arena_capacity:Option<u64>,arena:Option<DeviceArena>,audit_memory:bool,
}
impl Store{
    pub(crate) fn new(instance:&Instance,device:&Device,physical:vk::PhysicalDevice,family:u32,queue:vk::Queue,timeline:vk::Semaphore,cache:Option<vk::PipelineCache>,graphics:bool,bda:bool,translated:bool,sparse_enabled:bool,present_loaders:Option<crate::presentation::Loaders>)->Result<Self>{
        let props=unsafe{instance.get_physical_device_memory_properties(physical)};
        let physical_props=unsafe{instance.get_physical_device_properties(physical)};
        let physical_limits=physical_props.limits;
        let mut v13=vk::PhysicalDeviceVulkan13Properties::default();
        {
            let mut out=vk::PhysicalDeviceProperties2::default().push_next(&mut v13);
            unsafe{instance.get_physical_device_properties2(physical,&mut out);}
        }
        let max_buffer_size=v13.max_buffer_size;
        let software=physical_props.device_type==vk::PhysicalDeviceType::CPU&&std::env::var_os("WORMHOLE_REQUIRE_CPU").is_some();
        let color_mask=color_capabilities(|format|unsafe{instance.get_physical_device_format_properties(physical,format)}.optimal_tiling_features);
        let runtime=runtime_budget()?;
        let max_image_dimension=physical_limits.max_image_dimension2_d.min(if runtime.is_some(){16384}else{2048});
        let policy=SessionPolicy::read(|name|std::env::var(name).as_deref()==Ok("1"));
        let copy_policy=CopyPolicy::configured()?;
        println!("V06 COPY_POLICY {}",copy_policy.label());
        let reuse=std::env::var("WORMHOLE_NATIVE_PIPELINE_IDLE_CACHE").as_deref()==Ok("1");
        let arena_capacity=match std::env::var("WORMHOLE_NATIVE_GPU_ARENA_MIB"){
            Ok(s)=>{let n=s.parse::<u64>().ok().filter(|n|(16..=4095).contains(n)).ok_or(Error::Invalid)?*MIB;
                if !bda||runtime.is_none_or(|budget|n>=budget){return Err(Error::Invalid);}Some(n)},
            Err(std::env::VarError::NotPresent)=>None,Err(_)=>return Err(Error::Invalid),
        };
        let max_count=if runtime.is_some(){physical_limits.max_memory_allocation_count.saturating_sub(64).min(16384)}else{physical_limits.max_memory_allocation_count.min(64)} as usize;
        let logical_limit=runtime.unwrap_or(MAX_BYTES);
        let physical_default=runtime.unwrap_or(MAX_ALLOCATED);
        let allocation_limit=match std::env::var("WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB"){
            Ok(s)=>s.parse::<u64>().ok().filter(|n|*n>=1&&*n<=physical_default/MIB).ok_or(Error::Invalid)?*MIB,
            Err(std::env::VarError::NotPresent)=>physical_default,Err(_)=>return Err(Error::Invalid),
        };
        if arena_capacity.is_some_and(|n|n>allocation_limit||n>max_buffer_size){return Err(Error::Invalid);}
        if allocation_limit!=physical_default{println!("V02K PHYSICAL_CAP bytes={allocation_limit} logical={logical_limit}");}
        let resource_limit=if runtime.is_some(){MAX_RUNTIME_RESOURCE.min(logical_limit)}else{MAX_BYTES};
        let sparse_limit=if runtime.is_some(){resource_limit}else{4*MIB};
        // Runtime sessions use live pressure information when supported.
        // An explicit reserve requests the extension even in smoke mode;
        // fail rather than pretend that live accounting is available.
        let requested_reserve=match std::env::var("WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB"){
            Ok(s)=>Some(s.parse::<u64>().ok().filter(|n|*n<=1024).ok_or(Error::Invalid)?*MIB),
            Err(std::env::VarError::NotPresent)=>None,Err(_)=>return Err(Error::Invalid),
        };
        let has_budget=if runtime.is_some()||requested_reserve.is_some(){
            unsafe{instance.enumerate_device_extension_properties(physical)?}.iter()
                .any(|e|unsafe{std::ffi::CStr::from_ptr(e.extension_name.as_ptr())}==ash::ext::memory_budget::NAME)
        }else{false};
        if requested_reserve.is_some()&&!has_budget{return Err(Error::Invalid);}
        let live_reserve=if has_budget{Some(requested_reserve.unwrap_or(64*MIB))}else{None};
        if runtime.is_some()||requested_reserve.is_some(){
            println!("V02K BUDGET source={} reserve={}",if has_budget{"extension_live"}else{"static_fallback"},live_reserve.unwrap_or(0));
        }
        let mut heap_limits=[0;16];
        for (i,h) in props.memory_heaps[..props.memory_heap_count as usize].iter().enumerate(){
            // Static capacity guard, not a live system-wide memory budget.
            heap_limits[i]=if runtime.is_some(){(h.size-h.size/4).min(allocation_limit)}else{h.size.min(allocation_limit)};
        }
        if runtime.is_some(){println!("V06 RUNTIME_BUDGET bytes={allocation_limit} resource_limit={resource_limit} allocation_count={max_count}");}
        let pool=unsafe{device.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family).flags(vk::CommandPoolCreateFlags::TRANSIENT),None)?};
        let cb=match unsafe{device.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1))}{
            Ok(v)=>v[0],Err(e)=>{unsafe{device.destroy_command_pool(pool,None)};return Err(e.into());}
        };
        Ok(Self{presenter:None,present_loaders,family,device:device.clone(),instance:instance.clone(),physical,cache,pipeline_timings:std::env::var("WORMHOLE_NATIVE_PIPELINE_TIMINGS").as_deref()==Ok("1"),graphics,bda,translated,library:None,compute_library:None,compute:BTreeMap::new(),compute_handles:BTreeMap::new(),pipelines:BTreeMap::new(),graphics_handles:BTreeMap::new(),idle_compute:IdlePipelines::new(if reuse{2}else{0}),idle_graphics:IdlePipelines::new(if reuse{4}else{0}),props,max_image_dimension,max_buffer_size,software,color_mask,policy,queue,timeline,pool,cb,progress:TimelineProgress::new(),copy_policy,live:BTreeMap::new(),heaps:BTreeMap::new(),placed:BTreeMap::new(),table_snapshots:BTreeMap::new(),images:BTreeMap::new(),image_heaps:BTreeMap::new(),evicted:BTreeMap::new(),evicted_bytes:0,residency_refs:BTreeMap::new(),next:1,logical:0,allocated:0,max_count,logical_limit,allocation_limit,resource_limit,heap_usage:[0;16],heap_limits,sparse_enabled,sparse_limit,sparse:BTreeMap::new(),sparse_pages:0,tile_pools:BTreeMap::new(),tile_views:BTreeMap::new(),live_reserve,arena_capacity,arena:None,audit_memory:std::env::var("WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING").as_deref()==Ok("1")})
    }
    fn allocation_slots(&self)->usize{
        self.live.len()+self.images.len()+self.image_heaps.len()+self.evicted.len()+self.sparse.len()+self.sparse_pages+self.tile_pools.len()+self.tile_views.len()+usize::from(self.arena.is_some())
    }
    // Independent inventory oracle, enabled only in qualification runs.
    // Count physical backing once, not once per placed view or tile alias.
    pub(crate) fn audit_memory_accounting(&self)->Result<()>{
        if !self.audit_memory{return Ok(());}
        let mut logical=0u64;let mut heaps=[0u64;16];let mut pages=0usize;
        let mut charge=|heap:usize,bytes:u64|->Result<()>{
            let value=heaps.get_mut(heap).ok_or(Error::Backend)?;
            *value=value.checked_add(bytes).ok_or(Error::Backend)?;Ok(())
        };
        let mut add_logical=|bytes:u64|->Result<()>{
            logical=logical.checked_add(bytes).ok_or(Error::Backend)?;Ok(())
        };
        if let Some(arena)=&self.arena{charge(arena.backing.heap,arena.backing.allocated)?;}
        for b in self.live.values(){add_logical(b.size)?;charge(b.heap,b.allocated)?;}
        for &(_,_,_,slot) in self.table_snapshots.values(){add_logical(slot.size)?;}
        let mut evicted=0u64;
        for bytes in self.evicted.values(){
            let size=bytes.len() as u64;
            add_logical(size)?;evicted=evicted.checked_add(size).ok_or(Error::Backend)?;
        }
        for b in self.sparse.values(){
            add_logical(b.size)?;
            for page in b.pages.values(){
                if matches!(page,SparsePage::Owned(_)){
                    pages=pages.checked_add(1).ok_or(Error::Backend)?;
                    charge(b.heap,PLACEMENT_ALIGN)?;
                }
            }
        }
        for p in self.tile_pools.values(){add_logical(p.bytes)?;charge(p.heap,p.bytes)?;}
        for p in self.image_heaps.values(){add_logical(p.bytes)?;charge(p.heap,p.bytes)?;}
        for img in self.images.values(){
            if img.placement.is_none(){
                add_logical(u64::from(img.width)*u64::from(img.height)*img.texel)?;
                charge(img.heap,img.allocated)?;
            }
        }
        let physical=heaps.iter().try_fold(0u64,|sum,&n|sum.checked_add(n).ok_or(Error::Backend))?;
        if logical!=self.logical||physical!=self.allocated||heaps!=self.heap_usage||
            evicted!=self.evicted_bytes||pages!=self.sparse_pages||self.allocation_slots()>self.max_count{
            eprintln!("V02 MEMORY ACCOUNTING MISMATCH logical={logical}/{} physical={physical}/{} pages={pages}/{}",self.logical,self.allocated,self.sparse_pages);
            return Err(Error::Backend);
        }
        Ok(())
    }
    fn check_allocation(&self,size:u64,ty:u32)->Result<usize>{
        let heap=self.props.memory_types[ty as usize].heap_index as usize;
        if self.allocated.checked_add(size).ok_or(Error::Limit)?>self.allocation_limit||
            self.heap_usage[heap].checked_add(size).ok_or(Error::Limit)?>self.heap_limits[heap]{return Err(Error::Limit);}
        if let Some(reserve)=self.live_reserve{
            let mut budget=vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
            {
                let mut out=vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
                unsafe{self.instance.get_physical_device_memory_properties2(self.physical,&mut out);}
            }
            let cap=budget.heap_budget[heap].min(self.props.memory_heaps[heap].size);
            let free=live_headroom(cap,budget.heap_usage[heap],self.heap_usage[heap],reserve);
            if size>free{
                println!("V02K PRESSURE_REJECT heap={heap} requested={size} headroom={free} budget={cap} driver_usage={} accounted={} reserve={reserve}",budget.heap_usage[heap],self.heap_usage[heap]);
                return Err(Error::Limit);
            }
        }
        Ok(heap)
    }
    // Never relocate or evict live resources: the 32-bit console aperture
    // and GPU addresses must remain stable. Only release an empty arena.
    fn trim_idle_arena(&mut self)->Result<bool>{
        if !self.arena.as_ref().is_some_and(|a|a.ranges.idle_except(a.reservation)){return Ok(false);}
        self.drain()?;
        let a=self.arena.as_ref().ok_or(Error::Backend)?;
        let allocated=self.allocated.checked_sub(a.backing.allocated).ok_or(Error::Backend)?;
        let usage=self.heap_usage[a.backing.heap].checked_sub(a.backing.allocated).ok_or(Error::Backend)?;
        let a=self.arena.take().ok_or(Error::Backend)?;
        unsafe{a.backing.free_owned(&self.device);}
        self.allocated=allocated;self.heap_usage[a.backing.heap]=usage;
        println!("V02L ARENA_TRIM bytes={} heap={}",a.backing.allocated,a.backing.heap);
        Ok(true)
    }
    fn admit_allocation(&mut self,size:u64,ty:u32)->Result<usize>{
        match self.check_allocation(size,ty){
            Err(Error::Limit)=>{if self.trim_idle_arena()?{self.check_allocation(size,ty)}else{Err(Error::Limit)}},
            result=>result,
        }
    }
    // Limited to direct host-coherent transfer buffers with no exposed
    // device address. Keep the logical handle and bytes across eviction.
    fn release_physical_buffer(&mut self,b:Buffer){
        unsafe{b.free_owned(&self.device);}
        self.allocated-=b.allocated;self.heap_usage[b.heap]-=b.allocated;
    }
    pub(crate) fn buffer_residency(&mut self,ids:&[u64],make:bool)->Result<()>{
        if ids.is_empty(){return Ok(());}
        if self.bda||!self.policy.residency||ids.len()>64{return Err(Error::Invalid);}
        self.drain()?;
        let mut unique=std::collections::BTreeSet::new();
        let mut transitions=Vec::new();
        let mut snapshot_bytes=self.evicted_bytes;
        for &id in ids{
            if !unique.insert(id)||self.heaps.contains_key(&id){return Err(Error::Invalid);}
            let evicted=self.evicted.get(&id);
            let b=self.live.get(&id);
            let size=match (b,evicted){
                (Some(b),None) if b.arena_slot.is_none()&&b.address==0=>b.size,
                (None,Some(bytes))=>bytes.len() as u64,
                _=>return Err(Error::Invalid),
            };
            let old=self.residency_refs.get(&id).copied().unwrap_or(if evicted.is_some(){0}else{1});
            if (old==0)!=evicted.is_some(){return Err(Error::Backend);}
            let new=if make{old.checked_add(1).ok_or(Error::Limit)?}else{old.checked_sub(1).ok_or(Error::Invalid)?};
            if new==0{
                snapshot_bytes=snapshot_bytes.checked_add(size).ok_or(Error::Limit)?;
                if snapshot_bytes>16*MIB{return Err(Error::Limit);}
            }
            transitions.push((id,old,new,size));
        }
        if make{
            let mut staged:Vec<(u64,Buffer)>=Vec::new();
            for &(id,old,_,size) in &transitions{
                if old!=0{continue;}
                let result=(||->Result<Buffer>{
                    // This private staging buffer is never published until its
                    // entire saved contents have been copied successfully.
                    let b=self.allocate_backing(size,false,false)?;
                    let copied=(||->Result<()>{
                        let bytes=self.evicted.get(&id).ok_or(Error::Backend)?;
                        if bytes.len() as u64!=b.size{return Err(Error::Backend);}
                        let ptr=b.mapping()?;
                        unsafe{std::ptr::copy_nonoverlapping(bytes.as_ptr(),ptr,bytes.len());}
                        Ok(())
                    })();
                    if let Err(e)=copied{unsafe{b.free_owned(&self.device);}return Err(e);}
                    self.allocated+=b.allocated;self.heap_usage[b.heap]+=b.allocated;
                    Ok(b)
                })();
                match result{
                    Ok(b)=>staged.push((id,b)),
                    Err(e)=>{println!("V02L RESIDENT_RESTORE_ROLLBACK staged={}",staged.len());for (_,b) in staged{self.release_physical_buffer(b);}return Err(e);}
                }
            }
            for (id,b) in staged{
                let bytes=self.evicted.remove(&id).ok_or(Error::Backend)?;
                self.evicted_bytes-=bytes.len() as u64;self.live.insert(id,b);
                println!("V02L RESIDENT_RESTORE id={id}");
            }
        }else{
            // Read every snapshot before freeing any allocation. Invalid
            // input, snapshot allocation failure or map failure leaves all
            // object states unchanged.
            let mut staged=Vec::new();
            for &(id,_,new,size) in &transitions{
                if new!=0{continue;}
                let b=self.live.get(&id).ok_or(Error::Backend)?;
                let mut bytes=Vec::new();
                bytes.try_reserve_exact(size as usize).map_err(|_|Error::Limit)?;
                bytes.resize(size as usize,0u8);
                let ptr=b.mapping()?;
                unsafe{std::ptr::copy_nonoverlapping(ptr,bytes.as_mut_ptr(),bytes.len());}
                staged.push((id,bytes));
            }
            for (id,bytes) in staged{
                let b=self.live.remove(&id).ok_or(Error::Backend)?;
                println!("V02L RESIDENT_EVICT id={id} bytes={} physical={}",bytes.len(),b.allocated);
                self.release_physical_buffer(b);self.evicted_bytes+=bytes.len() as u64;self.evicted.insert(id,bytes);
            }
        }
        debug_assert_eq!(self.evicted_bytes,self.evicted.values().map(|b|b.len() as u64).sum::<u64>());
        for (id,_,new,_) in transitions{
            if new==1{self.residency_refs.remove(&id);}else{self.residency_refs.insert(id,new);}
        }
        Ok(())
    }
    pub(crate) fn create(&mut self,size:u64)->Result<u64>{self.allocate(size,false,self.resource_limit)}
    fn allocate_backing(&mut self,size:u64,local:bool,zero:bool)->Result<Buffer>{
        if size==0||size>self.max_buffer_size{return Err(Error::Limit);}
        let d=self.device.clone();
        let mut usage=vk::BufferUsageFlags::TRANSFER_SRC|vk::BufferUsageFlags::TRANSFER_DST;
        if self.bda{usage|=vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS|vk::BufferUsageFlags::STORAGE_BUFFER;}
        let handle=unsafe{d.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE),None)?};
        let mut memory=vk::DeviceMemory::null();
        let result=(||->Result<(u64,usize)>{
            let mut dedicated=vk::MemoryDedicatedRequirements::default();
            let req={
                let mut out=vk::MemoryRequirements2::default().push_next(&mut dedicated);
                unsafe{d.get_buffer_memory_requirements2(&vk::BufferMemoryRequirementsInfo2::default().buffer(handle),&mut out);}
                out.memory_requirements
            };
            let flags=if local{vk::MemoryPropertyFlags::DEVICE_LOCAL}else{vk::MemoryPropertyFlags::HOST_VISIBLE|vk::MemoryPropertyFlags::HOST_COHERENT};
            let compatible=|i:u32|req.memory_type_bits&(1<<i)!=0&&self.props.memory_types[i as usize].property_flags.contains(flags);
            let ty=if local{(0..self.props.memory_type_count).find(|&i|compatible(i)&&!self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE))}else{None}
                .or_else(||(0..self.props.memory_type_count).find(|&i|compatible(i))).ok_or(Error::Backend)?;
            let heap=self.admit_allocation(req.size,ty)?;
            let mut dedicated_info=vk::MemoryDedicatedAllocateInfo::default().buffer(handle);
            let mut alloc=vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty);
            let mut address_flags=vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
            if self.bda{alloc=alloc.push_next(&mut address_flags);}
            if dedicated.requires_dedicated_allocation==vk::TRUE{alloc=alloc.push_next(&mut dedicated_info);}
            memory=unsafe{d.allocate_memory(&alloc,None)?};
            unsafe{d.bind_buffer_memory(handle,memory,0)?;}
            Ok((req.size,heap))
        })();
        let (allocated,heap)=match result{Ok(n)=>n,Err(e)=>{unsafe{d.destroy_buffer(handle,None);if memory!=vk::DeviceMemory::null(){d.free_memory(memory,None);}}return Err(e);}};
        let address=if self.bda{unsafe{d.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(handle))}}else{0};
        if self.bda&&address==0{unsafe{d.destroy_buffer(handle,None);d.free_memory(memory,None);}return Err(Error::Backend);}
        let mapped=if local{None}else{
            let ptr=match unsafe{d.map_memory(memory,0,vk::WHOLE_SIZE,vk::MemoryMapFlags::empty())}{
                Ok(ptr)=>ptr,Err(e)=>{unsafe{d.destroy_buffer(handle,None);d.free_memory(memory,None);}return Err(e.into());}
            };
            let ptr=match std::ptr::NonNull::new(ptr.cast::<u8>()){
                Some(ptr)=>ptr,None=>{unsafe{d.unmap_memory(memory);d.destroy_buffer(handle,None);d.free_memory(memory,None);}return Err(Error::Backend);}
            };
            if zero{unsafe{std::ptr::write_bytes(ptr.as_ptr(),0,size as usize);}}
            Some(ptr)
        };
        Ok(Buffer{handle,memory,size,allocated,address,heap,offset:0,arena_slot:None,mapped})
    }
    fn ensure_arena(&mut self)->Result<()>{
        if self.arena.is_some(){return Ok(());}
        let capacity=self.arena_capacity.ok_or(Error::Invalid)?;
        let mut ranges=crate::recycle::Arena::new(capacity).map_err(|_|Error::Invalid)?;
        // Offset zero remains reserved for null; keep all exposed root
        // addresses within the 32-bit console aperture.
        let reservation=ranges.allocate(PLACEMENT_ALIGN,PLACEMENT_ALIGN).map_err(|_|Error::Limit)?;
        let backing=self.allocate_backing(capacity,true,false)?;
        // Validate the full address aperture before publishing the backing.
        // Subsequent suballocation cannot overflow after changing the range index.
        if backing.address.checked_add(capacity-1).is_none(){
            unsafe{backing.free_owned(&self.device);}
            return Err(Error::Backend);
        }
        self.allocated+=backing.allocated;self.heap_usage[backing.heap]+=backing.allocated;
        println!("V06 GPU_ARENA_CREATE bytes={capacity} allocated={} heap={}",backing.allocated,backing.heap);
        self.arena=Some(DeviceArena{backing,ranges,reservation});Ok(())
    }
    fn allocate(&mut self,size:u64,local:bool,limit:u64)->Result<u64>{
        if size==0||size%4!=0{return Err(Error::Invalid);}
        let first_arena=local&&self.arena_capacity.is_some()&&self.arena.is_none();
        let slots=1+usize::from(first_arena);
        if size>limit||self.logical.checked_add(size).ok_or(Error::Limit)?>self.logical_limit||
            !slots_fit(self.allocation_slots(),slots,self.max_count){return Err(Error::Limit);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let buffer=if local&&self.arena_capacity.is_some(){
            // Reject a request that cannot fit before reserving the arena.
            if size>self.arena_capacity.ok_or(Error::Invalid)?.saturating_sub(PLACEMENT_ALIGN){return Err(Error::Limit);}
            self.ensure_arena()?;
            let a=self.arena.as_mut().ok_or(Error::Backend)?;
            let slot=a.ranges.allocate(size,PLACEMENT_ALIGN).map_err(|_|{
                let (free,largest,extents)=a.ranges.free_extent_stats(PLACEMENT_ALIGN);
                println!("V02L ARENA_RANGE_REJECT requested={size} free={free} largest_aligned={largest} extents={extents}");
                Error::Limit
            })?;
            let address=a.backing.address.checked_add(slot.offset).ok_or(Error::Backend)?;
            println!("V06 GPU_ARENA_SUBALLOC id={id} offset={} bytes={size}",slot.offset);
            Buffer{handle:a.backing.handle,memory:a.backing.memory,size,allocated:0,address,heap:a.backing.heap,offset:slot.offset,arena_slot:Some(slot.id),mapped:None}
        }else{
            let b=self.allocate_backing(size,local,true)?;
            self.allocated+=b.allocated;self.heap_usage[b.heap]+=b.allocated;b
        };
        self.live.insert(id,buffer);
        self.next=next;self.logical+=size;Ok(id)
    }
    pub(crate) fn heap_create(&mut self,size:u64)->Result<u64>{
        if size==0||size%PLACEMENT_ALIGN!=0{return Err(Error::Invalid);}
        let id=self.allocate(size,true,buffer_heap_limit(self.resource_limit,self.arena_capacity))?;
        self.heaps.insert(id,Heap{open:true,views:0,ranges:BTreeMap::new()});
        println!("V06J HEAP_CREATE id={id} bytes={size} allocations=1");
        Ok(id)
    }
    // A committed default buffer owns an implicit heap, inaccessible to the
    // guest. Reuse the same backing, accounting and lifetime contract.
    pub(crate) fn committed_create(&mut self,size:u64)->Result<u64>{
        if size==0||size%4!=0{return Err(Error::Invalid);}
        let reserved=size.checked_add(PLACEMENT_ALIGN-1).ok_or(Error::Invalid)?/PLACEMENT_ALIGN*PLACEMENT_ALIGN;
        if reserved>self.resource_limit{return Err(Error::Limit);}
        let heap=self.heap_create(reserved)?;
        let result=self.placed_create(heap,0,size);
        self.heap_destroy(heap)?;
        result
    }
    pub(crate) fn placed_create(&mut self,heap:u64,offset:u64,size:u64)->Result<u64>{
        if size==0||size%4!=0||offset%PLACEMENT_ALIGN!=0{return Err(Error::Invalid);}
        if size>self.resource_limit||self.placed.len()>=4096{return Err(Error::Limit);}
        let h=self.heaps.get(&heap).filter(|h|h.open).ok_or(Error::Invalid)?;
        let reserved=size.checked_add(PLACEMENT_ALIGN-1).ok_or(Error::Invalid)?/PLACEMENT_ALIGN*PLACEMENT_ALIGN;
        let end=offset.checked_add(reserved).ok_or(Error::Invalid)?;
        if end>self.live.get(&heap).ok_or(Error::Backend)?.size{return Err(Error::Invalid);}
        if placement_conflicts(&h.ranges,offset,end){return Err(Error::Invalid);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let count=h.views.checked_add(1).ok_or(Error::Limit)?;
        self.placed.insert(id,Placed{heap,offset,size,reserved});self.next=next;
        let h=self.heaps.get_mut(&heap).ok_or(Error::Backend)?;
        h.ranges.insert(offset,(end,id));h.views=count;
        println!("V06J PLACED_CREATE heap={heap} id={id} offset={offset} bytes={size}");
        Ok(id)
    }
    fn release_heap_if_unused(&mut self,id:u64)->Result<()>{
        let h=self.heaps.get(&id).ok_or(Error::Invalid)?;
        if !h.open&&h.views==0{
            self.heaps.remove(&id);self.destroy(id)?;
            println!("V06J HEAP_FREE id={id}");
        }
        Ok(())
    }
    pub(crate) fn heap_destroy(&mut self,id:u64)->Result<()>{
        let h=self.heaps.get_mut(&id).filter(|h|h.open).ok_or(Error::Invalid)?;
        h.open=false;
        println!("V06J HEAP_CLOSE id={id} retained_views={}",h.views);
        self.release_heap_if_unused(id)
    }
    pub(crate) fn placed_destroy(&mut self,id:u64)->Result<()>{
        if self.tile_views.contains_key(&id){self.drain()?;let v=self.tile_views.remove(&id).ok_or(Error::Backend)?;unsafe{self.device.destroy_buffer(v.handle,None);}return Ok(());}
        if self.table_snapshots.values().any(|&(backing,_,_,_)|backing==id){return Err(Error::Invalid);}
        if let Some(&(_,_,_,slot))=self.table_snapshots.get(&id){
            self.drain()?;
            let done=self.completed_timeline()?;
            let arena=self.arena.as_mut().ok_or(Error::Backend)?;
            arena.ranges.release_completed(slot.id,done).map_err(|_|Error::Backend)?;
            self.table_snapshots.remove(&id);
            self.logical-=slot.size;
            return Ok(());
        }
        let p=self.placed.get(&id).ok_or(Error::Invalid)?;
        let heap=p.heap;let offset=p.offset;
        let h=self.heaps.get_mut(&heap).ok_or(Error::Backend)?;
        if h.ranges.get(&offset).copied()!=Some((offset+p.reserved,id)){return Err(Error::Backend);}
        let count=h.views.checked_sub(1).ok_or(Error::Backend)?;
        h.ranges.remove(&offset);h.views=count;
        self.placed.remove(&id);
        self.release_heap_if_unused(heap)
    }
    fn arena_offset(&self,id:u64,offset:u64,size:u64)->Result<u64>{
        let p=self.placed.get(&id).ok_or(Error::Invalid)?;
        let b=self.live.get(&p.heap).filter(|b|b.arena_slot.is_some()).ok_or(Error::Invalid)?;
        if size==0||offset.checked_add(size).ok_or(Error::Invalid)?>p.size{return Err(Error::Invalid);}
        b.offset.checked_add(p.offset).and_then(|v|v.checked_add(offset)).filter(|&v|v>0&&v<u32::MAX as u64).ok_or(Error::Invalid)
    }
    /// Immutable snapshot of one raw UAV. Allocate only the descriptor bytes;
    /// materialize them after whole-batch preflight, in the consuming command
    /// buffer. This is a trusted-input profile, not a sandbox.
    pub(crate) fn table_snapshot(&mut self,backing:u64,offset:u64,size:u64)->Result<u64>{
        if self.arena_capacity.is_none()||!self.policy.buffer_tables||
            !self.policy.inline_roots||
            self.table_snapshots.contains_key(&backing){return Err(Error::Invalid);}
        if self.table_snapshots.len()>=256{return Err(Error::Limit);}
        let va=self.arena_offset(backing,offset,size)?;
        crate::descriptor::raw_buffer_vsharp(va,size).map_err(|_|Error::Invalid)?;
        let logical=self.logical.checked_add(32).filter(|&n|n<=self.logical_limit).ok_or(Error::Limit)?;
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let arena=self.arena.as_mut().ok_or(Error::Backend)?;
        let slot=arena.ranges.allocate_tail(32,32).map_err(|_|{
            let (free,largest,extents)=arena.ranges.free_extent_stats(32);
            println!("V02L TABLE_RANGE_REJECT requested=32 free={free} largest_aligned={largest} extents={extents}");
            Error::Limit
        })?;
        self.table_snapshots.insert(id,(backing,offset,size,slot));
        self.next=next;self.logical=logical;
        println!("V06 TABLE_SNAPSHOT id={id} bytes=32 backing={backing} offset={offset} range={size}");
        Ok(id)
    }
    // Bounded reserved-buffer profile. Physical pages are independent,
    // initialized by explicit GPU transfer, never exposed as CPU pointers.
    pub(crate) fn sparse_create(&mut self,size:u64)->Result<u64>{
        if !self.sparse_enabled||size==0||size%PLACEMENT_ALIGN!=0||size>self.sparse_limit{return Err(Error::Invalid);}
        if self.sparse.len()>=8||self.allocation_slots()>=self.max_count||
            self.logical.checked_add(size).ok_or(Error::Limit)?>self.logical_limit{return Err(Error::Limit);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let d=&self.device;
        let handle=unsafe{d.create_buffer(&vk::BufferCreateInfo::default().size(size)
            .flags(vk::BufferCreateFlags::SPARSE_BINDING|vk::BufferCreateFlags::SPARSE_RESIDENCY)
            .usage(vk::BufferUsageFlags::TRANSFER_SRC|vk::BufferUsageFlags::TRANSFER_DST)
            .sharing_mode(vk::SharingMode::EXCLUSIVE),None)?};
        let req=unsafe{d.get_buffer_memory_requirements(handle)};
        let ty=(0..self.props.memory_type_count).find(|&i|req.memory_type_bits&(1<<i)!=0&&
            self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL));
        // 64 KiB console pages must be an integral number of native blocks.
        if req.alignment==0||PLACEMENT_ALIGN%req.alignment!=0||req.size<size||ty.is_none(){
            unsafe{d.destroy_buffer(handle,None);}return Err(Error::Invalid);
        }
        let ty=ty.ok_or(Error::Invalid)?;
        let heap=self.props.memory_types[ty as usize].heap_index as usize;
        self.sparse.insert(id,SparseBuffer{handle,size,ty,heap,pages:BTreeMap::new()});
        self.logical+=size;self.next=next;
        println!("V02L SPARSE_RESERVE id={id} bytes={size} alignment={}",req.alignment);
        Ok(id)
    }
    fn enqueue_sparse(&mut self,handle:vk::Buffer,offset:u64,memory:vk::DeviceMemory,memory_offset:u64)->Result<u64>{
        self.enqueue_sparse_range(handle,offset,memory,memory_offset,PLACEMENT_ALIGN)
    }
    fn enqueue_sparse_range(&mut self,handle:vk::Buffer,offset:u64,memory:vk::DeviceMemory,memory_offset:u64,bytes:u64)->Result<u64>{
        let binds=[vk::SparseMemoryBind::default().resource_offset(offset).size(bytes).memory(memory).memory_offset(memory_offset)];
        self.enqueue_sparse_binds(handle,&binds)
    }
    fn enqueue_sparse_binds(&mut self,handle:vk::Buffer,binds:&[vk::SparseMemoryBind])->Result<u64>{
        self.drain()?;
        self.completed_timeline()?;
        let (current,next)=self.progress.next()?;
        let sem=[self.timeline];let waits=[current];let signals=[next];
        let buffers=[vk::SparseBufferMemoryBindInfo::default().buffer(handle).binds(binds)];
        let mut timeline=vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&waits).signal_semaphore_values(&signals);
        let info=vk::BindSparseInfo::default().wait_semaphores(&sem).signal_semaphores(&sem).buffer_binds(&buffers).push_next(&mut timeline);
        unsafe{self.device.queue_bind_sparse(self.queue,&[info],vk::Fence::null())?;}
        self.progress.issued(next);Ok(next)
    }
    pub(crate) fn sparse_set(&mut self,id:u64,offset:u64,resident:bool)->Result<()>{
        let b=self.sparse.get(&id).ok_or(Error::Invalid)?;
        if offset%PLACEMENT_ALIGN!=0||offset>=b.size{return Err(Error::Invalid);}
        let (handle,ty,heap,previous)=(b.handle,b.ty,b.heap,b.pages.get(&offset).copied());
        if resident{
            if previous.is_some(){return Err(Error::Invalid);}
            if self.sparse_pages>=64||self.allocation_slots()>=self.max_count{return Err(Error::Limit);}
            self.admit_allocation(PLACEMENT_ALIGN,ty)?;
            let alloc=vk::MemoryAllocateInfo::default().allocation_size(PLACEMENT_ALIGN).memory_type_index(ty);
            let memory=unsafe{self.device.allocate_memory(&alloc,None)?};
            if let Err(e)=self.enqueue_sparse(handle,offset,memory,0){unsafe{self.device.free_memory(memory,None);}return Err(e);}
            // Once submitted, retain the allocation even if completion fails.
            self.sparse.get_mut(&id).ok_or(Error::Backend)?.pages.insert(offset,SparsePage::Owned(memory));
            self.sparse_pages+=1;self.allocated+=PLACEMENT_ALIGN;self.heap_usage[heap]+=PLACEMENT_ALIGN;
            self.drain().map_err(|_|Error::Backend)?;
            println!("V02L SPARSE_BIND id={id} offset={offset} bytes={PLACEMENT_ALIGN}");
        }else{
            let page=previous.ok_or(Error::Invalid)?;
            self.enqueue_sparse(handle,offset,vk::DeviceMemory::null(),0)?;
            self.drain().map_err(|_|Error::Backend)?;
            self.sparse.get_mut(&id).ok_or(Error::Backend)?.pages.remove(&offset);
            self.release_sparse_page(id,offset,heap,page)?;
            println!("V02L SPARSE_UNBIND id={id} offset={offset} bytes={PLACEMENT_ALIGN}");
        }
        Ok(())
    }
    // Pool-backed tiles keep their memory after the virtual binding is
    // removed. This profile rejects simultaneous aliases rather than
    // assuming sparseResidencyAliased support or alias synchronization.
    pub(crate) fn tile_pool_create(&mut self,compatible:u64,bytes:u64)->Result<u64>{
        // Heap creation can precede reserved resource creation. Probe the
        // same bounded transfer-only sparse buffer profile for memory type.
        let ty=if compatible==0{
            let probe=self.sparse_create(PLACEMENT_ALIGN)?;
            let ty=self.sparse.get(&probe).ok_or(Error::Backend)?.ty;
            self.sparse_destroy(probe)?;ty
        }else{self.sparse.get(&compatible).ok_or(Error::Invalid)?.ty};
        if bytes==0||bytes%PLACEMENT_ALIGN!=0||bytes>self.sparse_limit{return Err(Error::Invalid);}
        let total=self.tile_pools.values().map(|p|p.bytes).sum::<u64>();
        let pool_limit=if self.sparse_limit==4*MIB{4*MIB}else{self.logical_limit};
        if self.tile_pools.len()>=8||total.checked_add(bytes).is_none_or(|n|n>pool_limit)||self.allocation_slots()>=self.max_count||
            self.logical.checked_add(bytes).ok_or(Error::Limit)?>self.logical_limit{return Err(Error::Limit);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let heap=self.admit_allocation(bytes,ty)?;
        let memory=unsafe{self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(ty),None)?};
        self.tile_pools.insert(id,TilePool{memory,ty,heap,bytes,mapped:BTreeMap::new()});
        self.next=next;self.logical+=bytes;self.allocated+=bytes;self.heap_usage[heap]+=bytes;
        println!("V02L TILE_POOL_CREATE id={id} bytes={bytes}");
        Ok(id)
    }
    pub(crate) fn sparse_map_tile(&mut self,id:u64,offset:u64,pool:u64,index:u64)->Result<()>{
        let b=self.sparse.get(&id).ok_or(Error::Invalid)?;
        let p=self.tile_pools.get(&pool).ok_or(Error::Invalid)?;
        let memory_offset=index.checked_mul(PLACEMENT_ALIGN).ok_or(Error::Invalid)?;
        if offset%PLACEMENT_ALIGN!=0||offset>=b.size||b.pages.contains_key(&offset)||
            p.ty!=b.ty||memory_offset>=p.bytes||p.mapped.contains_key(&index)||self.tile_view_overlap(pool,memory_offset,PLACEMENT_ALIGN){return Err(Error::Invalid);}
        let (handle,memory)=(b.handle,p.memory);
        self.enqueue_sparse(handle,offset,memory,memory_offset)?;
        // Record ownership before waiting: a failed wait must not release
        // memory that the queue may still be using.
        self.sparse.get_mut(&id).ok_or(Error::Backend)?.pages.insert(offset,SparsePage::Tile{pool,index});
        self.tile_pools.get_mut(&pool).ok_or(Error::Backend)?.mapped.insert(index,(id,offset));
        self.drain().map_err(|_|Error::Backend)?;
        println!("V02L TILE_MAP buffer={id} offset={offset} pool={pool} index={index}");
        Ok(())
    }
    // Entire contiguous mapping is validated before a single queue bind.
    // Pool 0 means unbind: only pool-owned pages may be removed here.
    pub(crate) fn sparse_tile_batch(&mut self,id:u64,offset:u64,pool:u64,index:u64,count:u64)->Result<()>{
        self.sparse_tile_regions(id,&[[offset,pool,index,count]])
    }
    fn tile_view_overlap(&self,pool:u64,offset:u64,size:u64)->bool{
        self.tile_views.values().any(|v|v.pool==pool&&offset<v.offset+v.reserved&&v.offset<offset+size)
    }
    // A tile heap may also own ordinary, non-addressable transfer buffer
    // views. Bind only the view's own interval, never the whole pool.
    pub(crate) fn tile_view_create(&mut self,pool:u64,offset:u64,size:u64)->Result<u64>{
        if self.bda||size==0||size%4!=0||offset%PLACEMENT_ALIGN!=0{return Err(Error::Invalid);}
        if self.tile_views.len()>=256||self.allocation_slots()>=self.max_count{return Err(Error::Limit);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let p=self.tile_pools.get(&pool).ok_or(Error::Invalid)?;
        if offset.checked_add(size).is_none_or(|e|e>p.bytes){return Err(Error::Invalid);}
        let (memory,ty,capacity)=(p.memory,p.ty,p.bytes);
        let d=self.device.clone();
        let handle=unsafe{d.create_buffer(&vk::BufferCreateInfo::default().size(size)
            .usage(vk::BufferUsageFlags::TRANSFER_SRC|vk::BufferUsageFlags::TRANSFER_DST).sharing_mode(vk::SharingMode::EXCLUSIVE),None)?};
        let result=(||->Result<u64>{
            let mut dedicated=vk::MemoryDedicatedRequirements::default();
            let req={
                let mut out=vk::MemoryRequirements2::default().push_next(&mut dedicated);
                unsafe{d.get_buffer_memory_requirements2(&vk::BufferMemoryRequirementsInfo2::default().buffer(handle),&mut out);}
                out.memory_requirements
            };
            let (reserved,alignment)=Self::image_extent(req)?;
            let end=offset.checked_add(reserved).ok_or(Error::Invalid)?;
            if dedicated.requires_dedicated_allocation==vk::TRUE||req.memory_type_bits&(1<<ty)==0||
                offset%alignment!=0||end>capacity||self.tile_view_overlap(pool,offset,reserved){return Err(Error::Invalid);}
            let p=self.tile_pools.get(&pool).ok_or(Error::Backend)?;
            for page in offset/PLACEMENT_ALIGN..end/PLACEMENT_ALIGN{
                if p.mapped.contains_key(&page){return Err(Error::Invalid);}
            }
            unsafe{d.bind_buffer_memory(handle,memory,offset)?;}
            Ok(reserved)
        })();
        let reserved=match result{Ok(n)=>n,Err(e)=>{unsafe{d.destroy_buffer(handle,None);}return Err(e);}};
        self.tile_views.insert(id,TileView{handle,pool,offset,size,reserved});self.next=next;
        println!("V02L TILE_VIEW_CREATE id={id} pool={pool} offset={offset} reserved={reserved}");
        Ok(id)
    }
    // Preflight all regions before one bind. Replacing a pool-owned virtual
    // tile is allowed, but simultaneous aliases and taking a physical tile
    // currently owned by another virtual address remain unsupported.
    pub(crate) fn sparse_tile_regions(&mut self,id:u64,regions:&[[u64;4]])->Result<()>{
        if regions.is_empty()||regions.len()>64{return Err(Error::Invalid);}
        let b=self.sparse.get(&id).ok_or(Error::Invalid)?;
        let (handle,heap)=(b.handle,b.heap);
        let mut virtual_pages=std::collections::BTreeSet::new();
        let mut physical_pages=std::collections::BTreeSet::new();
        let mut binds=Vec::with_capacity(regions.len());
        let mut maps=Vec::new();let mut unmaps=Vec::new();
        let mut replaced=0usize;
        for &[offset,pool,index,count] in regions{
            if count==0||count>64||offset%PLACEMENT_ALIGN!=0{return Err(Error::Invalid);}
            let bytes=count*PLACEMENT_ALIGN;
            if offset.checked_add(bytes).is_none_or(|end|end>b.size){return Err(Error::Invalid);}
            for i in 0..count{
                if !virtual_pages.insert(offset+i*PLACEMENT_ALIGN)||virtual_pages.len()>64{return Err(Error::Invalid);}
            }
            if pool!=0{
                let p=self.tile_pools.get(&pool).ok_or(Error::Invalid)?;
                let start=index.checked_mul(PLACEMENT_ALIGN).ok_or(Error::Invalid)?;
                if p.ty!=b.ty||start.checked_add(bytes).is_none_or(|end|end>p.bytes)||self.tile_view_overlap(pool,start,bytes){return Err(Error::Invalid);}
                let before=maps.len();
                for i in 0..count{
                    let at=offset+i*PLACEMENT_ALIGN;
                    let old=b.pages.get(&at).copied();
                    if !physical_pages.insert((pool,index+i)){return Err(Error::Invalid);}
                    if !tile_transition(id,at,pool,index+i,old,p.mapped.get(&(index+i)).copied())?{continue;}
                    if old.is_some(){replaced+=1;}
                    maps.push((at,pool,index+i,old));
                }
                if maps.len()!=before{
                    binds.push(vk::SparseMemoryBind::default().resource_offset(offset).size(bytes).memory(p.memory).memory_offset(start));
                }
            }else{
                if index!=0{return Err(Error::Invalid);}
                for i in 0..count{
                    let at=offset+i*PLACEMENT_ALIGN;
                    if !matches!(b.pages.get(&at),Some(SparsePage::Tile{..})){return Err(Error::Invalid);}
                    unmaps.push(at);
                }
                binds.push(vk::SparseMemoryBind::default().resource_offset(offset).size(bytes));
            }
        }
        if binds.is_empty(){
            println!("V02L TILE_NOOP buffer={id} tiles={} submissions=0",virtual_pages.len());
            return Ok(());
        }
        self.enqueue_sparse_binds(handle,&binds)?;
        // Both old and new backing remain owned by Store until completion.
        // On failed completion the provider poisons the session: no release
        // or further GPU operation is allowed before device teardown.
        self.drain().map_err(|_|Error::Backend)?;
        for (at,pool,index,old) in maps{
            if let Some(page)=old{self.release_sparse_page(id,at,heap,page)?;}
            self.sparse.get_mut(&id).ok_or(Error::Backend)?.pages.insert(at,SparsePage::Tile{pool,index});
            self.tile_pools.get_mut(&pool).ok_or(Error::Backend)?.mapped.insert(index,(id,at));
        }
        if replaced!=0{println!("V02L TILE_REPLACE buffer={id} tiles={replaced} submissions=1");}
        for at in unmaps{
            let page=self.sparse.get_mut(&id).ok_or(Error::Backend)?.pages.remove(&at).ok_or(Error::Backend)?;
            self.release_sparse_page(id,at,heap,page)?;
        }
        if let [[offset,pool,_,count]]=regions{
            println!("V02L TILE_BATCH buffer={id} offset={offset} pool={pool} count={count} submissions=1");
        }else{
            println!("V02L TILE_REGIONS buffer={id} regions={} tiles={} submissions=1",regions.len(),virtual_pages.len());
        }
        Ok(())
    }
    fn release_sparse_page(&mut self,id:u64,offset:u64,heap:usize,page:SparsePage)->Result<()>{
        match page{
            SparsePage::Owned(memory)=>{
                unsafe{self.device.free_memory(memory,None);}
                self.sparse_pages-=1;self.allocated-=PLACEMENT_ALIGN;self.heap_usage[heap]-=PLACEMENT_ALIGN;
            }
            SparsePage::Tile{pool,index}=>{
                let p=self.tile_pools.get_mut(&pool).ok_or(Error::Backend)?;
                if p.mapped.remove(&index)!=Some((id,offset)){return Err(Error::Backend);}
                println!("V02L TILE_RELEASE pool={pool} index={index}");
            }
        }
        Ok(())
    }
    pub(crate) fn tile_pool_destroy(&mut self,id:u64)->Result<()>{
        let p=self.tile_pools.get(&id).ok_or(Error::Invalid)?;
        if !p.mapped.is_empty()||self.tile_views.values().any(|v|v.pool==id){return Err(Error::Invalid);}
        self.drain()?;
        let p=self.tile_pools.remove(&id).ok_or(Error::Backend)?;
        unsafe{self.device.free_memory(p.memory,None);}
        self.logical-=p.bytes;self.allocated-=p.bytes;self.heap_usage[p.heap]-=p.bytes;
        println!("V02L TILE_POOL_FREE id={id} bytes={}",p.bytes);
        Ok(())
    }
    pub(crate) fn sparse_destroy(&mut self,id:u64)->Result<()>{
        if !self.sparse.contains_key(&id){return Err(Error::Invalid);}
        self.drain()?;
        let b=self.sparse.remove(&id).ok_or(Error::Backend)?;
        unsafe{self.device.destroy_buffer(b.handle,None);}
        for (offset,page) in b.pages{
            self.release_sparse_page(id,offset,b.heap,page)?;
        }
        self.logical-=b.size;Ok(())
    }
    // Copy resolution uses physical backing offsets, not just guest handles.
    fn transfer_range(&self,id:u64,offset:u64,size:u64)->Result<(vk::Buffer,u64)>{
        if let Some(v)=self.tile_views.get(&id){
            if size==0||offset.checked_add(size).is_none_or(|end|end>v.size){return Err(Error::Invalid);}
            return Ok((v.handle,offset));
        }
        if let Some(b)=self.sparse.get(&id){
            let end=offset.checked_add(size).filter(|&n|n<=b.size).ok_or(Error::Invalid)?;
            if size==0{return Err(Error::Invalid);}
            for page in (offset/PLACEMENT_ALIGN)..=((end-1)/PLACEMENT_ALIGN){
                if !b.pages.contains_key(&(page*PLACEMENT_ALIGN)){return Err(Error::Invalid);}
            }
            return Ok((b.handle,offset));
        }
        if let Some(p)=self.placed.get(&id){
            if size==0||offset.checked_add(size).ok_or(Error::Invalid)?>p.size{return Err(Error::Invalid);}
            let b=self.live.get(&p.heap).ok_or(Error::Backend)?;
            return Ok((b.handle,b.offset.checked_add(p.offset).and_then(|v|v.checked_add(offset)).ok_or(Error::Backend)?));
        }
        Ok((self.range(id,offset,size)?.handle,offset))
    }
    fn range(&self,id:u64,offset:u64,size:u64)->Result<&Buffer>{
        if self.heaps.contains_key(&id){return Err(Error::Invalid);}
        let b=self.live.get(&id).ok_or(Error::Invalid)?;
        if size==0||offset.checked_add(size).ok_or(Error::Invalid)?>b.size{return Err(Error::Invalid);}
        Ok(b)
    }
    pub(crate) fn write(&mut self,id:u64,offset:u64,data:&[u8])->Result<()>{
        let b=self.range(id,offset,data.len() as u64)?;
        let ptr=b.mapping()?;
        unsafe{std::ptr::copy_nonoverlapping(data.as_ptr(),ptr.add(offset as usize),data.len());}
        Ok(())
    }
    pub(crate) fn read(&self,id:u64,offset:u64,size:usize)->Result<Vec<u8>>{
        let b=self.range(id,offset,size as u64)?;
        let ptr=b.mapping()?;
        let mut data=Vec::new();
        data.try_reserve_exact(size).map_err(|_|Error::Limit)?;
        // The entire output is initialized by the copy before publishing
        // its length. Retain the private result so ABI errors never modify
        // caller memory.
        unsafe{
            std::ptr::copy_nonoverlapping(ptr.add(offset as usize),data.as_mut_ptr(),size);
            data.set_len(size);
        }
        Ok(data)
    }
    fn completed_timeline(&mut self)->Result<u64>{
        if self.progress.completed.is_none(){
            let observed=unsafe{self.device.get_semaphore_counter_value(self.timeline)?};
            self.progress.observe(observed)?;
        }
        self.progress.completed.ok_or(Error::Backend)
    }
    pub(crate) fn has_pending_submission(&self)->bool{self.progress.pending.is_some()}
    pub(crate) fn drain(&mut self)->Result<()>{
        if let Some(ticket)=self.progress.pending{
            unsafe{self.device.wait_semaphores(&vk::SemaphoreWaitInfo::default().semaphores(&[self.timeline]).values(&[ticket]),30_000_000_000)?;}
            self.progress.finish();
        }
        Ok(())
    }
    // A separate batch backend uses this semaphore only after draining.
    // Re-observe the actual counter on the next persistent operation.
    pub(crate) fn invalidate_timeline(&mut self)->Result<()>{
        self.drain()?;self.progress.completed=None;Ok(())
    }
    pub(crate) fn wait_ticket(&mut self,ticket:u64)->Result<()>{
        self.completed_timeline()?;
        if self.progress.needs_wait(ticket)?{self.drain()?;}
        println!("V06R WAIT ticket={ticket}");
        Ok(())
    }
    fn submit(&mut self,record:impl FnOnce(&Device,vk::CommandBuffer))->Result<()>{
        let ticket=self.enqueue(record)?;
        self.drain()?;
        if self.progress.completed!=Some(ticket){return Err(Error::Backend);}
        Ok(())
    }
    fn enqueue(&mut self,record:impl FnOnce(&Device,vk::CommandBuffer))->Result<u64>{self.enqueue_with_wsi(record,None)}
    fn enqueue_with_wsi(&mut self,record:impl FnOnce(&Device,vk::CommandBuffer),wsi:Option<(vk::Semaphore,vk::Semaphore)>)->Result<u64>{
        self.drain()?;
        self.completed_timeline()?;
        let (current,next)=self.progress.next()?;
        let d=&self.device;let cb=self.cb;
        unsafe{
            d.reset_command_pool(self.pool,vk::CommandPoolResetFlags::empty())?;
            d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            let barriers=[vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS|vk::PipelineStageFlags2::HOST)
                .src_access_mask(vk::AccessFlags2::MEMORY_WRITE|vk::AccessFlags2::HOST_WRITE)
                 .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
            d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
            record(d,cb);
            let barriers=[vk::MemoryBarrier2::default()
                 .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::HOST|vk::PipelineStageFlags2::ALL_COMMANDS)
                .dst_access_mask(vk::AccessFlags2::HOST_READ|vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
            d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
            d.end_command_buffer(cb)?;
            let commands=[vk::CommandBufferSubmitInfo::default().command_buffer(cb)];
            if let Some((acquired,finished))=wsi{
                // Keep the WSI handoff in one queue-ordered chain. The legacy
                // submit signal scope covers the whole batch, including layout transitions.
                let wait_handles=[self.timeline,acquired];
                let signal_handles=[self.timeline,finished];
                let wait_values=[current,0];let signal_values=[next,0];
                let stages=[vk::PipelineStageFlags::ALL_COMMANDS,vk::PipelineStageFlags::ALL_COMMANDS];
                let buffers=[cb];
                let mut timeline=vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&wait_values).signal_semaphore_values(&signal_values);
                let submit=vk::SubmitInfo::default().wait_semaphores(&wait_handles).wait_dst_stage_mask(&stages)
                    .command_buffers(&buffers).signal_semaphores(&signal_handles).push_next(&mut timeline);
                d.queue_submit(self.queue,&[submit],vk::Fence::null())?;
            }else{
                let waits=[vk::SemaphoreSubmitInfo::default().semaphore(self.timeline).value(current).stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
                let signals=[vk::SemaphoreSubmitInfo::default().semaphore(self.timeline).value(next).stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
                d.queue_submit2(self.queue,&[vk::SubmitInfo2::default().command_buffer_infos(&commands).wait_semaphore_infos(&waits).signal_semaphore_infos(&signals)],vk::Fence::null())?;
            }
            self.progress.issued(next);
            Ok(next)
        }
    }
    pub(crate) fn fill(&mut self,id:u64,offset:u64,size:u64,value:u32)->Result<()>{
        if offset%4!=0||size%4!=0{return Err(Error::Invalid);}
        let handle=self.range(id,offset,size)?.handle;
        self.submit(|d,cb|unsafe{d.cmd_fill_buffer(cb,handle,offset,size,value)})
    }
    pub(crate) fn copy(&mut self,src:u64,so:u64,dst:u64,doff:u64,size:u64)->Result<()>{
        self.copy_many(&[[src,so,dst,doff,size]])
    }
    /// Validate every copy before recording or submitting any GPU work.
    pub(crate) fn copy_many(&mut self,items:&[[u64;5]])->Result<()>{
        self.copy_many_inner(items,false).map(|_|())
    }
    pub(crate) fn copy_many_async(&mut self,items:&[[u64;5]])->Result<u64>{
        self.copy_many_inner(items,true)
    }
    fn plan_copy(&self,[src,so,dst,doff,size]:[u64;5])->Result<NativeCopy>{
        if so%4!=0||doff%4!=0||size%4!=0{return Err(Error::Invalid);}
        let (a,so)=self.transfer_range(src,so,size)?;let (b,doff)=self.transfer_range(dst,doff,size)?;
        let se=so.checked_add(size).ok_or(Error::Invalid)?;
        let de=doff.checked_add(size).ok_or(Error::Invalid)?;
        if a==b&&so<de&&doff<se{return Err(Error::Invalid);}
        Ok((a,b,vk::BufferCopy::default().src_offset(so).dst_offset(doff).size(size)))
    }
    fn plan_copies(&self,items:&[[u64;5]])->Result<Vec<NativeCopy>>{
        if items.is_empty()||items.len()>4096{return Err(Error::Invalid);}
        let mut native=Vec::new();
        native.try_reserve_exact(items.len()).map_err(|_|Error::Limit)?;
        for &item in items{native.push(self.plan_copy(item)?);}
        Ok(native)
    }
    fn record_copies(d:&Device,cb:vk::CommandBuffer,native:&[NativeCopy],policy:CopyPolicy){
        // One reusable scratch allocation only when a multi-region call is
        // actually possible. Single copies keep the original stack path.
        let mut regions=Vec::new();
        visit_copy_batches(native,policy!=CopyPolicy::ScanSingle,|barrier,group|unsafe{
            if barrier{
                let barriers=[vk::MemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                    .src_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                    .dst_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)];
                d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
            }
            let (src,dst,region)=group[0];
            if group.len()==1{
                d.cmd_copy_buffer(cb,src,dst,&[region]);
            }else if policy==CopyPolicy::IndexedMulti{
                regions.clear();
                regions.extend(group.iter().map(|&(_,_,region)|region));
                d.cmd_copy_buffer(cb,src,dst,&regions);
            }else if policy==CopyPolicy::Coalesced{
                visit_coalesced_regions(group,|r|d.cmd_copy_buffer(cb,src,dst,&[r]));
            }else{
                for &(_,_,r) in group{d.cmd_copy_buffer(cb,src,dst,&[r]);}
            }
        });
    }
    fn copy_many_inner(&mut self,items:&[[u64;5]],asynchronous:bool)->Result<u64>{
        let policy=self.copy_policy;
        // A common one-region upload/copy needs neither a heap allocation
        // nor a dependency scan. Use the same preflight as larger batches.
        let ticket=if let [item]=items{
            let (src,dst,region)=self.plan_copy(*item)?;
            self.enqueue(|d,cb|unsafe{d.cmd_copy_buffer(cb,src,dst,&[region])})?
        }else{
            let native=self.plan_copies(items)?;
            self.enqueue(|d,cb|Self::record_copies(d,cb,&native,policy))?
        };
        if asynchronous{println!("V06R COPY_ASYNC ticket={ticket} count={}",items.len());}else{self.drain()?;}
        println!("V06C COPY_BATCH count={} submissions=1",items.len());
        Ok(ticket)
    }
    fn color_format(&self,dxgi:u32)->Result<(vk::Format,u64)>{
        supported_color_format(self.color_mask,dxgi)
    }
    fn image_spec(&self,width:u32,height:u32,dxgi:u32)->Result<(vk::ImageCreateInfo<'static>,u64)>{
        let limit=self.max_image_dimension;
        if width==0||height==0||width>limit||height>limit{return Err(Error::Invalid);}
        let (format,texel)=self.color_format(dxgi)?;
        let info=vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D).format(format)
            .extent(vk::Extent3D{width,height,depth:1}).mip_levels(1).array_layers(1).samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL).usage(vk::ImageUsageFlags::COLOR_ATTACHMENT|vk::ImageUsageFlags::TRANSFER_SRC|vk::ImageUsageFlags::TRANSFER_DST)
            .sharing_mode(vk::SharingMode::EXCLUSIVE).initial_layout(vk::ImageLayout::UNDEFINED);
        Ok((info,texel))
    }
    fn image_requirements_native(&self,handle:vk::Image)->(vk::MemoryRequirements,bool){
        let mut dedicated=vk::MemoryDedicatedRequirements::default();
        let req={
            let mut out=vk::MemoryRequirements2::default().push_next(&mut dedicated);
            unsafe{self.device.get_image_memory_requirements2(&vk::ImageMemoryRequirementsInfo2::default().image(handle),&mut out);}
            out.memory_requirements
        };
        (req,dedicated.requires_dedicated_allocation==vk::TRUE)
    }
    fn image_extent(req:vk::MemoryRequirements)->Result<(u64,u64)>{
        let alignment=req.alignment.max(PLACEMENT_ALIGN);
        if !alignment.is_power_of_two()||req.size==0{return Err(Error::Backend);}
        let size=req.size.checked_add(alignment-1).ok_or(Error::Limit)?&!(alignment-1);
        Ok((size,alignment))
    }
    pub(crate) fn image_requirements(&self,width:u32,height:u32,dxgi:u32)->Result<(u64,u64)>{
        let (info,_)=self.image_spec(width,height,dxgi)?;
        let handle=unsafe{self.device.create_image(&info,None)?};
        let (req,_)=self.image_requirements_native(handle);
        unsafe{self.device.destroy_image(handle,None);}
        Self::image_extent(req)
    }
    pub(crate) fn image_heap_create(&mut self,bytes:u64)->Result<u64>{
        if bytes==0||bytes%PLACEMENT_ALIGN!=0{return Err(Error::Invalid);}
        if bytes>self.resource_limit||self.logical.checked_add(bytes).ok_or(Error::Limit)?>self.logical_limit||self.allocation_slots()>=self.max_count{return Err(Error::Limit);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        // Separate optimal-image-only heap: never mix linear buffer and
        // optimal image bindings or assume bufferImageGranularity is zero.
        let local=|i:u32|self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL);
        let ty=(0..self.props.memory_type_count).find(|&i|local(i)&&!self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE))
            .or_else(||(0..self.props.memory_type_count).find(|&i|local(i))).ok_or(Error::Backend)?;
        let heap=self.admit_allocation(bytes,ty)?;
        let memory=unsafe{self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(ty),None)?};
        self.image_heaps.insert(id,ImageHeap{memory,ty,heap,bytes,open:true,ranges:BTreeMap::new()});
        self.next=next;self.logical+=bytes;self.allocated+=bytes;self.heap_usage[heap]+=bytes;
        println!("V02M IMAGE_HEAP_CREATE id={id} bytes={bytes}");
        Ok(id)
    }
    fn release_image_heap_if_unused(&mut self,id:u64)->Result<()>{
        let p=self.image_heaps.get(&id).ok_or(Error::Backend)?;
        if !p.open&&p.ranges.is_empty(){
            let p=self.image_heaps.remove(&id).ok_or(Error::Backend)?;
            unsafe{self.device.free_memory(p.memory,None);}
            self.logical-=p.bytes;self.allocated-=p.bytes;self.heap_usage[p.heap]-=p.bytes;
            println!("V02M IMAGE_HEAP_FREE id={id} bytes={}",p.bytes);
        }
        Ok(())
    }
    pub(crate) fn image_heap_destroy(&mut self,id:u64)->Result<()>{
        let p=self.image_heaps.get_mut(&id).filter(|p|p.open).ok_or(Error::Invalid)?;
        p.open=false;println!("V02M IMAGE_HEAP_CLOSE id={id} retained={}",p.ranges.len());
        self.release_image_heap_if_unused(id)
    }
    pub(crate) fn image_create(&mut self,width:u32,height:u32,dxgi:u32)->Result<u64>{
        self.image_create_internal(width,height,dxgi,None)
    }
    pub(crate) fn image_placed_create(&mut self,heap:u64,offset:u64,width:u32,height:u32,dxgi:u32)->Result<u64>{
        self.image_create_internal(width,height,dxgi,Some((heap,offset)))
    }
    fn image_create_internal(&mut self,width:u32,height:u32,dxgi:u32,place:Option<(u64,u64)>)->Result<u64>{
        let (info,texel)=self.image_spec(width,height,dxgi)?;
        let format=info.format;
        let logical=u64::from(width)*u64::from(height)*texel;
        if logical>self.resource_limit||self.allocation_slots()>=self.max_count||
            (place.is_none()&&self.logical.checked_add(logical).ok_or(Error::Limit)?>self.logical_limit){return Err(Error::Limit);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let d=self.device.clone();
        let handle=unsafe{d.create_image(&info,None)?};
        let mut memory=vk::DeviceMemory::null();let mut owns_memory=false;
        let result=(||->Result<(vk::ImageView,u64,usize,Option<(u64,u64,u64)>)>{
            let (req,dedicated)=self.image_requirements_native(handle);
            let (allocated,heap,placement,offset)=if let Some((pool,offset))=place{
                let (size,align)=Self::image_extent(req)?;
                let p=self.image_heaps.get(&pool).filter(|p|p.open).ok_or(Error::Invalid)?;
                let end=offset.checked_add(size).ok_or(Error::Invalid)?;
                if dedicated||offset%align!=0||end>p.bytes||req.memory_type_bits&(1<<p.ty)==0||
                    placement_conflicts(&p.ranges,offset,end){return Err(Error::Invalid);}
                memory=p.memory;(0,p.heap,Some((pool,offset,size)),offset)
            }else{
                let ty=(0..self.props.memory_type_count).find(|&i|req.memory_type_bits&(1<<i)!=0&&self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)).ok_or(Error::Backend)?;
                let heap=self.admit_allocation(req.size,ty)?;
                let mut dedicated_info=vk::MemoryDedicatedAllocateInfo::default().image(handle);
                let mut alloc=vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty);
                if dedicated{alloc=alloc.push_next(&mut dedicated_info);}
                memory=unsafe{d.allocate_memory(&alloc,None)?};owns_memory=true;
                (req.size,heap,None,0)
            };
            unsafe{d.bind_image_memory(handle,memory,offset)?;}
            let view=unsafe{d.create_image_view(&vk::ImageViewCreateInfo::default().image(handle).view_type(vk::ImageViewType::TYPE_2D)
                .format(format).subresource_range(Self::image_range()),None)?};
            Ok((view,allocated,heap,placement))
        })();
        let (view,allocated,heap,placement)=match result{Ok(v)=>v,Err(e)=>{unsafe{d.destroy_image(handle,None);if owns_memory{d.free_memory(memory,None);}}return Err(e);}};
        if let Some((pool,offset,size))=placement{
            // Commit the reserved extent only after image binding and view
            // creation succeed. Earlier failures leave the index untouched.
            let p=self.image_heaps.get_mut(&pool).expect("validated image heap retained");
            debug_assert!(!placement_conflicts(&p.ranges,offset,offset+size));
            p.ranges.insert(offset,(offset+size,id));
            println!("V02M IMAGE_PLACE id={id} heap={pool} offset={offset} bytes={size}");
        }else{self.logical+=logical;self.allocated+=allocated;self.heap_usage[heap]+=allocated;}
        self.images.insert(id,Image{handle,view,memory,width,height,format,texel,allocated,initialized:false,heap,placement});
        self.next=next;Ok(id)
    }
    pub(crate) fn compute_create(&mut self,dir:&std::path::Path,data:&[u8])->Result<u64>{
        if !self.translated||!self.bda{return Err(Error::Invalid);}
        if self.compute_handles.len()>=128{return Err(Error::Limit);}
        if self.compute_library.is_none(){self.compute_library=Some(crate::programs::ComputeLibrary::load(dir).map_err(|e|{eprintln!("V06Q library: {e}");Error::Backend})?);}
        let software=self.software;
        let resolve_start=pipeline_timing(self.pipeline_timings);
        let (identity,package)=self.compute_library.as_mut().ok_or(Error::Backend)?.resolve(data,software).map_err(|e|{eprintln!("V06 compute resolution: {e}");Error::Invalid})?.ok_or(Error::Invalid)?;
        report_pipeline_timing(resolve_start,"compute","resolve");
        if package.inline.is_some()&&(self.arena_capacity.is_none()||!self.policy.inline_roots){return Err(Error::Invalid);}
        if package.inline.is_none()&&self.policy.inline_roots{return Err(Error::Invalid);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        // The identity is a keyed bucket plus an exact-match ordinal, never a hash alone.
        // Each guest handle is unique and independently retired. Only the live Vulkan
        // pipeline and its dynamic root-data allocation are shared.
        let create_start=pipeline_timing(self.pipeline_timings);
        if let Some((_,refs))=self.compute.get_mut(&identity){
            *refs=refs.checked_add(1).ok_or(Error::Limit)?;
            println!("V06 COMPUTE_REUSE id={id} refs={refs}");
            report_pipeline_timing(create_start,"compute","active_hit");
        }else if let Some(pipeline)=self.idle_compute.take(&identity){
            self.compute.insert(identity,(pipeline,1));
            println!("V06 COMPUTE_IDLE_HIT id={id}");
            report_pipeline_timing(create_start,"compute","idle_hit");
        }else{
            if self.compute.len()>=8{return Err(Error::Limit);}
            // Idle compute allocations count against the existing eight-object
            // cap. Evict before constructing another Vulkan allocation.
            while self.compute.len()+self.idle_compute.len()>=8{self.idle_compute.evict_oldest();}
            let driver_start=pipeline_timing(self.pipeline_timings);
            let pipeline=crate::gpu::PersistentCompute::new(&self.instance,self.physical,&self.device,self.cache,&package.words,package.inline.clone()).map_err(|e|{eprintln!("V06Q pipeline: {e}");Error::Backend})?;
            report_pipeline_timing(driver_start,"compute","driver_create");
            self.compute.insert(identity,(pipeline,1));
            println!("V06Q COMPUTE_CREATE id={id}");
        }
        self.compute_handles.insert(id,identity);self.next=next;Ok(id)
    }
    pub(crate) fn compute_destroy(&mut self,id:u64)->Result<()>{
        let identity=*self.compute_handles.get(&id).ok_or(Error::Invalid)?;
        let (_,refs)=self.compute.get_mut(&identity).ok_or(Error::Backend)?;
        *refs=refs.checked_sub(1).ok_or(Error::Backend)?;
        let last=*refs==0;
        self.compute_handles.remove(&id);
        if last{
            let (pipeline,_)=self.compute.remove(&identity).ok_or(Error::Backend)?;
            self.idle_compute.retire(identity,pipeline);
        }
        Ok(())
    }
    pub(crate) fn compute_dispatch(&mut self,pipeline:u64,buffer:u64,offset:u64)->Result<()>{self.compute_batch(&[[pipeline,buffer,offset]])}
    fn plan_compute(&self,items:&[[u64;3]])->Result<Vec<RootData>>{
        if items.is_empty()||items.len()>64{return Err(Error::Invalid);}
        let mut addresses=Vec::with_capacity(items.len());
        // Validate every record before updating UBOs or submitting work.
        for &[pipeline,buffer,offset] in items{
            if offset%4!=0||!self.compute_handles.contains_key(&pipeline){return Err(Error::Invalid);}
            let identity=self.compute_handles.get(&pipeline).ok_or(Error::Invalid)?;
            if self.compute.get(identity).ok_or(Error::Backend)?.0.inline.is_some(){return Err(Error::Invalid);}
            let p=self.placed.get(&buffer).ok_or(Error::Invalid)?;
            if offset.checked_add(256).ok_or(Error::Invalid)?>p.size{return Err(Error::Invalid);}
            let address=self.live.get(&p.heap).ok_or(Error::Backend)?.address.checked_add(p.offset)
                .and_then(|a|a.checked_add(offset)).filter(|&a|a!=0&&a%4==0).ok_or(Error::Invalid)?;
            addresses.push((address,[0;128]));
        }
        Ok(addresses)
    }
    fn prepare_compute(&mut self,items:&[[u64;3]],addresses:Vec<RootData>,base:usize)->Result<Vec<NativeDispatch>>{
        if base.checked_add(items.len()).filter(|&n|n<=64).is_none(){return Err(Error::Invalid);}
        let mut commands=Vec::with_capacity(items.len());
        for (i,(&[pipeline,_,_],(address,push))) in items.iter().zip(addresses).enumerate(){
            let identity=self.compute_handles.get(&pipeline).ok_or(Error::Invalid)?;
            let (compute,_)=self.compute.get_mut(identity).ok_or(Error::Backend)?;
            let dynamic=compute.bind_address((base+i) as u32,address).map_err(|e|{eprintln!("V06Q bind: {e}");Error::Backend})?;
            commands.push((compute.pipeline,compute.layout,compute.set,dynamic,push));
        }
        Ok(commands)
    }
    fn record_compute(d:&Device,cb:vk::CommandBuffer,commands:&[NativeDispatch]){
        unsafe{
            let mut previous=vk::Pipeline::null();
            for (i,command) in commands.iter().enumerate(){
                let &(pipe,layout,set,dynamic,ref push)=command;
                if i!=0{
                    let barriers=[vk::MemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                        .src_access_mask(vk::AccessFlags2::SHADER_STORAGE_WRITE)
                        .dst_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                        .dst_access_mask(vk::AccessFlags2::SHADER_STORAGE_READ|vk::AccessFlags2::SHADER_STORAGE_WRITE)];
                    d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
                }
                if previous!=pipe{
                    d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,pipe);
                    previous=pipe;
                }
                if !same_compute_push(i.checked_sub(1).map(|p|&commands[p]),command){
                    d.cmd_push_constants(cb,layout,vk::ShaderStageFlags::COMPUTE,0,push);
                }
                d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::COMPUTE,layout,1,&[set],&[dynamic]);
                d.cmd_dispatch(cb,1,1,1);
            }
        }
    }
    pub(crate) fn compute_batch(&mut self,items:&[[u64;3]])->Result<()>{
        let addresses=self.plan_compute(items)?;
        self.drain()?;
        let commands=self.prepare_compute(items,addresses,0)?;
        self.submit(|d,cb|Self::record_compute(d,cb,&commands))?;
        for &[_,_,offset] in items{println!("V06Q DISPATCH words=64 offset={offset}");}
        println!("V06 COMPUTE_BATCH dispatches={} submissions=1",items.len());Ok(())
    }
    pub(crate) fn graphics_create(&mut self,dir:&std::path::Path,data:&[u8],dxgi:u32)->Result<u64>{
        let (format,_)=self.color_format(dxgi)?;
        if !self.graphics{return Err(Error::Invalid);}
        let resolve_start=pipeline_timing(self.pipeline_timings);
        if self.graphics_handles.len()>=128{return Err(Error::Limit);}
        if self.library.is_none(){
            self.library=Some(crate::programs::Library::load(dir).map_err(|e|{eprintln!("V06I library: {e}");Error::Backend})?);
        }
        let (index,package)=self.library.as_ref().ok_or(Error::Backend)?.resolve(data)
            .map_err(|_|Error::Invalid)?.ok_or(Error::Invalid)?;
        // Fixed graphics state is validated by the PE boundary; format is
        // the one variable native pipeline state in this bounded profile.
        report_pipeline_timing(resolve_start,"graphics","resolve");
        let identity=(index,dxgi);
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let create_start=pipeline_timing(self.pipeline_timings);
        if let Some((_,refs))=self.pipelines.get_mut(&identity){
            *refs=refs.checked_add(1).ok_or(Error::Limit)?;
            println!("V06I PIPELINE_REUSE id={id} refs={refs}");
            report_pipeline_timing(create_start,"graphics","active_hit");
        }else if let Some(pipeline)=self.idle_graphics.take(&identity){
            self.pipelines.insert(identity,(pipeline,1));
            println!("V06I PIPELINE_IDLE_HIT id={id}");
            report_pipeline_timing(create_start,"graphics","idle_hit");
        }else{
            // The original active graphics handle cap remains unchanged;
            // idle objects never consume an active guest handle.
            let driver_start=pipeline_timing(self.pipeline_timings);
            let pipeline=crate::gpu::PersistentGraphics::new(&self.instance,self.physical,&self.device,self.cache,&package.vs,&package.ps,format)
                .map_err(|e|{eprintln!("V06I pipeline: {e}");Error::Backend})?;
            report_pipeline_timing(driver_start,"graphics","driver_create");
            self.pipelines.insert(identity,(pipeline,1));
            println!("V06I PIPELINE_CREATE id={id} live={}",self.pipelines.len());
        }
        self.graphics_handles.insert(id,identity);self.next=next;
        Ok(id)
    }
    pub(crate) fn graphics_destroy(&mut self,id:u64)->Result<()>{
        let identity=*self.graphics_handles.get(&id).ok_or(Error::Invalid)?;
        let (_,refs)=self.pipelines.get_mut(&identity).ok_or(Error::Backend)?;
        *refs=refs.checked_sub(1).ok_or(Error::Backend)?;
        let last=*refs==0;
        self.graphics_handles.remove(&id);
        if last{
            let (pipeline,_)=self.pipelines.remove(&identity).ok_or(Error::Backend)?;
            self.idle_graphics.retire(identity,pipeline);
        }
        Ok(())
    }
    fn image_range()->vk::ImageSubresourceRange{
        vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1)
    }
    // Packet records: op,image, arguments. Validate all records against a
    // shadow initialization state before any GPU work. Every image returns
    // to GENERAL between operations. The C ABI is explicitly not guest state.
    fn plan_images(&self,items:&[[u64;6]],initialized:&mut std::collections::BTreeSet<u64>)->Result<Vec<ImageCommand>>{
        if items.is_empty()||items.len()>256{return Err(Error::Invalid);}
        let mut native=Vec::with_capacity(items.len());
        for &[op,id,a,b,c,e] in items{
            let img=self.images.get(&id).ok_or(Error::Invalid)?;
            match op{
                1=>{
                    let rgba=[a,b,c,e].map(|x|u32::try_from(x).map(f32::from_bits));
                    let [Ok(r),Ok(g),Ok(b),Ok(alpha)]=rgba else{return Err(Error::Invalid);};
                    if ![r,g,b,alpha].iter().all(|v|v.is_finite()&&*v>=0.0&&*v<=1.0){return Err(Error::Invalid);}
                    let old=img.initialized||initialized.contains(&id);
                    native.push(ImageCommand::Clear(img.view,img.width,img.height,[r,g,b,alpha],old,img.handle));
                    initialized.insert(id);
                },
                2=>{
                    if e!=0||(!img.initialized&&!initialized.contains(&id))||b%img.texel!=0||c%img.texel!=0||c<u64::from(img.width)*img.texel||c>u64::from(u32::MAX){return Err(Error::Invalid);}
                    let n=c.checked_mul(u64::from(img.height-1)).and_then(|v|v.checked_add(u64::from(img.width)*img.texel)).ok_or(Error::Invalid)?;
                    let (buf,offset)=self.transfer_range(a,b,n)?;
                    if offset%img.texel!=0{return Err(Error::Invalid);}
                    native.push(ImageCommand::Read(img.handle,buf,offset,(c/img.texel) as u32,img.width,img.height));
                },
                4=>{
                    if e!=0||b%img.texel!=0||c%img.texel!=0||c<u64::from(img.width)*img.texel||c>u64::from(u32::MAX){return Err(Error::Invalid);}
                    let n=c.checked_mul(u64::from(img.height-1)).and_then(|v|v.checked_add(u64::from(img.width)*img.texel)).ok_or(Error::Invalid)?;
                    let (buf,offset)=self.transfer_range(a,b,n)?;
                    if offset%img.texel!=0{return Err(Error::Invalid);}
                    let old=img.initialized||initialized.contains(&id);
                    native.push(ImageCommand::Upload(img.handle,buf,offset,(c/img.texel) as u32,img.width,img.height,old));
                    initialized.insert(id);
                },
                5=>{
                    if id==a||b!=0||c!=0||e!=0{return Err(Error::Invalid);}
                    let src=self.images.get(&a).ok_or(Error::Invalid)?;
                    if src.format!=img.format||src.width!=img.width||src.height!=img.height||
                        (!src.initialized&&!initialized.contains(&a)){return Err(Error::Invalid);}
                    let old=img.initialized||initialized.contains(&id);
                    native.push(ImageCommand::Copy(src.handle,img.handle,img.width,img.height,old));
                    initialized.insert(id);
                },
                3=>{
                    if !img.initialized&&!initialized.contains(&id){return Err(Error::Invalid);}
                    let identity=self.graphics_handles.get(&a).ok_or(Error::Invalid)?;
                    let pipeline=self.pipelines.get(identity).map(|(p,_)|p).filter(|p|p.format==img.format).ok_or(Error::Invalid)?;
                    let color=[b as u32,(b>>32) as u32,c as u32,(c>>32) as u32];
                    if !color.iter().all(|&v|matches!(v,0|0x3f800000)){return Err(Error::Invalid);}
                    let rect=[e as u16 as u32,(e>>16) as u16 as u32,(e>>32) as u16 as u32,(e>>48) as u16 as u32];
                    if rect[2]==0||rect[3]==0||rect[0]+rect[2]>img.width||rect[1]+rect[3]>img.height{return Err(Error::Invalid);}
                    let mut push=[0u8;128];
                    for (i,v) in color.iter().enumerate(){push[i*4..i*4+4].copy_from_slice(&v.to_ne_bytes());}
                    native.push(ImageCommand::Draw(img.handle,img.view,img.width,img.height,pipeline.pipeline,pipeline.layout,push,rect));
                },
                _=>return Err(Error::Invalid)
            }
        }
        Ok(native)
    }
    fn record_images(d:&Device,cb:vk::CommandBuffer,native:&[ImageCommand]){
        let transition=|d:&Device,cb:vk::CommandBuffer,image:vk::Image,old:vk::ImageLayout,new:vk::ImageLayout|{
            let (stage,access)=if old==vk::ImageLayout::UNDEFINED{(vk::PipelineStageFlags2::NONE,vk::AccessFlags2::NONE)}else{
                (vk::PipelineStageFlags2::ALL_COMMANDS,vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)};
            let barriers=[vk::ImageMemoryBarrier2::default().image(image).subresource_range(Self::image_range())
                .old_layout(old).new_layout(new).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .src_stage_mask(stage).src_access_mask(access).dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
            unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barriers));}
        };
        unsafe{
            let mut draw_state=None;
            for cmd in native.iter().copied(){
                if !matches!(cmd,ImageCommand::Draw(..)){draw_state=None;}
                match cmd{
                    ImageCommand::Clear(view,width,height,rgba,old,image)=>{
                        transition(d,cb,image,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                        let attachment=[vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                            .load_op(vk::AttachmentLoadOp::CLEAR).store_op(vk::AttachmentStoreOp::STORE)
                            .clear_value(vk::ClearValue{color:vk::ClearColorValue{float32:rgba}})];
                        d.cmd_begin_rendering(cb,&vk::RenderingInfo::default().render_area(vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}})
                            .layer_count(1).color_attachments(&attachment));
                        d.cmd_end_rendering(cb);
                        transition(d,cb,image,vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,vk::ImageLayout::GENERAL);
                    },
                    ImageCommand::Read(image,buffer,offset,row,width,height)=>{
                        transition(d,cb,image,vk::ImageLayout::GENERAL,vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
                        let copy=[vk::BufferImageCopy::default().buffer_offset(offset).buffer_row_length(row).buffer_image_height(height)
                            .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1))
                            .image_extent(vk::Extent3D{width,height,depth:1})];
                        d.cmd_copy_image_to_buffer(cb,image,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,buffer,&copy);
                        transition(d,cb,image,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,vk::ImageLayout::GENERAL);
                    },
                    ImageCommand::Upload(image,buffer,offset,row,width,height,old)=>{
                        transition(d,cb,image,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::TRANSFER_DST_OPTIMAL);
                        let copy=[vk::BufferImageCopy::default().buffer_offset(offset).buffer_row_length(row).buffer_image_height(height)
                            .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1))
                            .image_extent(vk::Extent3D{width,height,depth:1})];
                        d.cmd_copy_buffer_to_image(cb,buffer,image,vk::ImageLayout::TRANSFER_DST_OPTIMAL,&copy);
                        transition(d,cb,image,vk::ImageLayout::TRANSFER_DST_OPTIMAL,vk::ImageLayout::GENERAL);
                    },
                    ImageCommand::Copy(source,dest,width,height,old)=>{
                        transition(d,cb,source,vk::ImageLayout::GENERAL,vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
                        transition(d,cb,dest,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::TRANSFER_DST_OPTIMAL);
                        let sub=vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
                        let region=[vk::ImageCopy::default().src_subresource(sub).dst_subresource(sub).extent(vk::Extent3D{width,height,depth:1})];
                        d.cmd_copy_image(cb,source,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,dest,vk::ImageLayout::TRANSFER_DST_OPTIMAL,&region);
                        transition(d,cb,source,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,vk::ImageLayout::GENERAL);
                        transition(d,cb,dest,vk::ImageLayout::TRANSFER_DST_OPTIMAL,vk::ImageLayout::GENERAL);
                    },
                    ImageCommand::Draw(image,view,width,height,pipeline,layout,push,rect)=>{
                        transition(d,cb,image,vk::ImageLayout::GENERAL,vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                        let next=DrawState{pipeline,layout,extent:[width,height],rect,push};
                        let [reuse_pipeline,reuse_viewport,reuse_scissor,reuse_push]=draw_reuse(draw_state.as_ref(),&next);
                        crate::gpu::draw_persistent_view(d,cb,view,pipeline,layout,width,height,
                            crate::texture::DrawRect{x:rect[0],y:rect[1],width:rect[2],height:rect[3]},
                            &push,reuse_pipeline,reuse_viewport,reuse_scissor,reuse_push);
                        draw_state=Some(next);
                        transition(d,cb,image,vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,vk::ImageLayout::GENERAL);
                    }
                }
                // Also orders overlapping destination buffer writes.
                let barriers=[vk::MemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .src_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
                d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
            }
        }
    }
    pub(crate) fn image_batch(&mut self,items:&[[u64;6]])->Result<()>{
        let mut initialized=std::collections::BTreeSet::new();
        let native=self.plan_images(items,&mut initialized)?;
        self.submit(|d,cb|Self::record_images(d,cb,&native))?;
        for id in initialized{self.images.get_mut(&id).ok_or(Error::Backend)?.initialized=true;}
        println!("V06G IMAGE_BATCH count={} submissions=1",native.len());
        Ok(())
    }
    /// One native command buffer for the complete ordered guest submission.
    /// Validate resource ranges and image initialization across the whole
    /// stream before writing root data or recording any Vulkan command.
    pub(crate) fn inline_layout(&self,data:&[u8])->Result<[u32;32]>{
        if self.arena_capacity.is_none()||!self.policy.inline_roots{return Err(Error::Invalid);}
        let signature=crate::containers::root_signature(data).map_err(|_|Error::Invalid)?;
        let layout=crate::rootsig::inline_compute_layout_profile(&signature,self.policy.buffer_tables).map_err(|_|Error::Invalid)?;
        let mut result=[0u32;32];result[0]=layout.parameters.len() as u32;result[1]=layout.user_sgprs;
        for (i,&(kind,start,count)) in layout.parameters.iter().enumerate(){result[i+2]=(kind<<16)|(start<<8)|count;}
        Ok(result)
    }
    fn plan_inline(&self,pipeline:u64,args:&[[u64;7]],uploads:&mut BTreeMap<u64,[u8;32]>)->Result<RootData>{
        if args.len()!=32{return Err(Error::Invalid);}
        let identity=self.compute_handles.get(&pipeline).ok_or(Error::Invalid)?;
        let layout=self.compute.get(identity).and_then(|p|p.0.inline.as_ref()).ok_or(Error::Invalid)?;
        let arena=self.arena.as_ref().ok_or(Error::Invalid)?;
        let mut push=[0u8;128];let mut used=[false;32];
        for &(kind,start,count) in &layout.parameters{
            let i=start as usize;used[i..i+count as usize].fill(true);
            if kind==0{
                let a=args[i];if a[2]!=0||a[3]!=0{return Err(Error::Invalid);}
                let &(backing,offset,size,slot)=self.table_snapshots.get(&a[1]).ok_or(Error::Invalid)?;
                let va=self.arena_offset(backing,offset,size)?;
                let data=crate::descriptor::raw_buffer_vsharp(va,size).map_err(|_|Error::Invalid)?;
                let table_offset=u32::try_from(slot.offset).map_err(|_|Error::Invalid)?;
                uploads.insert(slot.offset,data);
                push[i*4..i*4+4].copy_from_slice(&table_offset.to_le_bytes());
            }else if kind==1{
                for j in i..i+count as usize{
                    let a=args[j];if a[1]!=0||a[2]!=0||a[3]>u32::MAX as u64{return Err(Error::Invalid);}
                    push[j*4..j*4+4].copy_from_slice(&(a[3] as u32).to_le_bytes());
                }
            }else{
                let a=args[i];if a[3]!=0||args[i+1][1..4]!=[0;3]{return Err(Error::Invalid);}
                if self.table_snapshots.contains_key(&a[1]){return Err(Error::Invalid);}
                let p=self.placed.get(&a[1]).ok_or(Error::Invalid)?;
                let b=self.live.get(&p.heap).filter(|b|b.arena_slot.is_some()).ok_or(Error::Invalid)?;
                let align=if kind==2{256}else{4};let minimum=if kind==2{256}else{4};
                if a[2]%align!=0||a[2].checked_add(minimum).ok_or(Error::Invalid)?>p.size{return Err(Error::Invalid);}
                let va=b.offset.checked_add(p.offset).and_then(|v|v.checked_add(a[2])).filter(|&v|v>0&&v<u32::MAX as u64).ok_or(Error::Invalid)?;
                push[i*4..i*4+8].copy_from_slice(&va.to_le_bytes());
            }
        }
        for (i,a) in args.iter().enumerate(){if a[0]!=43||a[4..].iter().any(|&v|v!=0)||(!used[i]&&a[1..4]!=[0;3]){return Err(Error::Invalid);}}
        Ok((arena.backing.address,push))
    }
    pub(crate) fn ordered_batch(&mut self,items:&[[u64;7]])->Result<()>{
        if items.is_empty()||items.len()>6464{return Err(Error::Invalid);}
        enum Plan{
            Copy(Vec<NativeCopy>),
            Compute(Vec<[u64;3]>,Vec<RootData>,usize),
            Image(Vec<ImageCommand>),
        }
        let mut plans=Vec::new();
        let mut table_uploads=BTreeMap::new();
        let mut initialized=std::collections::BTreeSet::new();
        let (mut copies,mut computes,mut images)=(0usize,0usize,0usize);
        let mut start=0;
        while start<items.len(){
            let kind=items[start][0];
            if kind==42{
                let head=items[start];let end=start.checked_add(33).filter(|&n|n<=items.len()).ok_or(Error::Invalid)?;
                if computes>=64||head[2..].iter().any(|&v|v!=0){return Err(Error::Invalid);}
                let data=self.plan_inline(head[1],&items[start+1..end],&mut table_uploads)?;
                plans.push(Plan::Compute(vec![[head[1],0,0]],vec![data],computes));computes+=1;start=end;continue;
            }
            let end=start+items[start..].iter().take_while(|r|r[0]==kind).count();
            let group=&items[start..end];
            match kind{
                16=>{
                    copies+=group.len();if copies>4096||group.iter().any(|r|r[6]!=0){return Err(Error::Invalid);}
                    let values:Vec<[u64;5]>=group.iter().map(|r|r[1..6].try_into().unwrap()).collect();
                    plans.push(Plan::Copy(self.plan_copies(&values)?));
                },
                38=>{
                    let base=computes;computes+=group.len();
                    if computes>64||group.iter().any(|r|r[4..].iter().any(|&v|v!=0)){return Err(Error::Invalid);}
                    let values:Vec<[u64;3]>=group.iter().map(|r|r[1..4].try_into().unwrap()).collect();
                    let addresses=self.plan_compute(&values)?;
                    plans.push(Plan::Compute(values,addresses,base));
                },
                21=>{
                    images+=group.len();if images>256{return Err(Error::Invalid);}
                    let values:Vec<[u64;6]>=group.iter().map(|r|r[1..].try_into().unwrap()).collect();
                    plans.push(Plan::Image(self.plan_images(&values,&mut initialized)?));
                },
                _=>return Err(Error::Invalid),
            }
            start=end;
        }
        self.drain()?;
        let native=plans.into_iter().map(|plan|match plan{
            Plan::Copy(p)=>Ok(OrderedGroup::Copy(p)),
            Plan::Image(p)=>Ok(OrderedGroup::Image(p)),
            Plan::Compute(p,a,base)=>Ok(OrderedGroup::Compute(self.prepare_compute(&p,a,base)?)),
        }).collect::<Result<Vec<_>>>()?;
        let table_buffer=if table_uploads.is_empty(){None}else{Some(self.arena.as_ref().ok_or(Error::Backend)?.backing.handle)};
        let policy=self.copy_policy;
        self.submit(|d,cb|{
            if let Some(buffer)=table_buffer{
                unsafe{
                    for (&offset,data) in &table_uploads{d.cmd_update_buffer(cb,buffer,offset,data);}
                    let barriers=[vk::MemoryBarrier2::default()
                        .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                        .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                        .dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
                    d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
                }
            }
            for (i,group) in native.iter().enumerate(){
                if i!=0{
                    let barriers=[vk::MemoryBarrier2::default()
                        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                        .src_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)
                        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                        .dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
                    unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));}
                }
                match group{
                    OrderedGroup::Copy(p)=>Self::record_copies(d,cb,p,policy),
                    OrderedGroup::Image(p)=>Self::record_images(d,cb,p),
                    OrderedGroup::Compute(p)=>Self::record_compute(d,cb,p),
                }
            }
        })?;
        for id in initialized{self.images.get_mut(&id).ok_or(Error::Backend)?.initialized=true;}
        if !table_uploads.is_empty(){
            println!("V06 TABLE_BATCH_UPLOAD snapshots={} bytes={} extra_submissions=0",table_uploads.len(),table_uploads.len()*32);
        }
        println!("V06 MIXED_NATIVE groups={} dispatches={computes} copies={copies} image_ops={images} submissions=1",native.len());
        Ok(())
    }
    pub(crate) fn present(&mut self,id:u64,token:u64)->Result<()>{
        let image=self.images.get(&id).filter(|i|i.initialized&&i.format==vk::Format::R8G8B8A8_UNORM).ok_or(Error::Invalid)?;
        let (source,width,height)=(image.handle,image.width,image.height);
        let loaders=self.present_loaders.clone().ok_or(Error::Invalid)?;
        let mut presenter=match self.presenter.take(){
            Some(p)=>p,
            None=>crate::presentation::Presenter::new(loaders,&self.instance,&self.device,self.physical,self.family,width,height)
                .map_err(|e|{eprintln!("V06S initialization: {e}");Error::Backend})?,
        };
        let result=(||->Result<()>{
            if !presenter.dynamic()&&(presenter.width!=width||presenter.height!=height){return Err(Error::Invalid);}
            for _ in 0..2{
            if !presenter.prepare(width,height).map_err(|e|{eprintln!("MVP WSI prepare: {e}");Error::Backend})?{return Err(Error::Invalid);}
            let (index,dest,old,acquired,finished)=presenter.acquire().map_err(|e|{eprintln!("V06S acquire: {e}");Error::Backend})?;
            // Acquire may have rebuilt the chain. Read the actual destination
            // extent afterwards; source extent remains unchanged.
            let (dw,dh)=(presenter.width,presenter.height);
            self.enqueue_with_wsi(|d,cb|unsafe{
                let transition=|image,old,new,src_stage,src_access,dst_stage,dst_access|{
                    let barriers=[vk::ImageMemoryBarrier2::default().image(image).subresource_range(Self::image_range())
                        .old_layout(old).new_layout(new).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .src_stage_mask(src_stage).src_access_mask(src_access).dst_stage_mask(dst_stage).dst_access_mask(dst_access)];
                    d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barriers));
                };
                let all=vk::PipelineStageFlags2::ALL_COMMANDS;let transfer=vk::PipelineStageFlags2::ALL_TRANSFER;let none=vk::PipelineStageFlags2::NONE;
                let access=vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE;let na=vk::AccessFlags2::NONE;
                transition(source,vk::ImageLayout::GENERAL,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,all,access,transfer,vk::AccessFlags2::TRANSFER_READ);
                transition(dest,old,vk::ImageLayout::TRANSFER_DST_OPTIMAL,none,na,transfer,vk::AccessFlags2::TRANSFER_WRITE);
                let sub=vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
                let ext=[vk::Offset3D{x:0,y:0,z:0},vk::Offset3D{x:width as i32,y:height as i32,z:1}];
                let dst_ext=[vk::Offset3D{x:0,y:0,z:0},vk::Offset3D{x:dw as i32,y:dh as i32,z:1}];
                let region=[vk::ImageBlit::default().src_subresource(sub).src_offsets(ext).dst_subresource(sub).dst_offsets(dst_ext)];
                d.cmd_blit_image(cb,source,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,dest,vk::ImageLayout::TRANSFER_DST_OPTIMAL,&region,vk::Filter::NEAREST);
                transition(source,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,vk::ImageLayout::GENERAL,transfer,vk::AccessFlags2::TRANSFER_READ,all,access);
                transition(dest,vk::ImageLayout::TRANSFER_DST_OPTIMAL,vk::ImageLayout::PRESENT_SRC_KHR,transfer,vk::AccessFlags2::TRANSFER_WRITE,none,na);
            },Some((acquired,finished)))?;
            let presented=presenter.present(self.queue,index,token).map_err(|e|{eprintln!("V06S present: {e}");Error::Backend});
            self.drain()?;
            if presented?{return Ok(());}
            }
            eprintln!("MVP WSI out of date after bounded retry");Err(Error::Backend)
        })();
        self.presenter=Some(presenter);result
    }
    pub(crate) fn image_destroy(&mut self,id:u64)->Result<()>{
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        if let Some((pool,offset,size))=img.placement{
            let h=self.image_heaps.get(&pool).ok_or(Error::Backend)?;
            if h.ranges.get(&offset).copied()!=Some((offset+size,id)){return Err(Error::Backend);}
        }
        let img=self.images.remove(&id).ok_or(Error::Backend)?;
        unsafe{self.device.destroy_image_view(img.view,None);self.device.destroy_image(img.handle,None);}
        if let Some((pool,offset,_))=img.placement{
            let h=self.image_heaps.get_mut(&pool).ok_or(Error::Backend)?;
            h.ranges.remove(&offset);
            self.release_image_heap_if_unused(pool)
        }else{
            unsafe{self.device.free_memory(img.memory,None);}
            self.logical-=u64::from(img.width)*u64::from(img.height)*img.texel;self.allocated-=img.allocated;self.heap_usage[img.heap]-=img.allocated;Ok(())
        }
    }
    pub(crate) fn destroy(&mut self,id:u64)->Result<()>{
        if self.heaps.contains_key(&id){return Err(Error::Invalid);}
        if let Some(bytes)=self.evicted.remove(&id){self.logical-=bytes.len() as u64;self.evicted_bytes-=bytes.len() as u64;self.residency_refs.remove(&id);return Ok(());}
        let slot=self.live.get(&id).ok_or(Error::Invalid)?.arena_slot;
        if let Some(slot)=slot{
            self.drain()?;
            let done=self.completed_timeline()?;
            let arena=self.arena.as_mut().ok_or(Error::Backend)?;
            arena.ranges.release_completed(slot,done).map_err(|_|Error::Backend)?;
        }
        let b=self.live.remove(&id).ok_or(Error::Invalid)?;
        self.residency_refs.remove(&id);
        if b.arena_slot.is_none(){unsafe{b.free_owned(&self.device);}}
        else{println!("V06 GPU_ARENA_RETIRE id={id} offset={}",b.offset);}
        self.logical-=b.size;self.allocated-=b.allocated;self.heap_usage[b.heap]-=b.allocated;Ok(())
    }
}
impl Drop for Store{
    fn drop(&mut self){
        unsafe{
            let _=self.device.device_wait_idle();
            self.presenter.take();
            self.device.destroy_command_pool(self.pool,None);
            self.compute_handles.clear();self.compute.clear();self.graphics_handles.clear();self.pipelines.clear();self.idle_compute.clear();self.idle_graphics.clear();
            for i in self.images.values(){self.device.destroy_image_view(i.view,None);self.device.destroy_image(i.handle,None);if i.placement.is_none(){self.device.free_memory(i.memory,None);}}
            for h in self.image_heaps.values(){self.device.free_memory(h.memory,None);}
            for b in self.live.values().filter(|b|b.arena_slot.is_none()){b.free_owned(&self.device);}
            for b in self.sparse.values(){
                self.device.destroy_buffer(b.handle,None);
                for page in b.pages.values(){if let SparsePage::Owned(memory)=page{self.device.free_memory(*memory,None);}}
            }
            for v in self.tile_views.values(){self.device.destroy_buffer(v.handle,None);}
            for p in self.tile_pools.values(){self.device.free_memory(p.memory,None);}
            if let Some(a)=self.arena.take(){a.backing.free_owned(&self.device);}
        }
    }
}

#[cfg(test)]
mod descriptor_arena_tests {
    use crate::recycle::Arena;
    #[test]
    fn compact_tables_share_alignment_gap_and_retire_safely(){
        let mut a=Arena::new(3*65536).unwrap();
        a.allocate(65536,65536).unwrap();
        let tables:Vec<_>=(0..256).map(|_|a.allocate(32,32).unwrap()).collect();
        assert_eq!(tables[0].offset,65536);
        assert_eq!(tables[255].offset+32,65536+8192);
        let resource=a.allocate(65536,65536).unwrap();
        assert_eq!(resource.offset,2*65536);
        for t in &tables{a.retire(t.id,4).unwrap();}
        assert_eq!(a.collect(3,|_|panic!("premature table reuse")).unwrap(),0);
        assert!(a.allocate(65536,65536).is_err());
        assert_eq!(a.collect(4,|_|{}).unwrap(),256);
        let replacement=a.allocate(65536,65536).unwrap();
        assert_eq!(replacement.offset,65536);
        assert!(a.resolve(tables[0].id).is_err());
    }
}

#[cfg(test)]
mod sparse_transition_tests{
    use super::*;
    #[test]
    fn replacement_and_idempotence_never_alias(){
        let old=Some(SparsePage::Tile{pool:5,index:9});
        assert!(tile_transition(1,65536,5,10,old,None).unwrap());
        assert!(tile_transition(1,65536,6,9,old,None).unwrap());
        assert!(!tile_transition(1,65536,5,9,old,Some((1,65536))).unwrap());
        assert!(matches!(tile_transition(1,65536,5,9,old,None),Err(Error::Backend)));
        assert!(matches!(tile_transition(1,65536,5,10,old,Some((2,0))),Err(Error::Invalid)));
        assert!(matches!(tile_transition(1,65536,5,10,None,Some((1,0))),Err(Error::Invalid)));
        assert!(matches!(tile_transition(1,65536,5,10,Some(SparsePage::Owned(vk::DeviceMemory::null())),None),Err(Error::Invalid)));
    }
}
