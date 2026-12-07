// SPDX-License-Identifier: GPL-3.0-only
//! V06C: bounded persistent coherent buffers on one Vulkan device.
//! The buffer API is independent of the batch-local V04 fixture handles.
use ash::{vk,Device,Instance};
use ash::vk::Handle;
use std::collections::{BTreeMap,BTreeSet,VecDeque};
#[path="sparse_images.rs"]
mod sparse_images;
pub(crate) const MAX_BYTES:u64=16*1024*1024;
const MAX_ALLOCATED:u64=64*1024*1024;
const MIB:u64=1024*1024;
const MAX_RUNTIME_RESOURCE:u64=1024*MIB;
// Driver usage is an estimate of this process, not incremental memory.
// Keep at least our independently accounted backing bytes in the estimate.
// Never subtract our allocations a second time from driver headroom.
fn heap_for_type(props:&vk::PhysicalDeviceMemoryProperties,ty:u32)->usize{
    props.memory_types[ty as usize].heap_index as usize
}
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
struct ImageHeap{memory:vk::DeviceMemory,ty:u32,heap:usize,bytes:u64,open:bool,independent:bool,ranges:BTreeMap<u64,(u64,u64)>}
struct Placed{heap:u64,offset:u64,size:u64,reserved:u64,pin:std::sync::Arc<()>}
/// A retained translation into the existing compiler's bounded GPU aperture.
/// Guest addresses never enter this structure.
struct ArenaPointer{base:u64,offset:u32,bytes:u64,_pin:std::sync::Arc<()>}
/// Explicit, already corroborated source for one physical descriptor slot.
/// RawBuffer is the compiler's reviewed stride-zero V# encoding, NOT a
/// general decoder for original Xbox CBV bytes.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) enum GraphicsPhysicalSource{
    Sampled(crate::descriptor::Key),
    RawBuffer{resource:u64,offset:u64,bytes:u64},
    /// The caller resolves the guest address from this exact CBV record to
    /// the specified live native allocation and offset. Preserve its format.
    ConstantBuffer{resource:u64,offset:u64,record:crate::descriptor::Key},
}
/// A guest buffer registration captured from the trusted provider's live
/// VA index. This is a private execution input, not a shader-controlled
/// address. The provider must retain the registration through capture.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct GraphicsGuestBuffer{
    pub guest_base:u64,pub resource:u64,pub resource_offset:u64,pub bytes:u64,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct GraphicsPhysicalRow{
    pub byte_offset:u32,pub source:GraphicsPhysicalSource,
}
/// Root identity and stage visibility travel with a materialized table.
/// A raw physical table has no such provenance and cannot satisfy a root
/// pointer request just because it has the right native aperture address.
#[derive(Clone,Debug,Eq,PartialEq)]
struct GraphicsTableOrigin{
    signature:crate::rootsig::Signature,
    parameter:usize,
    stages:u32,
    // Logical descriptor -> (physical byte offset, consuming stages, DWORD extent).
    slots:BTreeMap<u32,(u32,u32,u32)>,
}
impl GraphicsTableOrigin{
    fn matches(&self,signature:&crate::rootsig::Signature,parameter:usize,stage:u32)->bool{
        matches!(stage,1|5)&&self.parameter==parameter&&self.stages&(1<<stage)!=0&&self.signature==*signature
    }
    fn word(&self,signature:&crate::rootsig::Signature,parameter:usize,stage:u32,
        descriptor:u32,word:u32,data:&[u8])->Option<u32>{
        if !self.matches(signature,parameter,stage){return None;}
        let &(offset,stages,words)=self.slots.get(&descriptor)?;
        if stages&(1<<stage)==0||word>=words{return None;}
        let at=(offset as usize).checked_add((word as usize).checked_mul(4)?)?;
        let end=at.checked_add(4)?;
        Some(u32::from_le_bytes(data.get(at..end)?.try_into().ok()?))
    }
}
/// Raw physical tables can only satisfy an exact original-pair plan,
/// never a logical root descriptor or a different shader pair.
struct RawGraphicsTableOrigin{
    identity:[u8;32],signature:crate::rootsig::Signature,stages:u32,
}
impl RawGraphicsTableOrigin{
    fn matches(&self,identity:[u8;32],signature:&crate::rootsig::Signature,parameter:usize,stage:u32)->bool{
        parameter==0&&matches!(stage,1|5)&&self.stages&(1<<stage)!=0&&
            self.identity==identity&&self.signature==*signature
    }
}
struct GraphicsPhysicalTable{
    origin:Option<GraphicsTableOrigin>,
    raw_origin:Option<RawGraphicsTableOrigin>,
    // Exact relocated native resource records; never guest pointers.
    // Sampler tables retain their exact packed 16-byte records as well.
    // The proof can propagate these immutable bytes, never mutable CBV data.
    data:Vec<u8>,
    pointer:ArenaPointer,
    _buffers:Vec<ArenaPointer>,
    _images:Vec<std::sync::Arc<RegisteredView>>,
    _samplers:Vec<crate::retail_compute::NativeSampler>,
    image_keys:BTreeSet<crate::descriptor::Key>,
    sampler_keys:BTreeSet<[u32;4]>,
    sampler_table:bool,
}
/// Immutable payload plus placement holds. Releasing a materialized table
/// while a recorded argument snapshot holds it is forbidden.
pub(crate) struct GraphicsArgumentSnapshot{
    pub payloads:crate::rootsig::GraphicsStagePayloads,
    arena_base:u64,
    image_keys:BTreeSet<crate::descriptor::Key>,
    sampler_keys:BTreeSet<[u32;4]>,
    _tables:Vec<std::sync::Arc<()>>,
}
/// Native descriptor sets retain real view/sampler ownership; the backing
/// buffer is a private Store allocation held through the pending ticket.
enum GraphicsHeapPin{
    Image{_view:std::sync::Arc<RegisteredView>},
    Sampler{_sampler:std::sync::Arc<crate::retail_compute::NativeSampler>},
    Backing,
}
/// Immutable native PSO state. Resource identities and dynamic draw data
/// are deliberately excluded from the variant key.
#[derive(Clone,Debug,Eq,PartialEq)]
pub(crate) struct BindlessPipelineState{
    pub key:crate::gpu::RetailRasterKey,
    pub input:Option<crate::vertex_input::Spec>,
    pub depth:Option<crate::graphics_state::DepthStencil>,
    pub extra:Vec<crate::gpu::RetailRasterKey>,
    pub profile:crate::graphics_state::RasterProfile,
}
struct PreparedRasterVariant{
    vs:Vec<u32>,ps:Vec<u32>,state:BindlessPipelineState,
    raster:std::sync::Arc<crate::gpu::BindlessRetailRaster>,
}
const PREPARED_GRAPHICS_VARIANTS:usize=16;
struct PendingGraphicsHeapDraw{
    _batch:crate::retail_vk_descriptor::GraphicsHeapBatch<GraphicsHeapPin>,
    _raster:std::sync::Arc<crate::gpu::BindlessRetailRaster>,
    _arguments:GraphicsArgumentSnapshot,
    _inputs:Vec<ArenaPointer>,
    backing:u64,colors:Vec<u64>,depth:Option<u64>,recorded:bool,
}
fn graphics_table_extent(plan:&crate::containers::GraphicsPhysicalBindings,rows:&[GraphicsPhysicalRow])->Result<usize>{
    if plan.resources.is_empty()||plan.resources.len()>32||plan.resources.len()!=rows.len(){return Err(Error::Invalid);}
    let mut seen=std::collections::BTreeSet::new();
    let mut extent=0usize;
    for r in &plan.resources{
        if r.byte_offset%32!=0||r.byte_offset>=1024||!seen.insert(r.byte_offset){return Err(Error::Invalid);}
        let mut matches=rows.iter().filter(|v|v.byte_offset==r.byte_offset);
        let row=matches.next().ok_or(Error::Invalid)?;
        if matches.next().is_some()||!matches!((r.class,row.source),
            (0,GraphicsPhysicalSource::Sampled(_))|(2,GraphicsPhysicalSource::RawBuffer{..}|GraphicsPhysicalSource::ConstantBuffer{..})){
            return Err(Error::Invalid);
        }
        extent=extent.max(r.byte_offset as usize+32);
    }
    Ok(extent)
}
fn checked_aperture_offset(heap_offset:u64,placed_offset:u64,resource_size:u64,
    offset:u64,bytes:u64,capacity:u64,alignment:u64)->Result<u32>{
    if bytes==0||!alignment.is_power_of_two()||
        offset.checked_add(bytes).is_none_or(|end|end>resource_size){return Err(Error::Invalid);}
    let start=heap_offset.checked_add(placed_offset).and_then(|v|v.checked_add(offset)).ok_or(Error::Invalid)?;
    let end=start.checked_add(bytes).ok_or(Error::Invalid)?;
    if start==0||start%alignment!=0||end>capacity||end>u64::from(u32::MAX)+1{return Err(Error::Invalid);}
    u32::try_from(start).map_err(|_|Error::Invalid)
}
const PLACEMENT_ALIGN:u64=65536;
#[derive(Clone,Copy,PartialEq,Eq)]
enum ImageDimension { Line { mips:u32 }, Plane, MipPlane { mips:u32 }, Volume }
use ImageDimension::{Line,Plane,MipPlane,Volume};
impl ImageDimension {
    fn mips(self)->u32 { match self {Line{mips}|MipPlane{mips}=>mips,_=>1} }
    fn is_line(self)->bool { matches!(self,Line{..}) }
    fn is_mip_plane(self)->bool { matches!(self,MipPlane{..}) }
    fn image_type(self)->vk::ImageType {
        match self { Line{..}=>vk::ImageType::TYPE_1D,Plane|MipPlane{..}=>vk::ImageType::TYPE_2D,Volume=>vk::ImageType::TYPE_3D }
    }
    fn view_type(self,layers:u32)->vk::ImageViewType {
        match (self,layers) {
            (Line{..},1)=>vk::ImageViewType::TYPE_1D,(Line{..},_)=>vk::ImageViewType::TYPE_1D_ARRAY,
            (Plane|MipPlane{..},1)=>vk::ImageViewType::TYPE_2D,(Plane|MipPlane{..},_)=>vk::ImageViewType::TYPE_2D_ARRAY,
            (Volume,_)=>vk::ImageViewType::TYPE_3D,
        }
    }
}
// A batch holds the registered view until its submission retires. The store
// retains its image, bound memory and placement while any such pin exists.
struct RegisteredView { handle:vk::ImageView, descriptor:Option<crate::retail_descriptor::View> }
struct Image{handle:vk::Image,view:vk::ImageView,retail_views:BTreeMap<(crate::descriptor::Key,u32),std::sync::Arc<RegisteredView>>,memory:vk::DeviceMemory,width:u32,height:u32,depth:u32,dimension:ImageDimension,defined_lines:BTreeMap<u32,CopyRanges>,defined_regions:BTreeMap<u32,RectCoverage>,linear_backing:Option<crate::xg::LinearBacking>,microtile:bool,typed_backing:Option<crate::xg::TypedLayout>,packed_storage:bool,logical:u64,samples:u32,format:vk::Format,usage:vk::ImageUsageFlags,texel:u64,allocated:u64,initialized:bool,retail_drawn:bool,heap:usize,placement:Option<(u64,u64,u64)>}
#[derive(Clone,Copy)]
struct LineSlice { image:vk::Image, mip:u32, layer:u32, width:u32 }
impl Image {
    // Committed and independently placed images own their complete memory
    // extent. Shared placed images use their offset within the heap.
    fn physical_extent(&self)->(u64,u64){
        if self.allocated!=0{(0,self.allocated)}
        else{self.placement.map_or((0,0),|(_,offset,bytes)|(offset,bytes))}
    }
    fn block(&self)->u32{crate::retail_format::block_width(self.format)}
    fn copy_shape(&self,w:u32,h:u32,pitch:u64)->Result<(u64,u32)>{
        if w==0||h==0{return Err(Error::Invalid);}
        let block=self.block();
        let row=u64::from(w.div_ceil(block))*self.texel;
        if pitch<row||pitch%self.texel!=0{return Err(Error::Invalid);}
        let bytes=pitch.checked_mul(u64::from(h.div_ceil(block)-1)).and_then(|n|n.checked_add(row)).ok_or(Error::Invalid)?;
        let texels=(pitch/self.texel).checked_mul(u64::from(block)).and_then(|n|u32::try_from(n).ok()).ok_or(Error::Invalid)?;
        Ok((bytes,texels))
    }
    fn block_rect(&self,q:CopyRect,w:u32,h:u32)->bool{
        let b=self.block();
        q.fits(w,h)&&q.x%b==0&&q.y%b==0&&(q.w%b==0||q.x+q.w==w)&&(q.h%b==0||q.y+q.h==h)
    }
    fn region_slice(&self,index:u64)->Result<(u32,LineSlice,u32)>{
        if self.samples!=1||self.packed_storage||self.microtile||
            self.usage.contains(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT)||
            !self.usage.contains(vk::ImageUsageFlags::TRANSFER_SRC|vk::ImageUsageFlags::TRANSFER_DST){return Err(Error::Invalid);}
        if self.dimension.is_mip_plane(){return self.plane_slice(index);}
        // Whole-image legacy state only describes a single layer. Arrays
        // use the mip-plane resource model with independent layout state.
        if self.dimension!=Plane||self.depth!=1||index!=0{return Err(Error::Invalid);}
        Ok((0,LineSlice{image:self.handle,mip:0,layer:0,width:self.width},self.height))
    }
    fn plane_slice(&self,index:u64)->Result<(u32,LineSlice,u32)>{
        let MipPlane{mips}=self.dimension else{return Err(Error::Invalid);};
        let index=u32::try_from(index).map_err(|_|Error::Invalid)?;
        let layer=index/mips;let mip=index%mips;
        if layer>=self.depth{return Err(Error::Invalid);}
        Ok((index,LineSlice{image:self.handle,mip,layer,width:(self.width>>mip).max(1)},(self.height>>mip).max(1)))
    }
    fn line_slice(&self,index:u64)->Result<(u32,LineSlice)> {
        let Line{mips}=self.dimension else {return Err(Error::Invalid);};
        let index=u32::try_from(index).map_err(|_|Error::Invalid)?;
        let layer=index/mips;
        if layer>=self.depth {return Err(Error::Invalid);}
        let mip=index%mips;
        Ok((index,LineSlice{image:self.handle,mip,layer,width:self.width>>mip}))
    }
}
impl LineSlice {
    fn layers(self)->vk::ImageSubresourceLayers {
        vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR)
            .mip_level(self.mip).base_array_layer(self.layer).layer_count(1)
    }
    fn barrier(self,device:&Device,cb:vk::CommandBuffer,old:bool){
        let range=vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(self.mip).level_count(1).base_array_layer(self.layer).layer_count(1);
        let barrier=[vk::ImageMemoryBarrier2::default().image(self.image).subresource_range(range)
            .old_layout(if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED}).new_layout(vk::ImageLayout::GENERAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).src_access_mask(vk::AccessFlags2::MEMORY_WRITE|vk::AccessFlags2::MEMORY_READ)
            .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER).dst_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)];
        unsafe{device.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barrier));}
    }
}
#[derive(Clone,Copy)]
enum ImageCommand{
    PlaneBuffer{slice:LineSlice,buffer:vk::Buffer,offset:u64,row:u32,height:u32,upload:bool,old:bool},
    PlaneCopy{src:LineSlice,dst:LineSlice,height:u32,old:bool},
    RegionBuffer{slice:LineSlice,buffer:vk::Buffer,offset:u64,row:u32,rect:CopyRect,upload:bool,old:bool},
    RegionCopy{src:LineSlice,dst:LineSlice,from:CopyRect,to:CopyRect,old:bool},
    LineBuffer{slice:LineSlice,buffer:vk::Buffer,offset:u64,x:u32,width:u32,upload:bool,old:bool},
    LineCopy{src:LineSlice,dst:LineSlice,src_x:u32,dst_x:u32,width:u32,old:bool},
    Clear(vk::ImageView,u32,u32,vk::ClearColorValue,bool,vk::Image),Read(vk::Image,vk::Buffer,u64,u32,u32,u32,u32,u32),
    Upload(vk::Image,vk::Buffer,u64,u32,u32,u32,u32,u32,bool),Copy(vk::Image,vk::Image,u32,u32,u32,u32,bool),
    Resolve(vk::Image,vk::Image,u32,u32,bool),
    Draw(vk::Image,vk::ImageView,u32,u32,vk::Pipeline,vk::PipelineLayout,[u8;128],[u32;4]),
    RetailDraw(vk::Image,vk::ImageView,u32,u32,vk::Pipeline,vk::PipelineLayout,vk::DescriptorSet,u32,u32,u32,bool),
    RetailMultiDraw(vk::Image,vk::ImageView,u32,u32,vk::Pipeline,vk::PipelineLayout,[vk::DescriptorSet;32],usize,u32,u32,u32,bool)}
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
#[derive(Default,Clone)]
struct CopyRanges(BTreeMap<u64,u64>);
impl CopyRanges{
    fn covers(&self,start:u64,end:u64)->bool {
        self.0.range(..=start).next_back().is_some_and(|(_, &limit)|end<=limit)
    }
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
// Compact rectangular coverage, separate from full-subresource definition.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct CopyRect{x:u32,y:u32,w:u32,h:u32}
impl CopyRect{
    fn unpack(v:u64)->Self{Self{x:v as u16 as u32,y:(v>>16) as u16 as u32,w:(v>>32) as u16 as u32,h:(v>>48) as u16 as u32}}
    fn fits(self,w:u32,h:u32)->bool{
        self.w!=0&&self.h!=0&&self.x.checked_add(self.w).is_some_and(|n|n<=w)&&self.y.checked_add(self.h).is_some_and(|n|n<=h)
    }
    fn full(w:u32,h:u32)->Self{Self{x:0,y:0,w,h}}
    fn offset(self)->vk::Offset3D{vk::Offset3D{x:self.x as i32,y:self.y as i32,z:0}}
    fn extent(self)->vk::Extent3D{vk::Extent3D{width:self.w,height:self.h,depth:1}}
}
#[derive(Clone,Default)]
struct RectCoverage(Vec<CopyRect>);
impl RectCoverage{
    fn covers(&self,q:CopyRect)->bool{
        let bottom=q.y+q.h;let right=q.x+q.w;
        let mut cuts=vec![q.y,bottom];
        for r in &self.0{
            if r.y>q.y&&r.y<bottom{cuts.push(r.y);}
            let end=r.y+r.h;if end>q.y&&end<bottom{cuts.push(end);}
        }
        cuts.sort_unstable();cuts.dedup();
        for band in cuts.windows(2){
            let mut xs=CopyRanges::default();
            for r in &self.0{
                if r.y<=band[0]&&r.y+r.h>=band[1]{xs.insert(u64::from(r.x),u64::from(r.x+r.w));}
            }
            if !xs.covers(u64::from(q.x),u64::from(right)){return false;}
        }
        true
    }
    fn insert(&mut self,mut q:CopyRect)->Result<()>{
        if self.covers(q){return Ok(());}
        // Coalesce exactly aligned adjacent or overlapping rectangles.
        let mut i=0;
        while i<self.0.len(){
            let r=self.0[i];
            let merge=if r.x==q.x&&r.w==q.w&&r.y<=q.y+q.h&&q.y<=r.y+r.h{
                let end=(r.y+r.h).max(q.y+q.h);q.y=q.y.min(r.y);q.h=end-q.y;true
            }else if r.y==q.y&&r.h==q.h&&r.x<=q.x+q.w&&q.x<=r.x+r.w{
                let end=(r.x+r.w).max(q.x+q.w);q.x=q.x.min(r.x);q.w=end-q.x;true
            }else if q.x<=r.x&&q.y<=r.y&&q.x+q.w>=r.x+r.w&&q.y+q.h>=r.y+r.h{true}
            else{false};
            if merge{self.0.swap_remove(i);i=0;}else{i+=1;}
        }
        if self.0.len()>=128{return Err(Error::Limit);}
        self.0.push(q);Ok(())
    }
}
fn decode_indirect_dispatch(batch:u64,data:&[u8],count:u32,stride:u32,limit:[u32;3])->Result<Vec<[u64;7]>>{
    if data.len()!=indirect_draw_extent(count,stride,12)? as usize{return Err(Error::Invalid);}
    let mut rows=Vec::new();rows.try_reserve_exact(count as usize).map_err(|_|Error::Limit)?;
    for i in 0..count as usize{
        let record=&data[i*stride as usize..i*stride as usize+12];
        let groups=std::array::from_fn::<u32,3,_>(|i|u32::from_le_bytes(record[4*i..4*i+4].try_into().unwrap()));
        if groups.iter().zip(limit).any(|(&n,max)|n>max){return Err(Error::Invalid);}
        if groups.contains(&0){continue;}
        rows.push([79,batch,u64::from(groups[0]),u64::from(groups[1]),u64::from(groups[2]),0,0]);
    }
    Ok(rows)
}
// The last record need not include unused trailing stride padding.
fn indirect_draw_extent(count:u32,stride:u32,record:u32)->Result<u32>{
    if !(1..=64).contains(&count)||!(record..=4096).contains(&stride)||stride%4!=0{
        return Err(Error::Invalid);
    }
    (count-1).checked_mul(stride).and_then(|n|n.checked_add(record)).ok_or(Error::Invalid)
}
fn decode_indirect_draws(template:&crate::vertex_input::DrawRequest,data:&[u8],count:u32,stride:u32)
    ->Result<Vec<crate::vertex_input::DrawRequest>>{
    let indexed=template.index.is_some();
    let record=if indexed{20}else{16};
    if data.len()!=indirect_draw_extent(count,stride,record)? as usize{return Err(Error::Invalid);}
    let mut draws=Vec::new();
    draws.try_reserve_exact(count as usize).map_err(|_|Error::Limit)?;
    for i in 0..count as usize{
        let at=i*stride as usize;
        let word=|j:usize|u32::from_le_bytes(data[at+4*j..at+4*j+4].try_into().unwrap());
        let n=word(0);let instances=word(1);
        if n==0||instances==0{continue;}
        let first=word(2);let base_vertex=if indexed{word(3) as i32}else{0};
        let first_instance=word(if indexed{4}else{3});
        if u64::from(n)*u64::from(instances)>1048576||first.checked_add(n-1).is_none()||
           first_instance.checked_add(instances-1).is_none(){return Err(Error::Invalid);}
        let mut draw=template.clone();
        draw.count=n;draw.instances=instances;draw.first=first;
        draw.base_vertex=base_vertex;draw.first_instance=first_instance;
        draws.push(draw);
    }
    Ok(draws)
}
// Accumulate changes across all command groups, then publish only on success.
#[derive(Default)]
struct ImageWrites {
    whole:std::collections::BTreeSet<u64>,
    lines:BTreeMap<(u64,u32),CopyRanges>,
    regions:BTreeMap<(u64,u32),RectCoverage>,
}
impl ImageWrites {
    fn coverage<'a>(&'a self,img:&'a Image,id:u64,sub:u32)->Option<&'a CopyRanges>{
        self.lines.get(&(id,sub)).or_else(||img.defined_lines.get(&sub))
    }
    fn write(&mut self,img:&Image,id:u64,sub:u32,x:u32,width:u32)->Result<()> {
        let spans=self.lines.entry((id,sub)).or_insert_with(||img.defined_lines.get(&sub).cloned().unwrap_or_default());
        spans.insert(u64::from(x),u64::from(x)+u64::from(width));
        if spans.0.len()>256{return Err(Error::Limit);}
        Ok(())
    }
    fn region_full(&self,img:&Image,id:u64,sub:u32)->bool{
        if img.dimension.is_mip_plane(){self.coverage(img,id,sub).is_some()}
        else{img.initialized||self.whole.contains(&id)}
    }
    fn region_coverage<'a>(&'a self,img:&'a Image,id:u64,sub:u32)->Option<&'a RectCoverage>{
        self.regions.get(&(id,sub)).or_else(||img.defined_regions.get(&sub))
    }
    fn region_readable(&self,img:&Image,id:u64,sub:u32,q:CopyRect)->bool{
        self.region_full(img,id,sub)||self.region_coverage(img,id,sub).is_some_and(|c|c.covers(q))
    }
    fn region_old(&self,img:&Image,id:u64,sub:u32)->bool{
        self.region_full(img,id,sub)||self.region_coverage(img,id,sub).is_some()
    }
    fn region_write(&mut self,img:&Image,id:u64,sub:u32,q:CopyRect,w:u32,h:u32)->Result<()>{
        if self.region_full(img,id,sub){return Ok(());}
        let full=CopyRect::full(w,h);
        let complete=if q==full{true}else{
            let coverage=self.regions.entry((id,sub)).or_insert_with(||img.defined_regions.get(&sub).cloned().unwrap_or_default());
            coverage.insert(q)?;coverage.covers(full)
        };
        if complete{
            self.regions.remove(&(id,sub));
            if img.dimension.is_mip_plane(){self.write(img,id,sub,0,w)?;}else{self.whole.insert(id);}
        }
        Ok(())
    }
    fn commit(self,images:&mut BTreeMap<u64,Image>)->Result<()> {
        for id in self.whole{
            let img=images.get_mut(&id).ok_or(Error::Backend)?;
            img.initialized=true;img.defined_regions.clear();
        }
        for ((id,sub),ranges) in self.lines{
            let img=images.get_mut(&id).ok_or(Error::Backend)?;
            img.defined_lines.insert(sub,ranges);img.defined_regions.remove(&sub);
        }
        for ((id,sub),coverage) in self.regions{
            let img=images.get_mut(&id).ok_or(Error::Backend)?;
            if !img.initialized&&!img.defined_lines.contains_key(&sub){img.defined_regions.insert(sub,coverage);}
        }
        Ok(())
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
struct ImageBatch {
    batch:crate::retail_vk_descriptor::Batch<dyn Send+Sync>,native:vk::Pipeline,pipeline:u64,group_limit:[u32;3],
    logical_addressing:bool,last_use:std::sync::atomic::AtomicU64,
}
// Ordered query records operate on native clock ticks. Query availability
// is published only after the synchronous batch has retired successfully.
struct QueryPool {
    handle:vk::QueryPool,
    count:u32,
    timestamp:bool,
    written:Vec<bool>,
}
#[derive(Clone,Copy)]
enum TimestampCommand {
    Write{pool:vk::QueryPool,index:u32},
    Resolve{pool:vk::QueryPool,first:u32,count:u32,buffer:vk::Buffer,offset:u64},
}
enum OrderedGroup{
    WriteDword(vk::Buffer,u64,u32),
    Timestamp(TimestampCommand),
    Typed(std::sync::Arc<ImageBatch>,[u32;3]),
    GlobalBarrier,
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
const SUBMISSION_SLOTS:u64=4;
#[derive(Debug)]
struct TimelineProgress{completed:Option<u64>,pending:Option<u64>}
impl TimelineProgress{
    fn new()->Self{Self{completed:None,pending:None}}
    fn observe(&mut self,value:u64)->Result<()>{
        if self.pending.is_some()||self.completed.is_some_and(|old|value<old){return Err(Error::Backend);}
        self.completed=Some(value);Ok(())
    }
    fn next(&self)->Result<(u64,u64)>{
        let current=self.pending.or(self.completed).ok_or(Error::Backend)?;
        Ok((current,current.checked_add(1).ok_or(Error::Backend)?))
    }
    fn issued(&mut self,ticket:u64){debug_assert_eq!(self.next().ok().map(|(_,n)|n),Some(ticket));self.pending=Some(ticket);}
    fn retire_through(&mut self,ticket:u64)->Result<()>{
        let current=self.completed.ok_or(Error::Backend)?;
        if ticket<=current{return Ok(());}
        let last=self.pending.ok_or(Error::Backend)?;
        if ticket>last{return Err(Error::Backend);}
        self.completed=Some(ticket);
        if ticket==last{self.pending=None;}
        Ok(())
    }
    fn needs_wait(&self,ticket:u64)->Result<bool>{
        let current=self.completed.ok_or(Error::Backend)?;
        if ticket==0||ticket>self.pending.unwrap_or(current){return Err(Error::Invalid);}
        Ok(ticket>current)
    }
    fn slot_wait(&self,next:u64)->Result<Option<u64>>{
        let completed=self.completed.ok_or(Error::Backend)?;
        Ok(next.checked_sub(SUBMISSION_SLOTS).filter(|old|*old>completed))
    }
}
#[cfg(test)]
mod timeline_progress_tests{
    use super::*;
    #[test]fn issued_tickets_are_not_completed(){
        let mut p=TimelineProgress::new();
        assert!(p.next().is_err());p.observe(1).unwrap();
        for n in 2..=5{
            assert_eq!(p.next().unwrap(),(n-1,n));
            assert_eq!(p.slot_wait(n).unwrap(),None);
            p.issued(n);
        }
        assert_eq!(p.next().unwrap(),(5,6));assert!(p.observe(5).is_err());
        assert_eq!(p.slot_wait(6).unwrap(),Some(2));
        assert!(!p.needs_wait(1).unwrap());assert!(p.needs_wait(2).unwrap());
        assert!(p.needs_wait(0).is_err());assert!(p.needs_wait(6).is_err());
        assert!(p.retire_through(6).is_err());
        p.retire_through(2).unwrap();assert_eq!(p.pending,Some(5));
        assert_eq!(p.slot_wait(6).unwrap(),None);
        p.issued(6);p.retire_through(5).unwrap();
        assert!(!p.needs_wait(5).unwrap());assert!(p.needs_wait(6).unwrap());
        p.retire_through(6).unwrap();assert_eq!(p.pending,None);
        p.retire_through(2).unwrap();assert_eq!(p.completed,Some(6));
        assert!(p.observe(1).is_err());
        p.completed=None;assert!(p.next().is_err());p.observe(7).unwrap();
        assert_eq!(p.next().unwrap(),(7,8));assert!(!p.needs_wait(2).unwrap());
        p.observe(u64::MAX).unwrap();assert!(p.next().is_err());
    }
}
// Physical-device format properties and limits are immutable for this
// device. Query supported color formats once, not for each texture/PSO.
const COLOR_FORMATS:[(u32,vk::Format,u64);8]=[
    (10,vk::Format::R16G16B16A16_SFLOAT,8),
    (24,vk::Format::A2B10G10R10_UNORM_PACK32,4),
    (26,vk::Format::B10G11R11_UFLOAT_PACK32,4),
    (61,vk::Format::R8_UNORM,1),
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
        assert_eq!(calls,8);
        for _ in 0..4096{
            assert_eq!(supported_color_format(mask,28).unwrap(),(vk::Format::R8G8B8A8_UNORM,4));
            assert_eq!(supported_color_format(mask,10).unwrap(),(vk::Format::R16G16B16A16_SFLOAT,8));
            for code in [0,24,26,29,61,87,91,255]{assert!(supported_color_format(mask,code).is_err());}
        }
        assert_eq!(calls,8);
    }
}
struct CopyLane{
    queue:vk::Queue,primary_done:vk::Semaphore,secondary_done:vk::Semaphore,
    cbs:Vec<vk::CommandBuffer>,
}
#[derive(Default)]
struct CoreStats{
    submissions:u64,async_submissions:u64,dependency_edges:u64,opaque_submissions:u64,
    counter_queries:u64,blocking_waits:u64,wait_ns:u64,host_conflicts:u64,host_independent:u64,
    retire_requests:u64,retired_freed:u64,pressure_reclaims:u64,pressure_rejections:u64,
    parallel_batches:u64,
}
pub(crate) struct Store{
    depth_storage_pairs:BTreeMap<u64,DepthStorageRecord>,
    query_pools:BTreeMap<u64,QueryPool>,
    query_count:u32,
    raytrace:Option<crate::raytrace::NativeBuilder>,
    blas:BTreeMap<u64,crate::raytrace::NativeBlas>,
    presenter:Option<crate::presentation::Presenter>,present_loaders:Option<crate::presentation::Loaders>,family:u32,
    device:Device,instance:Instance,physical:vk::PhysicalDevice,cache:Option<vk::PipelineCache>,pipeline_timings:bool,graphics:bool,bda:bool,translated:bool,cube_array:bool,maintenance5:bool,props:vk::PhysicalDeviceMemoryProperties,max_image_dimension:u32,cpu_device:bool,color_mask:u8,
    // Each translated shader pair owns its pipelines and descriptor pool.
    // Index zero is not special; handles identify both the pair and state.
    retail_library:Option<crate::programs::Library>,
    raw_graphics_library:Option<crate::programs::Library>,
    raw_jit_packages:BTreeMap<[u8;32],crate::programs::Package>,
    retail_rasters:BTreeMap<usize,(crate::programs::Package,crate::gpu::RetailRaster)>,
    retail_idle:VecDeque<usize>,retail_next_family:usize,retail_bytes:usize,
    // Bounded per-device cache; pending GPU tickets independently pin
    // evicted variants. Never retain guest resource IDs in this cache.
    prepared_graphics_variants:VecDeque<PreparedRasterVariant>,
    draw_samplers:Vec<crate::retail_compute::NativeSampler>,
    retail_handles:BTreeMap<u64,(usize,crate::gpu::RetailRasterKey)>,
    image_batches:BTreeMap<u64,std::sync::Arc<ImageBatch>>,
    indirect_sanitizer:Option<crate::indirect_compute::Sanitizer>,
    inline_constant_buffers:BTreeMap<u64,Buffer>,
    retail_compute:Option<crate::retail_compute::Library>,retail_compute_handles:BTreeMap<u64,usize>,
    library:Option<crate::programs::Library>,compute_library:Option<crate::programs::ComputeLibrary>,compute:BTreeMap<crate::programs::ComputeIdentity,(crate::gpu::PersistentCompute,usize)>,compute_handles:BTreeMap<u64,crate::programs::ComputeIdentity>,pipelines:BTreeMap<(usize,u32),(crate::gpu::PersistentGraphics,usize)>,graphics_handles:BTreeMap<u64,(usize,u32)>,idle_compute:IdlePipelines<crate::programs::ComputeIdentity,crate::gpu::PersistentCompute>,idle_graphics:IdlePipelines<(usize,u32),crate::gpu::PersistentGraphics>,
    queue:vk::Queue,timeline:vk::Semaphore,pool:vk::CommandPool,cbs:Vec<vk::CommandBuffer>,progress:TimelineProgress,copy_policy:CopyPolicy,
    pending_access:crate::hazards::PendingAccesses,
    retired_buffers:VecDeque<(u64,Buffer)>,
    retired_images:VecDeque<(u64,Image)>,
    core_stats:CoreStats,
    copy_lane:Option<CopyLane>,
    managed:BTreeMap<u64,u64>,managed_clock:u64,
    managed_protected:std::collections::BTreeSet<u64>,
    managed_evictions:u64,managed_restores:u64,
    sparse_staging:Option<u64>,sparse_clock:u64,managed_sparse:BTreeMap<(u64,sparse_images::Tile),u64>,sparse_protected:BTreeSet<(u64,sparse_images::Tile)>,sparse_image_pool_enabled:bool,sparse_image_pools:BTreeMap<u64,sparse_images::SparseImagePool>,explicit_sparse_heaps:BTreeMap<u64,sparse_images::ExplicitSparseHeap>,retired_sparse:VecDeque<(u64,sparse_images::RetiredSparseBacking)>,
    host_reserve:Option<u64>,snapshot_limit:u64,shared_device_memory:bool,deferred_image_heaps:bool,independent_image_heaps:bool,
    live:BTreeMap<u64,Buffer>,heaps:BTreeMap<u64,Heap>,placed:BTreeMap<u64,Placed>,table_snapshots:BTreeMap<u64,(u64,u64,u64,crate::recycle::Allocation)>,graphics_physical_tables:BTreeMap<u64,GraphicsPhysicalTable>,pending_graphics_heap:Option<PendingGraphicsHeapDraw>,images:BTreeMap<u64,Image>,image_heaps:BTreeMap<u64,ImageHeap>,evicted:BTreeMap<u64,Vec<u8>>,evicted_bytes:u64,residency_refs:BTreeMap<u64,u32>,next:u64,logical:u64,allocated:u64,max_count:usize,logical_limit:u64,allocation_limit:u64,resource_limit:u64,heap_usage:[u64;16],heap_limits:[u64;16],sparse_enabled:bool,sparse_images_enabled:bool,sparse_images:BTreeMap<u64,sparse_images::SparseImage>,sparse_limit:u64,sparse:BTreeMap<u64,SparseBuffer>,sparse_pages:usize,tile_pools:BTreeMap<u64,TilePool>,tile_views:BTreeMap<u64,TileView>,live_reserve:Option<u64>,arena_capacity:Option<u64>,arena:Option<DeviceArena>,audit_memory:bool,
}
// Vulkan timestampPeriod is nanoseconds per device timestamp tick.
 // Round to the nearest representable whole tick per second; never saturate.
fn timestamp_frequency_hz(period:f32,bits:u32)->Option<u64>{
    if !(1..=64).contains(&bits)||!period.is_finite()||period<=0.0{return None;}
    let hz=(1_000_000_000.0f64/f64::from(period)).round();
    if !hz.is_finite()||hz<1.0||hz>=18_446_744_073_709_551_616.0{return None;}
    Some(hz as u64)
}

#[cfg(test)]
mod timestamp_frequency_tests{
    use super::*;
    #[test]
    fn timestamp_frequency_conversion(){
        for (period,bits,hz) in [(1.0,64,1_000_000_000),(2.0,36,500_000_000),
            (0.5,64,2_000_000_000),(3.0,48,333_333_333),(6.0,64,166_666_667)]{
            assert_eq!(timestamp_frequency_hz(period,bits),Some(hz));
        }
        for period in [0.0,-1.0,f32::NAN,f32::INFINITY,f32::NEG_INFINITY,f32::MAX,f32::MIN_POSITIVE]{
            assert_eq!(timestamp_frequency_hz(period,64),None);
        }
        assert_eq!(timestamp_frequency_hz(1.0,0),None);
        assert_eq!(timestamp_frequency_hz(1.0,65),None);
    }
}

impl Store{
    pub(crate) fn new(instance:&Instance,device:&Device,physical:vk::PhysicalDevice,family:u32,queue:vk::Queue,timeline:vk::Semaphore,cache:Option<vk::PipelineCache>,graphics:bool,bda:bool,translated:bool,sparse_enabled:bool,sparse_images_enabled:bool,raytrace:bool,cube_array:bool,maintenance5:bool,present_loaders:Option<crate::presentation::Loaders>)->Result<Self>{
        let raytrace=if raytrace{Some(crate::raytrace::NativeBuilder::new(instance,physical,device)?)}else{None};
        let props=unsafe{instance.get_physical_device_memory_properties(physical)};
        let physical_props=unsafe{instance.get_physical_device_properties(physical)};
        let physical_limits=physical_props.limits;
        let max_image_dimension=physical_limits.max_image_dimension2_d;
        let cpu_device=physical_props.device_type==vk::PhysicalDeviceType::CPU;
        let color_mask=color_capabilities(|format|unsafe{instance.get_physical_device_format_properties(physical,format)}.optimal_tiling_features);
        let runtime=runtime_budget()?;
        let copy_policy=CopyPolicy::configured()?;
        println!("V06 COPY_POLICY {}",copy_policy.label());
        let reuse=std::env::var("WORMHOLE_NATIVE_PIPELINE_IDLE_CACHE").as_deref()==Ok("1");
        let arena_capacity=match std::env::var("WORMHOLE_NATIVE_GPU_ARENA_MIB"){
            Ok(s)=>{let n=s.parse::<u64>().ok().filter(|n|(16..=4095).contains(n)).ok_or(Error::Invalid)?*MIB;
                if !bda||runtime.is_none_or(|budget|n>=budget){return Err(Error::Invalid);}Some(n)},
            Err(std::env::VarError::NotPresent)=>None,Err(_)=>return Err(Error::Invalid),
        };
        let sparse_image_pool_enabled=match std::env::var("WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS"){
            Ok(v) if v=="1"&&sparse_images_enabled=>true,
            Err(std::env::VarError::NotPresent)=>false,_=>return Err(Error::Invalid),
        };
        let max_count=if runtime.is_some(){physical_limits.max_memory_allocation_count.saturating_sub(64).min(16384)}else{physical_limits.max_memory_allocation_count.min(64)} as usize;
        let logical_limit=runtime.unwrap_or(MAX_BYTES);
        let physical_default=runtime.unwrap_or(MAX_ALLOCATED);
        let allocation_limit=match std::env::var("WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB"){
            Ok(s)=>s.parse::<u64>().ok().filter(|n|*n>=1&&*n<=physical_default/MIB).ok_or(Error::Invalid)?*MIB,
            Err(std::env::VarError::NotPresent)=>physical_default,Err(_)=>return Err(Error::Invalid),
        };
        if arena_capacity.is_some_and(|n|n>allocation_limit){return Err(Error::Invalid);}
        if allocation_limit!=physical_default{println!("V02K PHYSICAL_CAP bytes={allocation_limit} logical={logical_limit}");}
        // Default only for hardware Linux runtime sessions. Keep synthetic
        // controls and non-Linux hosts unchanged unless explicitly requested.
        let host_reserve=match std::env::var("WORMHOLE_NATIVE_HOST_RESERVE_MIB"){
            Ok(s)=>{let n=s.parse::<u64>().ok().filter(|n|*n<=8192).ok_or(Error::Invalid)?;
                if n==0{None}else{Some(n*MIB)}},
            Err(std::env::VarError::NotPresent)=>if cfg!(target_os="linux")&&runtime.is_some()&&!cpu_device{Some(1536*MIB)}else{None},
            Err(_)=>return Err(Error::Invalid),
        };
        let snapshot_limit=match std::env::var("WORMHOLE_NATIVE_SNAPSHOT_LIMIT_MIB"){
            Ok(s)=>s.parse::<u64>().ok().filter(|n|*n<=512).ok_or(Error::Invalid)?*MIB,
            Err(std::env::VarError::NotPresent)=>16*MIB,Err(_)=>return Err(Error::Invalid),
        };
        let deferred_image_heaps=match std::env::var("WORMHOLE_NATIVE_DEFER_IMAGE_HEAPS"){
            Ok(s) if s=="1"=>true,
            Ok(s) if s=="0"=>false,
            Err(std::env::VarError::NotPresent)=>false,
            _=>return Err(Error::Invalid),
        };
        let independent_image_heaps=match std::env::var("WORMHOLE_NATIVE_SPLIT_IMAGE_HEAPS"){
            Ok(s) if s=="1"=>true,
            Ok(s) if s=="0"=>false,
            Err(std::env::VarError::NotPresent)=>false,
            _=>return Err(Error::Invalid),
        };
        if runtime.is_some(){
            println!("CORE IMAGE_HEAP_PROFILE mode={}",if independent_image_heaps{"split"}
                else if deferred_image_heaps{"deferred"}else{"baseline"});
        }
        let shared_device_memory=matches!(physical_props.device_type,
            vk::PhysicalDeviceType::INTEGRATED_GPU|vk::PhysicalDeviceType::CPU);
        if runtime.is_some(){println!("CORE HOST_PRESSURE reserve={} snapshot_limit={snapshot_limit} shared_device_memory={shared_device_memory}",host_reserve.unwrap_or(0));}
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
        let pool=unsafe{device.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family).flags(vk::CommandPoolCreateFlags::TRANSIENT|vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),None)?};
        let cbs=match unsafe{device.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(SUBMISSION_SLOTS as u32))}{
            Ok(v)=>v,Err(e)=>{unsafe{device.destroy_command_pool(pool,None)};return Err(e.into());}
        };
        Ok(Self{depth_storage_pairs:BTreeMap::new(),query_pools:BTreeMap::new(),query_count:0,raytrace,blas:BTreeMap::new(),presenter:None,present_loaders,family,device:device.clone(),instance:instance.clone(),physical,cache,pipeline_timings:std::env::var("WORMHOLE_NATIVE_PIPELINE_TIMINGS").as_deref()==Ok("1"),graphics,bda,translated,cube_array,maintenance5,retail_library:None,raw_graphics_library:None,raw_jit_packages:BTreeMap::new(),retail_rasters:BTreeMap::new(),prepared_graphics_variants:VecDeque::new(),draw_samplers:Vec::new(),retail_idle:VecDeque::new(),retail_next_family:0,retail_bytes:0,retail_handles:BTreeMap::new(),image_batches:BTreeMap::new(),indirect_sanitizer:None,inline_constant_buffers:BTreeMap::new(),retail_compute:None,retail_compute_handles:BTreeMap::new(),library:None,compute_library:None,compute:BTreeMap::new(),compute_handles:BTreeMap::new(),pipelines:BTreeMap::new(),graphics_handles:BTreeMap::new(),idle_compute:IdlePipelines::new(if reuse{2}else{0}),idle_graphics:IdlePipelines::new(if reuse{4}else{0}),props,max_image_dimension,cpu_device,color_mask,queue,timeline,pool,cbs,progress:TimelineProgress::new(),copy_policy,pending_access:Default::default(),retired_buffers:VecDeque::new(),retired_images:VecDeque::new(),core_stats:CoreStats::default(),copy_lane:None,managed:BTreeMap::new(),managed_clock:0,managed_protected:Default::default(),managed_evictions:0,managed_restores:0,sparse_staging:None,sparse_clock:0,managed_sparse:BTreeMap::new(),sparse_protected:BTreeSet::new(),sparse_image_pool_enabled,sparse_image_pools:BTreeMap::new(),explicit_sparse_heaps:BTreeMap::new(),retired_sparse:VecDeque::new(),host_reserve,snapshot_limit,shared_device_memory,deferred_image_heaps,independent_image_heaps,live:BTreeMap::new(),heaps:BTreeMap::new(),placed:BTreeMap::new(),table_snapshots:BTreeMap::new(),graphics_physical_tables:BTreeMap::new(),pending_graphics_heap:None,images:BTreeMap::new(),image_heaps:BTreeMap::new(),evicted:BTreeMap::new(),evicted_bytes:0,residency_refs:BTreeMap::new(),next:1,logical:0,allocated:0,max_count,logical_limit,allocation_limit,resource_limit,heap_usage:[0;16],heap_limits,sparse_enabled,sparse_images_enabled,sparse_images:BTreeMap::new(),sparse_limit,sparse:BTreeMap::new(),sparse_pages:0,tile_pools:BTreeMap::new(),tile_views:BTreeMap::new(),live_reserve,arena_capacity,arena:None,audit_memory:std::env::var("WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING").as_deref()==Ok("1")})
    }
    pub(crate) fn enable_copy_lane(&mut self,queue:vk::Queue)->Result<()>{
        if self.copy_lane.is_some()||queue==vk::Queue::null(){return Err(Error::Invalid);}
        let d=&self.device;
        let semaphore=||{
            let mut ty=vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE).initial_value(0);
            unsafe{d.create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut ty),None)}
        };
        let primary_done=semaphore()?;
        let secondary_done=match semaphore(){Ok(v)=>v,Err(e)=>{unsafe{d.destroy_semaphore(primary_done,None);}return Err(e.into());}};
        let cbs=match unsafe{d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(self.pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(SUBMISSION_SLOTS as u32))}{
            Ok(v)=>v,Err(e)=>{unsafe{d.destroy_semaphore(primary_done,None);d.destroy_semaphore(secondary_done,None);}return Err(e.into());}
        };
        println!("CORE COPY_LANE enabled=1 physical_queues={}",if queue==self.queue{1}else{2});
        self.copy_lane=Some(CopyLane{queue,primary_done,secondary_done,cbs});
        Ok(())
    }
    fn sparse_dedicated_pages(&self)->usize{
        self.sparse_pages.saturating_sub(self.sparse_image_pools.values().map(|p|p.used.count_ones() as usize).sum::<usize>()).saturating_sub(self.explicit_sparse_heaps.values().map(|p|p.mapped.len()).sum::<usize>())
    }
    fn allocation_slots(&self)->usize{
        self.live.len()+self.inline_constant_buffers.len()+self.retired_buffers.len()+self.images.len()+self.retired_images.len()+self.image_heaps.len()+self.evicted.len()+self.sparse.len() +self.sparse_images.len()+self.sparse_images.values().map(|i|i.snapshots.len()+i.tail_snapshots.len()).sum::<usize>()+self.sparse_dedicated_pages()+self.sparse_image_pools.len()+self.explicit_sparse_heaps.len()+self.tile_pools.len()+self.tile_views.len()+usize::from(self.arena.is_some())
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
        for b in self.live.values().chain(self.inline_constant_buffers.values()).chain(self.retired_buffers.iter().map(|(_,b)|b)){add_logical(b.size)?;charge(b.heap,b.allocated)?;}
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
        for img in self.sparse_images.values(){
            add_logical(img.logical)?;
            for (key,data) in &img.snapshots{
                if data.is_empty()||img.pages.contains_key(key){return Err(Error::Backend);}
                evicted=evicted.checked_add(data.len() as u64).ok_or(Error::Backend)?;
            }
            for (key,saved) in &img.tail_snapshots{
                if saved.is_empty()||img.tails.contains_key(key){return Err(Error::Backend);}
                for data in saved.values(){
                    if data.is_empty(){return Err(Error::Backend);}
                    evicted=evicted.checked_add(data.len() as u64).ok_or(Error::Backend)?;
                }
            }
            for page in img.pages.values(){
                if page.memory==vk::DeviceMemory::null(){return Err(Error::Backend);}
                pages=pages.checked_add(1).ok_or(Error::Backend)?;
                if !page.pooled&&page.explicit.is_none(){charge(img.heap,img.block_bytes)?;}
            }
            for tail in img.tails.values(){
                if tail.memory==vk::DeviceMemory::null(){return Err(Error::Backend);}
                pages=pages.checked_add(1).ok_or(Error::Backend)?;if tail.explicit.is_none(){charge(img.heap,tail.bytes)?;}
            }
        }
        for (_,backing) in &self.retired_sparse{
            pages=pages.checked_add(1).ok_or(Error::Backend)?;
            if let Some((heap,bytes))=backing.dedicated_charge(){charge(heap,bytes)?;}
        }
        self.audit_sparse_image_pools()?;
        for p in self.sparse_image_pools.values(){charge(p.heap,p.bytes())?;}
        for p in self.explicit_sparse_heaps.values(){add_logical(p.bytes)?;charge(p.heap,p.bytes)?;}
        for p in self.tile_pools.values(){add_logical(p.bytes)?;charge(p.heap,p.bytes)?;}
        for p in self.image_heaps.values(){
            add_logical(p.bytes)?;
            if p.memory!=vk::DeviceMemory::null(){
                if p.independent{return Err(Error::Backend);}
                charge(p.heap,p.bytes)?;
            }else if !p.independent&&!p.ranges.is_empty(){return Err(Error::Backend);}
        }
        let mut placement_inventory=BTreeMap::new();
        for img in self.images.values().chain(self.retired_images.iter().map(|(_,i)|i)){
            if let Some((pool,offset,size))=img.placement{
                let p=self.image_heaps.get(&pool).ok_or(Error::Backend)?;
                let end=offset.checked_add(size).ok_or(Error::Backend)?;
                if p.ranges.get(&offset).map(|&(n,_)|n)!=Some(end)||
                    placement_inventory.insert((pool,offset),end).is_some()||
                    img.heap!=p.heap{return Err(Error::Backend);}
                if p.independent{
                    if img.allocated==0||img.allocated>size||img.memory==vk::DeviceMemory::null(){
                        return Err(Error::Backend);
                    }
                }else if img.allocated!=0||img.memory!=p.memory{return Err(Error::Backend);}
            }else{add_logical(img.logical)?;}
            charge(img.heap,img.allocated)?;
        }
        if self.image_heaps.values().map(|p|p.ranges.len()).sum::<usize>()!=placement_inventory.len(){
            return Err(Error::Backend);
        }
        let mut pair_members=std::collections::BTreeSet::new();
        for (&id,r) in &self.depth_storage_pairs{
            if id==r.image||id==r.backing||!pair_members.insert(r.image)||!pair_members.insert(r.backing)||
                !self.images.contains_key(&r.image)||!self.live.get(&r.backing).is_some_and(|b|b.size==r.layout.total){
                return Err(Error::Backend);
            }
        }
        let physical=heaps.iter().try_fold(0u64,|sum,&n|sum.checked_add(n).ok_or(Error::Backend))?;
        if self.managed.keys().any(|id|self.live.contains_key(id)==self.evicted.contains_key(id)||self.residency_refs.contains_key(id)){
            return Err(Error::Backend);
        }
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
    // Only the native non-aliasing image-heap profile is eligible. No
    // image, registered descriptor, GPU operation, or tile pool may retain
    // the backing once its final placed range has been safely destroyed.
    // The logical heap handle and capacity remain reserved.
    fn trim_idle_image_heap(&mut self,preferred:usize,host_only:bool)->Result<bool>{
        if !self.deferred_image_heaps{return Ok(false);}
        let selected=self.image_heaps.iter().filter(|(_,p)|{
            p.open&&p.ranges.is_empty()&&p.memory!=vk::DeviceMemory::null()&&
                (!host_only||self.shared_device_memory||
                 !self.props.memory_heaps[p.heap].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
        }).max_by_key(|(&id,p)|(p.heap==preferred,p.bytes,std::cmp::Reverse(id)))
            .map(|(&id,_)|id);
        let Some(id)=selected else{return Ok(false);};
        let p=self.image_heaps.get_mut(&id).ok_or(Error::Backend)?;
        let access=crate::hazards::Access::new(p.memory.as_raw(),0,p.bytes,true).ok_or(Error::Backend)?;
        // An empty range index should already imply no in-flight access;
        // fail closed if the independent hazard tracker disagrees.
        if self.pending_access.conflict(access).is_some(){return Err(Error::Backend);}
        let allocated=self.allocated.checked_sub(p.bytes).ok_or(Error::Backend)?;
        let usage=self.heap_usage[p.heap].checked_sub(p.bytes).ok_or(Error::Backend)?;
        let memory=std::mem::replace(&mut p.memory,vk::DeviceMemory::null());
        unsafe{self.device.free_memory(memory,None);}
        self.allocated=allocated;self.heap_usage[p.heap]=usage;
        println!("CORE IMAGE_HEAP_TRIM id={id} bytes={} heap={}",p.bytes,p.heap);
        Ok(true)
    }
    fn next_retirement(&self)->Option<u64>{
        self.retired_buffers.front().map(|(n,_)|*n).into_iter()
            .chain(self.retired_images.front().map(|(n,_)|*n))
            .chain(self.retired_sparse.front().map(|(n,_)|*n)).min()
    }
    fn reclaim_one(&mut self)->Result<bool>{
        let Some(ticket)=self.next_retirement()else{return Ok(false);};
        self.core_stats.pressure_reclaims=self.core_stats.pressure_reclaims.saturating_add(1);
        self.wait_through(ticket)?;
        Ok(true)
    }
    fn admit_allocation(&mut self,size:u64,ty:u32)->Result<usize>{
        let heap=heap_for_type(&self.props,ty);
        let host_backed=self.shared_device_memory||
            !self.props.memory_heaps[heap].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL);
        loop{
            // Do not move more data into system RAM to address system RAM
            // pressure. Retired resources may be reclaimed first.
            if host_backed&&!crate::host_pressure::allows(self.host_reserve,size){
                if self.reclaim_one()?{continue;}
                if self.trim_idle_image_heap(heap,true)?{continue;}
                self.core_stats.pressure_rejections=self.core_stats.pressure_rejections.saturating_add(1);
                println!("CORE HOST_PRESSURE_REJECT requested={size} heap={heap}");
                return Err(Error::Limit);
            }
            match self.check_allocation(size,ty){
                Err(Error::Limit)=>{
                    if self.reclaim_one()?{continue;}
                    if self.trim_idle_arena()?{continue;}
                    if self.trim_idle_image_heap(heap,false)?{continue;}
                    if self.evict_managed(heap)?{continue;}
                    if self.evict_sparse_managed(heap)?{continue;}
                    self.core_stats.pressure_rejections=self.core_stats.pressure_rejections.saturating_add(1);
                    return Err(Error::Limit);
                },
                result=>return result,
            }
        }
    }
    // Limited to direct host-coherent transfer buffers with no exposed
    // device address. Keep the logical handle and bytes across eviction.
    fn release_physical_buffer(&mut self,b:Buffer){
        unsafe{b.free_owned(&self.device);}
        self.allocated-=b.allocated;self.heap_usage[b.heap]-=b.allocated;
    }
    fn touch_managed(&mut self,id:u64){
        if let Some(age)=self.managed.get_mut(&id){
            self.managed_clock=self.managed_clock.saturating_add(1);*age=self.managed_clock;
        }
    }
    // Explicit enrollment only: no guest addresses, heaps, ray-tracing
    // storage, aliased resources or manually pinned residency records.
    pub(crate) fn manage_buffer(&mut self,id:u64,enabled:bool)->Result<()>{
        if self.sparse_staging==Some(id){return Err(Error::Invalid);}
        if self.bda||self.raytrace.is_some()||self.residency_refs.contains_key(&id){return Err(Error::Invalid);}
        if enabled{
            if !self.direct_host_buffer(id)||self.evicted.contains_key(&id){return Err(Error::Invalid);}
            if self.managed.len()>=4096&&!self.managed.contains_key(&id){return Err(Error::Limit);}
            self.managed.entry(id).or_insert(0);self.touch_managed(id);
        }else{
            if !self.managed.contains_key(&id){return Err(Error::Invalid);}
            self.prepare_managed([id])?;
            self.managed.remove(&id);
        }
        Ok(())
    }
    fn evict_managed(&mut self,heap:usize)->Result<bool>{
        let candidate=self.managed.iter().filter_map(|(&id,&age)|{
            let b=self.live.get(&id)?;
            if b.heap!=heap||self.managed_protected.contains(&id)||!self.direct_host_buffer(id)||
               self.residency_refs.contains_key(&id)||self.evicted_bytes.checked_add(b.size)?>self.snapshot_limit{return None;}
            let access=crate::hazards::Access::new(b.memory.as_raw(),0,b.size,true)?;
            if self.pending_access.conflict(access).is_some(){return None;}
            Some((age,id))
        }).min().map(|(_,id)|id);
        let Some(id)=candidate else{return Ok(false);};
        let b=self.live.get(&id).ok_or(Error::Backend)?;
        if !crate::host_pressure::allows(self.host_reserve,b.size){return Ok(false);}
        let mut bytes=Vec::new();
        bytes.try_reserve_exact(b.size as usize).map_err(|_|Error::Limit)?;
        bytes.resize(b.size as usize,0u8);
        unsafe{std::ptr::copy_nonoverlapping(b.mapping()?,bytes.as_mut_ptr(),bytes.len());}
        let b=self.live.remove(&id).ok_or(Error::Backend)?;
        self.release_physical_buffer(b);
        self.evicted_bytes+=bytes.len() as u64;
        self.evicted.insert(id,bytes);
        self.managed_evictions=self.managed_evictions.saturating_add(1);
        println!("CORE MANAGED_EVICT id={id} snapshot_bytes={}",self.evicted_bytes);
        Ok(true)
    }
    // Protect every requested buffer during restoration so one operand
    // cannot evict another operand of the same batch. Residency changes
    // may survive a rejected operation, but logical contents do not change.
    fn prepare_managed(&mut self,ids:impl IntoIterator<Item=u64>)->Result<()>{
        if self.managed.is_empty(){return Ok(());}
        debug_assert!(self.managed_protected.is_empty());
        let requested:std::collections::BTreeSet<_>=ids.into_iter().filter(|id|self.managed.contains_key(id)).collect();
        self.managed_protected=requested.clone();
        let result=(||->Result<()>{
            for id in requested{
                if let Some(size)=self.evicted.get(&id).map(|v|v.len() as u64){
                    let b=self.allocate_backing(size,false,false)?;
                    let copied=(||->Result<()>{
                        let bytes=self.evicted.get(&id).ok_or(Error::Backend)?;
                        if bytes.len() as u64!=b.size{return Err(Error::Backend);}
                        unsafe{std::ptr::copy_nonoverlapping(bytes.as_ptr(),b.mapping()?,bytes.len());}
                        Ok(())
                    })();
                    if let Err(e)=copied{unsafe{b.free_owned(&self.device);}return Err(e);}
                    self.allocated+=b.allocated;self.heap_usage[b.heap]+=b.allocated;
                    self.evicted_bytes-=size;self.evicted.remove(&id);
                    self.live.insert(id,b);
                    self.managed_restores=self.managed_restores.saturating_add(1);
                    println!("CORE MANAGED_RESTORE id={id} bytes={size}");
                }
                self.touch_managed(id);
            }
            Ok(())
        })();
        self.managed_protected.clear();
        result
    }
    pub(crate) fn managed_stats(&self)->[u64;6]{
        [1,self.managed.len() as u64,self.managed.keys().filter(|id|self.evicted.contains_key(id)).count() as u64,
         self.evicted_bytes,self.managed_evictions,self.managed_restores]
    }
    pub(crate) fn buffer_residency(&mut self,ids:&[u64],make:bool)->Result<()>{
        if ids.iter().any(|&id|self.sparse_staging==Some(id)){return Err(Error::Invalid);}
        if ids.is_empty(){return Ok(());}
        if self.bda||std::env::var("WORMHOLE_NATIVE_RESIDENCY").as_deref()!=Ok("1")||ids.len()>64{return Err(Error::Invalid);}
        self.drain()?;
        let mut unique=std::collections::BTreeSet::new();
        let mut transitions=Vec::new();
        let mut snapshot_bytes=self.evicted_bytes;
        for &id in ids{
            if !unique.insert(id)||self.heaps.contains_key(&id)||self.managed.contains_key(&id){return Err(Error::Invalid);}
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
                if snapshot_bytes>self.snapshot_limit{return Err(Error::Limit);}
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
            if !crate::host_pressure::allows(self.host_reserve,snapshot_bytes-self.evicted_bytes){
                return Err(Error::Limit);
            }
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
        debug_assert_eq!(self.evicted_bytes,self.evicted.values().map(|b|b.len() as u64).sum::<u64>()+self.sparse_images.values().flat_map(|i|i.snapshots.values().chain(i.tail_snapshots.values().flat_map(|m|m.values()))).map(|b|b.len() as u64).sum::<u64>());
        for (id,_,new,_) in transitions{
            if new==1{self.residency_refs.remove(&id);}else{self.residency_refs.insert(id,new);}
        }
        Ok(())
    }
    pub(crate) fn create(&mut self,size:u64)->Result<u64>{self.allocate(size,false)}
    pub(crate) fn create_coherent(&mut self,size:u64)->Result<u64>{
        // Allocating a new independent backing does not mutate live
        // resources. Keep opaque address sessions on the prior drain path.
        if self.bda{self.drain()?;}
        self.create(size)
    }
    fn allocate_backing(&mut self,size:u64,local:bool,zero:bool)->Result<Buffer>{
        let d=self.device.clone();
        let mut usage=vk::BufferUsageFlags::TRANSFER_SRC|vk::BufferUsageFlags::TRANSFER_DST|vk::BufferUsageFlags::INDIRECT_BUFFER;
        if self.graphics{usage|=vk::BufferUsageFlags::VERTEX_BUFFER|vk::BufferUsageFlags::INDEX_BUFFER;}
        if self.bda{usage|=vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS|vk::BufferUsageFlags::STORAGE_BUFFER|vk::BufferUsageFlags::UNIFORM_BUFFER;}
        if self.raytrace.is_some(){usage|=vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR|vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR;}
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
    fn allocate(&mut self,size:u64,local:bool)->Result<u64>{
        if size==0||size%4!=0{return Err(Error::Invalid);}
        if size>self.resource_limit{return Err(Error::Limit);}
        loop{
            let first_arena=local&&self.arena_capacity.is_some()&&self.arena.is_none();
            let slots=1+usize::from(first_arena);
            if self.logical.checked_add(size).ok_or(Error::Limit)?<=self.logical_limit&&slots_fit(self.allocation_slots(),slots,self.max_count){break;}
            if !self.reclaim_one()?{
                self.core_stats.pressure_rejections=self.core_stats.pressure_rejections.saturating_add(1);
                return Err(Error::Limit);
            }
        }
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let buffer=if local&&self.arena_capacity.is_some(){
            // Reject a request that cannot fit before reserving the arena.
            if size>self.arena_capacity.ok_or(Error::Invalid)?.saturating_sub(PLACEMENT_ALIGN){return Err(Error::Limit);}
            self.ensure_arena()?;
            let a=self.arena.as_mut().ok_or(Error::Backend)?;
            let slot=a.ranges.allocate(size,PLACEMENT_ALIGN).map_err(|_|Error::Limit)?;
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
        let id=self.allocate(size,true)?;
        self.heaps.insert(id,Heap{open:true,views:0,ranges:BTreeMap::new()});
        println!("V06J HEAP_CREATE id={id} bytes={size} allocations=1");
        Ok(id)
    }
    // A committed default buffer owns an implicit heap, inaccessible to the
    // guest. Reuse the same backing, accounting and lifetime contract.
    pub(crate) fn committed_create(&mut self,size:u64)->Result<u64>{
        if size==0||size%4!=0{return Err(Error::Invalid);}
        let reserved=size.checked_add(PLACEMENT_ALIGN-1).ok_or(Error::Invalid)?/PLACEMENT_ALIGN*PLACEMENT_ALIGN;
        let heap=self.heap_create(reserved)?;
        let result=self.placed_create(heap,0,size);
        self.heap_destroy(heap)?;
        result
    }
    pub(crate) fn placed_create(&mut self,heap:u64,offset:u64,size:u64)->Result<u64>{
        if size==0||size%4!=0||offset%PLACEMENT_ALIGN!=0{return Err(Error::Invalid);}
        if self.placed.len()>=4096{return Err(Error::Limit);}
        let h=self.heaps.get(&heap).filter(|h|h.open).ok_or(Error::Invalid)?;
        let reserved=size.checked_add(PLACEMENT_ALIGN-1).ok_or(Error::Invalid)?/PLACEMENT_ALIGN*PLACEMENT_ALIGN;
        let end=offset.checked_add(reserved).ok_or(Error::Invalid)?;
        if end>self.live.get(&heap).ok_or(Error::Backend)?.size{return Err(Error::Invalid);}
        if placement_conflicts(&h.ranges,offset,end){return Err(Error::Invalid);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let count=h.views.checked_add(1).ok_or(Error::Limit)?;
        self.placed.insert(id,Placed{heap,offset,size,reserved,pin:std::sync::Arc::new(())});self.next=next;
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
        if std::sync::Arc::strong_count(&p.pin)>1{return Err(Error::Invalid);}
        let heap=p.heap;let offset=p.offset;
        let h=self.heaps.get_mut(&heap).ok_or(Error::Backend)?;
        if h.ranges.get(&offset).copied()!=Some((offset+p.reserved,id)){return Err(Error::Backend);}
        let count=h.views.checked_sub(1).ok_or(Error::Backend)?;
        h.ranges.remove(&offset);h.views=count;
        self.placed.remove(&id);
        self.release_heap_if_unused(heap)
    }
    fn resolve_arena_pointer(&self,id:u64,offset:u64,size:u64,alignment:u64)->Result<ArenaPointer>{
        if !self.bda{return Err(Error::Invalid);}
        let p=self.placed.get(&id).ok_or(Error::Invalid)?;
        let b=self.live.get(&p.heap).filter(|b|b.arena_slot.is_some()).ok_or(Error::Invalid)?;
        let arena=self.arena.as_ref().ok_or(Error::Invalid)?;
        if b.handle!=arena.backing.handle||arena.backing.address==0||
            p.offset.checked_add(p.size).is_none_or(|end|end>b.size){return Err(Error::Invalid);}
        let relocated=checked_aperture_offset(b.offset,p.offset,p.size,offset,size,arena.backing.size,alignment)?;
        if arena.backing.address.checked_add(u64::from(relocated)).and_then(|v|v.checked_add(size-1)).is_none(){
            return Err(Error::Invalid);
        }
        Ok(ArenaPointer{base:arena.backing.address,offset:relocated,bytes:size,_pin:std::sync::Arc::clone(&p.pin)})
    }
    /// Convert a snapshot of exact descriptor records and live guest VA
    /// registrations into typed native sources. Validate the entire input
    /// before allocating or uploading a physical table. The caller still
    /// supplies independently corroborated logical slots and owns the
    /// provider-side synchronization/provenance of the VA registrations.
    fn graphics_record_sources(&self,plan:&crate::containers::GraphicsPhysicalBindings,
        locations:&[crate::containers::GraphicsLogicalSlot],
        records:&BTreeMap<(usize,u32),crate::descriptor::Key>,
        buffers:&[GraphicsGuestBuffer])->Result<BTreeMap<(usize,u32),GraphicsPhysicalSource>>{
        if locations.len()!=records.len()||locations.len()!=plan.resources.len()||
            locations.is_empty()||locations.len()>32||buffers.len()>4096{return Err(Error::Invalid);}
        let mut ranges=BTreeMap::new();
        for b in buffers{
            let end=b.guest_base.checked_add(b.bytes).ok_or(Error::Invalid)?;
            if b.guest_base==0||b.guest_base%4!=0||end>1u64<<48||
                b.bytes==0||ranges.insert(b.guest_base,(end,*b)).is_some(){return Err(Error::Invalid);}
            // Verify live placement and the registered extent, including
            // any offset of a guest range into a native resource.
            self.resolve_arena_pointer(b.resource,b.resource_offset,b.bytes,4)?;
        }
        let mut last_end=0;
        for (&start,&(end,_)) in &ranges{
            if start<last_end{return Err(Error::Invalid);}
            last_end=end;
        }
        let mut sources=BTreeMap::new();
        for slot in locations{
            let coordinate=(slot.parameter,slot.descriptor);
            let record=*records.get(&coordinate).ok_or(Error::Invalid)?;
            let r=plan.resources.iter().find(|r|r.byte_offset==slot.byte_offset).ok_or(Error::Invalid)?;
            let source=match r.class{
                0=>{
                    self.resolve_graphics_sampled_view(&record).ok_or(Error::Invalid)?;
                    GraphicsPhysicalSource::Sampled(record)
                },
                2=>{
                    let cbv=crate::descriptor::PhysicalCbv::decode(record).map_err(|_|Error::Invalid)?;
                    let (&start,&(end,b))=ranges.range(..=cbv.guest_address).next_back().ok_or(Error::Invalid)?;
                    if cbv.guest_address.checked_add(cbv.bytes).is_none_or(|n|n>end){return Err(Error::Invalid);}
                    let offset=b.resource_offset.checked_add(cbv.guest_address-start).ok_or(Error::Invalid)?;
                    self.resolve_arena_pointer(b.resource,offset,cbv.bytes,4)?;
                    GraphicsPhysicalSource::ConstantBuffer{resource:b.resource,offset,record}
                },
                _=>return Err(Error::Invalid),
            };
            if sources.insert(coordinate,source).is_some(){return Err(Error::Invalid);}
        }
        Ok(sources)
    }
    /// Root table capture from raw heap records, rather than a caller's
    /// predecoded per-slot CBV offset. No guessed addresses are admitted.
    pub(crate) fn capture_graphics_root_records(&mut self,sig:&crate::rootsig::Signature,
        stage:u32,parameter:usize,plan:&crate::containers::GraphicsPhysicalBindings,
        records:&BTreeMap<(usize,u32),crate::descriptor::Key>,buffers:&[GraphicsGuestBuffer],
        execution_snapshot:bool)->Result<(u64,u32)>{
        let locations=plan.logical_slots(sig,stage).map_err(|_|Error::Invalid)?;
        let sources=self.graphics_record_sources(plan,&locations,records,buffers)?;
        self.capture_graphics_root_table(sig,stage,parameter,plan,&sources,execution_snapshot)
    }
    /// Shared pair version checks both stage declarations and uses the
    /// same typed resolver. No guest pointers enter the native table.
    pub(crate) fn capture_graphics_pair_records(&mut self,sig:&crate::rootsig::Signature,
        parameter:usize,pair:&crate::containers::GraphicsPairBindings,
        records:&BTreeMap<(usize,u32),crate::descriptor::Key>,buffers:&[GraphicsGuestBuffer],
        execution_snapshot:bool)->Result<(u64,u32)>{
        let plan=pair.shared_resources().map_err(|_|Error::Invalid)?;
        let locations=pair.logical_slots(sig).map_err(|_|Error::Invalid)?;
        let sources=self.graphics_record_sources(&plan,&locations,records,buffers)?;
        self.capture_graphics_pair_table(sig,parameter,pair,&sources,execution_snapshot)
    }
    /// Observe typed raw slots at their FSSM offsets, with independent
    /// live resource resolution. The result deliberately has NO logical
    /// root origin, so snapshot_graphics_arguments cannot bind it.
    /// It is releasable by the normal retirement RPC.
    pub(crate) fn capture_graphics_raw_pair_records(&mut self,original:[&[u8];3],
        parameter:usize,records:&BTreeMap<(usize,u32),crate::descriptor::Key>,buffers:&[GraphicsGuestBuffer])
        ->Result<(u64,u32)>{
        if parameter!=0{return Err(Error::Invalid);}
        let sig=crate::containers::root_signature(original[0]).map_err(|_|Error::Invalid)?;
        let pair=crate::containers::GraphicsPairBindings::parse(original[1],original[2],&sig).map_err(|_|Error::Invalid)?;
        let plan=pair.shared_resources().map_err(|_|Error::Invalid)?;
        let locations=pair.raw_capture_slots(&sig).map_err(|_|Error::Invalid)?;
        let sources=self.graphics_record_sources(&plan,&locations,records,buffers)?;
        let rows=locations.iter().map(|slot|sources.get(&(slot.parameter,slot.descriptor))
            .copied().map(|source|GraphicsPhysicalRow{byte_offset:slot.byte_offset,source})
            .ok_or(Error::Invalid)).collect::<Result<Vec<_>>>()?;
        let (id,offset)=self.capture_graphics_physical_table(&plan,&rows)?;
        let table=self.graphics_physical_tables.get_mut(&id).ok_or(Error::Backend)?;
        table.raw_origin=Some(RawGraphicsTableOrigin{identity:crate::programs::graphics_pair_identity(original),
            signature:sig,stages:pair.raw_table_stages()});
        Ok((id,offset))
    }
    /// Materialize a root-backed physical table from resolved logical
    /// descriptor coordinates. Sources must be captured under the caller's
    /// execution-time descriptor synchronization contract. Multiple logical
    /// tables cannot be silently merged into a single root parameter.
    pub(crate) fn capture_graphics_root_table(&mut self,sig:&crate::rootsig::Signature,stage:u32,parameter:usize,
        plan:&crate::containers::GraphicsPhysicalBindings,slots:&BTreeMap<(usize,u32),GraphicsPhysicalSource>,
        execution_snapshot:bool)->Result<(u64,u32)>{
        let locations=plan.logical_slots(sig,stage).map_err(|why|{
            eprintln!("V07 GRAPHICS_ROOT_TABLE_REJECT {why}");Error::Invalid
        })?;
        let stages=locations.iter().map(|s|(s.byte_offset,1u32<<stage)).collect();
        self.capture_graphics_resolved_table(sig,1<<stage,parameter,plan,&locations,&stages,slots,execution_snapshot)
    }
    /// Materialize one shared resource table only after both shader stages
    /// independently resolve the logical slots. The original pair parser
    /// checks full physical user-data layout equality before this path.
    pub(crate) fn capture_graphics_pair_table(&mut self,sig:&crate::rootsig::Signature,parameter:usize,
        pair:&crate::containers::GraphicsPairBindings,slots:&BTreeMap<(usize,u32),GraphicsPhysicalSource>,
        execution_snapshot:bool)->Result<(u64,u32)>{
        let plan=pair.shared_resources().map_err(|_|Error::Invalid)?;
        let locations=pair.logical_slots(sig).map_err(|why|{
            eprintln!("V07 GRAPHICS_PAIR_TABLE_REJECT {why}");Error::Invalid
        })?;
        let mut stages=BTreeMap::<u32,u32>::new();
        for r in pair.source_requirements(sig).map_err(|_|Error::Invalid)?{
            *stages.entry(r.resource.byte_offset).or_default()|=1u32<<r.stage;
        }
        self.capture_graphics_resolved_table(sig,34,parameter,&plan,&locations,&stages,slots,execution_snapshot)
    }
    fn capture_graphics_resolved_table(&mut self,sig:&crate::rootsig::Signature,stages:u32,parameter:usize,plan:&crate::containers::GraphicsPhysicalBindings,
        locations:&[crate::containers::GraphicsLogicalSlot],slot_stages:&BTreeMap<u32,u32>,
        slots:&BTreeMap<(usize,u32),GraphicsPhysicalSource>,execution_snapshot:bool)->Result<(u64,u32)>{
        if locations.len()!=slots.len()||locations.len()!=slot_stages.len(){return Err(Error::Invalid);}
        let mut rows=Vec::with_capacity(locations.len());
        let mut origin_slots=BTreeMap::new();
        for slot in locations{
            if slot.parameter!=parameter||(!execution_snapshot&&slot.flags&1!=0){
                return Err(Error::Invalid);
            }
            let source=*slots.get(&(slot.parameter,slot.descriptor)).ok_or(Error::Invalid)?;
            let consumed=*slot_stages.get(&slot.byte_offset).ok_or(Error::Invalid)?;
            if consumed==0||consumed&!stages!=0{return Err(Error::Invalid);}
            let resource=plan.resources.iter().find(|r|r.byte_offset==slot.byte_offset).ok_or(Error::Invalid)?;
            let words=match resource.class{0=>8,2=>4,_=>return Err(Error::Invalid)};
            if origin_slots.insert(slot.descriptor,(slot.byte_offset,consumed,words)).is_some(){return Err(Error::Invalid);}
            rows.push(GraphicsPhysicalRow{byte_offset:slot.byte_offset,source});
        }
        let (id,offset)=self.capture_graphics_physical_table(plan,&rows)?;
        let table=self.graphics_physical_tables.get_mut(&id).ok_or(Error::Backend)?;
        table.origin=Some(GraphicsTableOrigin{signature:sig.clone(),parameter,stages,slots:origin_slots});
        Ok((id,offset))
    }
    /// Internal materializer for a stage-specific physical descriptor table.
    /// The caller must establish source identity, synchronization and that
    /// the compiler uses the reviewed raw-buffer encoding. Sparse holes are
    /// zero bytes, never permission to access an undeclared slot. No RPC
    /// exposes this private table or admits a retail shader automatically.
    pub(crate) fn capture_graphics_physical_table(&mut self,plan:&crate::containers::GraphicsPhysicalBindings,
        rows:&[GraphicsPhysicalRow])->Result<(u64,u32)>{
        if !self.graphics||!self.bda||self.arena_capacity.is_none(){return Err(Error::Invalid);}
        if self.graphics_physical_tables.len()>=128{return Err(Error::Limit);}
        let extent=graphics_table_extent(plan,rows)?;
        let mut data=vec![0u8;extent];let mut buffers=Vec::new();let mut images=Vec::new();
        for row in rows{
            let record=match row.source{
                GraphicsPhysicalSource::Sampled(key)=>{
                    let view=self.resolve_graphics_sampled_view(&key).ok_or(Error::Invalid)?;
                    images.push(view.pin);
                    let mut record=[0;32];
                    for (i,w) in key.iter().enumerate(){record[i*4..i*4+4].copy_from_slice(&w.to_le_bytes());}
                    record
                },
                GraphicsPhysicalSource::RawBuffer{resource,offset,bytes}=>{
                    let pointer=self.resolve_arena_pointer(resource,offset,bytes,4)?;
                    let record=crate::descriptor::raw_buffer_vsharp(u64::from(pointer.offset),bytes).map_err(|_|Error::Invalid)?;
                    buffers.push(pointer);record
                },
                GraphicsPhysicalSource::ConstantBuffer{resource,offset,record}=>{
                    let cbv=crate::descriptor::PhysicalCbv::decode(record).map_err(|_|Error::Invalid)?;
                    let pointer=self.resolve_arena_pointer(resource,offset,cbv.bytes,4)?;
                    let record=cbv.relocate(u64::from(pointer.offset)).map_err(|_|Error::Invalid)?;
                    buffers.push(pointer);record
                },
            };
            let at=row.byte_offset as usize;
            data[at..at+32].copy_from_slice(&record);
        }
        let keys=rows.iter().filter_map(|row|match row.source{
            GraphicsPhysicalSource::Sampled(key)=>Some(key),_=>None,
        }).collect();
        self.upload_graphics_table(data,buffers,images,Vec::new(),keys,BTreeSet::new(),false)
    }
    /// The compiler's direct sampler loads use 16-byte S# records; do not
    /// copy the guest provider's padded descriptor slots as an opaque heap.
    /// The caller must corroborate ordinary sampling and the full index range.
    pub(crate) fn capture_graphics_sampler_table(&mut self,rows:&[([u32;4],bool)])->Result<(u64,u32)>{
        if !self.graphics||!self.bda||self.arena_capacity.is_none()||rows.is_empty()||rows.len()>4096{return Err(Error::Invalid);}
        if self.graphics_physical_tables.len()>=128{return Err(Error::Limit);}
        let limits=unsafe{self.instance.get_physical_device_properties(self.physical)}.limits;
        let mut data=Vec::with_capacity(rows.len()*16);let mut samplers=Vec::new();
        for &(key,integer) in rows{
            samplers.push(crate::retail_compute::NativeSampler::from_physical_graphics(&self.device,key,integer,&limits)
                .map_err(|_|Error::Invalid)?);
            for w in key{data.extend(w.to_le_bytes());}
        }
        let keys=rows.iter().map(|(key,_)|*key).collect();
        self.upload_graphics_table(data,Vec::new(),Vec::new(),samplers,BTreeSet::new(),keys,true)
    }
    fn upload_graphics_table(&mut self,data:Vec<u8>,buffers:Vec<ArenaPointer>,
        images:Vec<std::sync::Arc<RegisteredView>>,samplers:Vec<crate::retail_compute::NativeSampler>,
        image_keys:BTreeSet<crate::descriptor::Key>,sampler_keys:BTreeSet<[u32;4]>,
        sampler_table:bool)->Result<(u64,u32)>{
        // Reuse committed placement and transfer accounting.
        let extent=data.len();
        let staging=self.create(extent as u64)?;
        let result=(||->Result<(u64,GraphicsPhysicalTable)>{
            self.write(staging,0,&data)?;
            let id=self.committed_create(extent as u64)?;
            let pointer=match self.resolve_arena_pointer(id,0,extent as u64,32){
                Ok(p)=>p,Err(e)=>{self.placed_destroy(id)?;return Err(e);}
            };
            if let Err(e)=self.copy(staging,0,id,0,extent as u64){
                drop(pointer);self.placed_destroy(id)?;return Err(e);
            }
            Ok((id,GraphicsPhysicalTable{origin:None,raw_origin:None,data,pointer,_buffers:buffers,_images:images,_samplers:samplers,image_keys,sampler_keys,sampler_table}))
        })();
        let cleanup=self.destroy(staging);
        match (result,cleanup){
            (Ok((id,table)),Ok(()))=>{
                let offset=table.pointer.offset;
                self.graphics_physical_tables.insert(id,table);
                Ok((id,offset))
            },
            (Ok((id,table)),Err(e))=>{drop(table);self.placed_destroy(id)?;Err(e)},
            (Err(e),_)=>Err(e),
        }
    }
    /// Retire after all recorded uses. Drain is conservative until the
    /// persistent retail graphics ticket path owns these snapshots.
    pub(crate) fn release_graphics_physical_table(&mut self,id:u64)->Result<()>{
        if !self.graphics_physical_tables.contains_key(&id){return Err(Error::Invalid);}
        self.drain()?;
        let table=self.graphics_physical_tables.get(&id).ok_or(Error::Backend)?;
        if std::sync::Arc::strong_count(&table.pointer._pin)!=2{return Err(Error::Invalid);}
        let table=self.graphics_physical_tables.remove(&id).ok_or(Error::Backend)?;
        drop(table);self.placed_destroy(id)
    }
    /// Assemble only explicitly mapped stage arguments, from actual retained
    /// table placements, exact relocated descriptor words and native arena
    /// address. Unknown runtime scalars and unproved address sources cannot
    /// enter this path. This is not a retail admission gate or a guessed SGPR layout.
    pub(crate) fn snapshot_graphics_arguments(&self,signature:&crate::rootsig::Signature,
        plan:&crate::rootsig::GraphicsArgumentPlan,resources:&BTreeMap<(u32,usize),u64>,
        samplers:&BTreeMap<u32,u64>,constants:&BTreeMap<(usize,u32),u32>)->Result<GraphicsArgumentSnapshot>{
        self.snapshot_graphics_arguments_impl(signature,plan,resources,samplers,constants,None)
    }
    fn snapshot_graphics_arguments_impl(&self,signature:&crate::rootsig::Signature,
        plan:&crate::rootsig::GraphicsArgumentPlan,resources:&BTreeMap<(u32,usize),u64>,
        samplers:&BTreeMap<u32,u64>,constants:&BTreeMap<(usize,u32),u32>,raw_identity:Option<[u8;32]>)->Result<GraphicsArgumentSnapshot>{
        use crate::rootsig::GraphicsWordSource::*;
        if plan.raw_physical()!=raw_identity.is_some(){return Err(Error::Invalid);}
        let base=self.arena.as_ref().map(|a|a.backing.address).filter(|v|*v!=0).ok_or(Error::Invalid)?;
        let mut pins=BTreeMap::new();
        let mut lookup=|id:u64,root:Option<(usize,u32)>,word:Option<(u32,u32)>|{
            let table=self.graphics_physical_tables.get(&id)?;
            if table.pointer.base!=base{return None;}
            let value=match root{
                Some((parameter,stage))=>{
                    if table.sampler_table{return None;}
                    if let Some(identity)=raw_identity{
                        let origin=table.raw_origin.as_ref()?;
                        if table.origin.is_some()||word.is_some()||!origin.matches(identity,signature,parameter,stage){return None;}
                        table.pointer.offset
                    }else{
                        let origin=table.origin.as_ref()?;
                        if table.raw_origin.is_some()||!origin.matches(signature,parameter,stage){return None;}
                        if let Some((descriptor,word))=word{
                            origin.word(signature,parameter,stage,descriptor,word,&table.data)?
                        }else{table.pointer.offset}
                    }
                },
                None=>{
                    if !table.sampler_table||table.origin.is_some()||table.raw_origin.is_some()||word.is_some(){return None;}
                    table.pointer.offset
                },
            };
            pins.entry(id).or_insert_with(||std::sync::Arc::clone(&table.pointer._pin));
            Some(value)
        };
        let payloads=plan.snapshot_stages(signature,|stage,source|match source{
            PhysicalTablePointer{parameter}=>lookup(*resources.get(&(stage,parameter))?,Some((parameter,stage)),None),
            TableWord{parameter,descriptor,word}=>lookup(*resources.get(&(stage,parameter))?,Some((parameter,stage)),Some((descriptor,word))),
            DirectSamplerPointer=>lookup(*samplers.get(&stage)?,None,None),
            ArenaBaseWord{word}=>Some((base>>(word*32)) as u32),
            Constant{parameter,word}=>constants.get(&(parameter,word)).copied(),
            _=>None,
        }).map_err(|_|Error::Invalid)?;
        let mut image_keys=BTreeSet::new();let mut sampler_keys=BTreeSet::new();
        for id in pins.keys(){
            let table=self.graphics_physical_tables.get(id).ok_or(Error::Invalid)?;
            image_keys.extend(table.image_keys.iter().copied());
            sampler_keys.extend(table.sampler_keys.iter().copied());
        }
        Ok(GraphicsArgumentSnapshot{payloads,arena_base:base,image_keys,sampler_keys,_tables:pins.into_values().collect()})
    }
    /// Consume the exact-pair preparation result, rather than a plan whose
    /// coverage was supplied by a caller. The private preparation path
    /// still does not grant retail draw admission.
    pub(crate) fn snapshot_prepared_graphics_arguments(&self,prepared:&crate::programs::PreparedGraphicsArguments<'_>,
        resources:&BTreeMap<(u32,usize),u64>,samplers:&BTreeMap<u32,u64>,
        constants:&BTreeMap<(usize,u32),u32>)->Result<GraphicsArgumentSnapshot>{
        self.snapshot_graphics_arguments_impl(prepared.signature(),prepared.plan(),resources,samplers,constants,prepared.raw_identity())
    }
    /// Collect only the ranges actually pinned by this draw. The same
    /// proof is used by live admission and the executable Vulkan control.
    fn prove_graphics_physical_reads(&self,vs:&[u32],ps:&[u32],args:&GraphicsArgumentSnapshot)->Result<usize>{
        let (reads,_)=self.prove_graphics_reads(vs,ps,args,None)?;
        if reads==0{return Err(Error::Invalid);}
        Ok(reads)
    }
    fn prove_graphics_reads(&self,vs:&[u32],ps:&[u32],args:&GraphicsArgumentSnapshot,
        heap:Option<&crate::descriptor::GraphicsHeapPlan>)->Result<(usize,usize)>{
        let mut regions=Vec::new();
        for table in self.graphics_physical_tables.values(){
            if !args._tables.iter().any(|pin|std::sync::Arc::ptr_eq(pin,&table.pointer._pin)){continue;}
            let address=table.pointer.base.checked_add(u64::from(table.pointer.offset)).ok_or(Error::Invalid)?;
            regions.push(crate::physical_read_proof::ReadRegion{address,bytes:table.pointer.bytes,
                known:(table.data.len() as u64==table.pointer.bytes).then_some(table.data.as_slice())});
            for p in &table._buffers{
                let address=p.base.checked_add(u64::from(p.offset)).ok_or(Error::Invalid)?;
                regions.push(crate::physical_read_proof::ReadRegion{address,bytes:p.bytes,known:None});
            }
        }
        match (crate::physical_read_proof::verify(vs,0,&args.payloads.vertex,&regions),
               crate::physical_read_proof::verify_with_heap(ps,4,&args.payloads.fragment,&regions,heap)){
            (Ok(v),Ok((p,d)))=>Ok((v+p,d)),
            (v,p)=>{eprintln!("V07 LIVE_RAW_PHYSICAL_READ_REJECT vertex={v:?} fragment={p:?}");Err(Error::Invalid)}
        }
    }
    /// Ordered live split transport. The host resolves its own exact
    /// private package; guest supplies only original PSO bytes and live
    /// state. Raw capture IDs cannot be substituted by a logical table.
    // An ordinary pipeline rejection does not authorize an arbitrary
    // recording object. Prove the exact split package and argument ABI
    // before allowing the guest to retain it for the existing draw path.
    pub(crate) fn prove_split_graphics_route(&mut self,data:&[u8])->Result<()>{
        if !self.graphics||!self.bda{eprintln!("V07 SPLIT_ROUTE_FEATURE_REJECT graphics={} bda={}",self.graphics,self.bda);return Err(Error::Invalid);}
        let original=crate::programs::request(data).map_err(|_|Error::Invalid)?;
        if self.raw_graphics_library.is_none(){
            if let Some(dir)=std::env::var_os("WORMHOLE_NATIVE_RAW_GRAPHICS_LIBRARY"){
                let dir=std::path::Path::new(&dir);
                if !dir.is_absolute()||!dir.is_dir(){eprintln!("V07 SPLIT_ROUTE_LIBRARY_REJECT reason=path");return Err(Error::Invalid);}
                self.raw_graphics_library=Some(crate::programs::Library::load(dir).map_err(|why|{eprintln!("V07 SPLIT_ROUTE_LIBRARY_REJECT {why}");Error::Invalid})?);
            }
        }
        let identity=crate::programs::graphics_pair_identity(original);
        let cached=self.raw_graphics_library.as_ref().and_then(|lib|lib.resolve_parts(original[0],original[1],original[2]))
            .map(|(_,p)|p.clone()).or_else(||self.raw_jit_packages.get(&identity).cloned());
        let package=match cached{
            Some(p)=>p,
            None=>crate::programs::compile_runtime_split_graphics(original)
                .map_err(|why|{eprintln!("V07 SPLIT_ROUTE_COMPILER_REJECT {why}");Error::Invalid})?.ok_or_else(||{eprintln!("V07 SPLIT_ROUTE_COMPILER_REJECT reason=not_configured");Error::Invalid})?,
        };
        let mut split=false;
        for (words,model) in [(&package.vs,0),(&package.ps,4)]{
            split|=crate::shader_reflection::reflect_graphics(words,model).map_err(|_|Error::Invalid)?.push_constants;
        }
        if !split{eprintln!("V07 SPLIT_ROUTE_MODULE_REJECT reason=ordinary_abi");return Err(Error::Invalid);}
        let prepared=package.prepare_graphics_arguments_from_raw_metadata(original).map_err(|why|{
            eprintln!("V07 SPLIT_ROUTE_ARGUMENT_REJECT {why}");Error::Invalid
        })?;
        prepared.bindless_modules().map_err(|why|{
            eprintln!("V07 SPLIT_ROUTE_MODULE_REJECT {why}");Error::Invalid
        })?;
        drop(prepared);
        const LIMIT:usize=64*1024*1024;
        let used:usize=self.raw_jit_packages.values().map(|p|p.retained_bytes()).sum();
        if !self.raw_jit_packages.contains_key(&identity)&&self.raw_jit_packages.len()<64&&
            package.retained_bytes()<=LIMIT.saturating_sub(used){
            self.raw_jit_packages.insert(identity,package);
        }
        println!("V07 SPLIT_ROUTE_PROVEN executable=0");
        Ok(())
    }
    pub(crate) fn live_raw_graphics(&mut self,profile:&[u8],specialization:&[u8],
        resource:u64,sampler:u64,initialized:u64,words:[u32;64],
        draw:&crate::vertex_input::DrawRequest,extra:&[u64],depth:Option<(u64,u32)>,
        dynamic:crate::graphics_state::DrawState,execute:bool)->Result<bool>{
        let request=crate::host::decode_graphics_profile(profile).map_err(|why|{
            eprintln!("V07 LIVE_RAW_PROFILE_REJECT {why}");Error::Invalid
        })?;
        let original=request.original;
        if draw.pipeline!=0||draw.image==0||!draw.roots.is_empty()||extra.len()!=request.state.extra.len()||
            depth.is_some()!=request.state.depth.is_some(){return Err(Error::Invalid);}
        if self.raw_graphics_library.is_none(){
            if let Some(dir)=std::env::var_os("WORMHOLE_NATIVE_RAW_GRAPHICS_LIBRARY"){
                let dir=std::path::Path::new(&dir);
                if !dir.is_absolute()||!dir.is_dir(){return Err(Error::Invalid);}
                self.raw_graphics_library=Some(crate::programs::Library::load(dir).map_err(|why|{
                    eprintln!("V07 LIVE_RAW_LIBRARY_REJECT {why}");Error::Invalid
                })?);
            }
        }
        let identity=crate::programs::graphics_pair_identity(original);
        let cached=self.raw_graphics_library.as_ref().and_then(|lib|lib.resolve_parts(original[0],original[1],original[2]))
            .map(|(_,p)|p.clone()).or_else(||self.raw_jit_packages.get(&identity).cloned());
        let (package,jit)=match cached{
            Some(p)=>(p,false),
            None=>{
                let p=crate::programs::compile_runtime_split_graphics(original).map_err(|why|{
                    eprintln!("V07 LIVE_RAW_JIT_REJECT {why}");Error::Invalid
                })?.ok_or(Error::Invalid)?;
                (p,true)
            }
        };
        let prepared=package.prepare_graphics_arguments_from_raw_metadata(original).map_err(|why|{
            eprintln!("V07 LIVE_RAW_ARGUMENT_PLAN_REJECT {why}");Error::Invalid
        })?;
        let modules=prepared.bindless_modules().map_err(|why|{
            eprintln!("V07 LIVE_RAW_MODULE_REJECT {why}");Error::Invalid
        })?;
        let map=if request.named.is_some(){
            let map=crate::stage_interface::normalized_semantic_map(&package.vs,&modules.vs,&package.semantics)
                .map_err(|why|{eprintln!("V07 LIVE_RAW_NORMALIZED_SEMANTIC_REJECT {why}");Error::Invalid})?;
            if map.0.len()<package.semantics.0.len(){
                println!("V07 LIVE_RAW_NORMALIZED_INPUT_RECOVERY original={} remaining={}",package.semantics.0.len(),map.0.len());
            }
            Some(map)
        }else{None};
        let mut state=request.resolve(map.as_ref(),Some(specialization)).map_err(|why|{
            eprintln!("V07 LIVE_RAW_INPUT_REJECT {why}");Error::Invalid
        })?;
        if state.input.as_ref().map(|s|s.bindings.len()).unwrap_or(0)!=draw.vertices.len(){return Err(Error::Invalid);}
        let mut slots=BTreeSet::new();
        for v in &draw.vertices{
            if !slots.insert(v.slot)||!state.input.as_ref().is_some_and(|s|s.bindings.iter().any(|b|b.slot==v.slot)){
                return Err(Error::Invalid);
            }
        }
        // Guest packs constants in root-parameter order. Decode from the
        // independently parsed original signature, never an assumed ordinal.
        let mut constants=BTreeMap::new();let mut offset=0usize;
        for (parameter,p) in prepared.signature().parameters.iter().enumerate(){
            if let crate::rootsig::Binding::Constants{words:count,..}=&p.binding{
                for word in 0..*count{
                    if offset>=64{return Err(Error::Invalid);}
                    if initialized&(1u64<<offset)!=0{constants.insert((parameter,word),words[offset]);}
                    offset+=1;
                }
            }
        }
        if offset<64&&initialized>>offset!=0{return Err(Error::Invalid);}
        let resources=if resource==0{BTreeMap::new()}else{BTreeMap::from([((1,0),resource),((5,0),resource)])};
        let samplers=if sampler==0{BTreeMap::new()}else{BTreeMap::from([(1,sampler),(5,sampler)])};
        let args=self.snapshot_prepared_graphics_arguments(&prepared,&resources,&samplers,&constants).map_err(|e|{
            eprintln!("V07 LIVE_RAW_ARGUMENT_SNAPSHOT_REJECT {e:?}");e
        })?;
        if let Some(spec)=state.input.as_mut(){
            crate::stage_interface::restrict_vertex_spec(&package.vs,&modules.vs,spec).map_err(|why|{
                eprintln!("V07 LIVE_RAW_NORMALIZED_INPUT_REJECT {why}");Error::Invalid
            })?;
        }
        let plan=self.graphics_heap_plan(&args,&modules.banks)?;
        // Native driver construction uses actual heap capacity and strides,
        // not an empty preflight layout. It remains separate from execution.
        let _raster=self.prepared_graphics_variant(&modules.vs,&modules.ps,&state,&plan)?;
        if jit{
            // The cache records exact prepared packages, not draw admission.
            // Keep its memory independent from the persistent raster cache.
            const MAX_RAW_JIT_BYTES:usize=64*1024*1024;
            let used:usize=self.raw_jit_packages.values().map(|p|p.retained_bytes()).sum();
            if self.raw_jit_packages.len()<64&&package.retained_bytes()<=MAX_RAW_JIT_BYTES.saturating_sub(used){
                self.raw_jit_packages.insert(identity,package.clone());
            }
            println!("V07 LIVE_RAW_JIT_PREPARED executable=0");
        }
        println!("V07 LIVE_RAW_PIPELINE PASS images={} samplers={} inputs={} constants={} draw_admitted=0",
            plan.images.len(),plan.samplers.len(),draw.vertices.len(),constants.len());
        if !execute{return Ok(false);}
        // A genuine executable subset with no arbitrary physical address
        // operations or image/sampler lookups. Until the complete BDA and
        // index provenance verifier exists, do not silently admit those.
        fn logical(words:&[u32])->bool{
            let mut at=5;let mut found=false;
            while at<words.len(){
                let n=(words[at]>>16) as usize;
                if n==0||n>words.len()-at{return false;}
                match words[at]&65535{
                    14 if n==3=>{if found||words[at+1]!=0{return false;}found=true;},
                    17 if n==2&&words[at+1]==5347=>return false,
                    _=>{},
                }
                at+=n;
            }
            found
        }
        let fi=crate::shader_reflection::reflect_graphics(&modules.ps,4).map_err(|_|Error::Invalid)?;
        let sampled=fi.bindings.iter().any(|b|b.set==0);
        let logical_only=!sampled&&prepared.plan().logical_constant_only()&&logical(&modules.vs)&&logical(&modules.ps);
        let (physical_reads,descriptor_reads)=if logical_only{(0,0)}else{
            let (vs,_)=prepared.argument_modules();
            match self.prove_graphics_reads(vs,&modules.ps,&args,sampled.then_some(&plan)){
                Ok((p,d)) if p+d>0=>(p,d),
                _=>return Ok(false),
            }
        };
        // Choose real retained views for layout-only holes. The proof
        // rejects any shader access to those holes or to index zero.
        let mut fallbacks=BTreeMap::new();
        for bank in &plan.banks{
            let Some((_,_,key))=plan.images.iter().find(|(b,_,_)|b==bank)else{return Ok(false);};
            fallbacks.insert(*bank,*key);
        }
        let sampler_fallback=plan.samplers.first().map(|(_,key)|*key).unwrap_or([0,0,(1<<26)|(1<<29),0]);
        let mut targets=vec![draw.image];targets.extend_from_slice(extra);
        self.draw_prepared_graphics_modules(&modules.vs,&modules.ps,&state,args,&modules.banks,
            &fallbacks,sampler_fallback,&targets,depth,
            &draw.vertices,draw.index,draw.base_vertex,draw.count,draw.instances,draw.first,draw.first_instance,Some(dynamic))?;
        println!("V07 LIVE_RAW_DRAW_COMPLETED logical_constant_only={} proven_physical_reads={} proven_descriptor_reads={}",u32::from(logical_only),physical_reads,descriptor_reads);
        Ok(true)
    }
    fn sparse_graphics_sampled_class(format:vk::Format)->Option<u32>{
        match format{vk::Format::BC1_RGBA_UNORM_BLOCK|vk::Format::BC3_UNORM_BLOCK|vk::Format::BC7_UNORM_BLOCK=>Some(1),
            _=>crate::retail_format::graphics_sampled_class(format)}
    }
    /// Resolve registered native views to the exact sampled bank used by
    /// the compiler. This subset deliberately excludes incoherent addressed
    /// images, depth views and unknown typed formats.
    fn graphics_heap_image(&self,key:&crate::descriptor::Key)->Result<(crate::shader_reflection::SampledBank,
        crate::retail_vk_descriptor::GraphicsView,std::sync::Arc<RegisteredView>)>{
        use crate::retail_descriptor::{View,Dimension};
        use crate::retail_vk_descriptor::{GraphicsView,NativeView};
        if let Some(resolved)=self.resolve_sparse_sampled_view(key){
            let View::Image{dimension:Dimension::D2,arrayed,format,writable:false,..}=resolved.view else{return Err(Error::Invalid);};
            // Layout-only planning may occur before restoration; execution
            // independently checks every tile is protected.
            self.sparse_descriptor_range(resolved.view)?.ok_or(Error::Invalid)?;
            let scalar=Self::sparse_graphics_sampled_class(vk::Format::from_raw(format as i32)).ok_or(Error::Invalid)?;
            let NativeView::Image(view)=resolved.native else{return Err(Error::Invalid);};
            let bank=crate::shader_reflection::SampledBank{binding:16+3*u32::from(arrayed)+scalar-1,arrayed,scalar};
            return Ok((bank,GraphicsView::Image{view,layout:vk::ImageLayout::GENERAL,usage:vk::ImageUsageFlags::SAMPLED},resolved.pin));
        }
        let image=self.images.get(&u64::from(key[0])).ok_or(Error::Invalid)?;
        if image.samples!=1||image.microtile||
            image.typed_backing.is_some()||image.linear_backing.is_some()||
            !image.usage.contains(vk::ImageUsageFlags::SAMPLED){return Err(Error::Invalid);}
        let resolved=self.resolve_graphics_sampled_view(key).ok_or(Error::Invalid)?;
        let View::Image{dimension:Dimension::D2,arrayed,format,writable:false,first_mip,mips,first_layer,layers,..}=resolved.view else{return Err(Error::Invalid);};
        // Every subresource accessible through the exact native view must
        // have defined contents in GENERAL layout. A narrow view may be
        // sampled while unrelated mips/layers remain uninitialized.
        match image.dimension{
            Plane if image.initialized=>{},
            MipPlane{mips:total}=>{
                let end_mip=first_mip.checked_add(mips).filter(|n|*n<=total).ok_or(Error::Invalid)?;
                let end_layer=first_layer.checked_add(layers).filter(|n|*n<=image.depth).ok_or(Error::Invalid)?;
                if mips==0||layers==0{return Err(Error::Invalid);}
                for layer in first_layer..end_layer{
                    for mip in first_mip..end_mip{
                        let sub=layer*total+mip;
                        let width=(image.width>>mip).max(1);
                        if !image.defined_lines.get(&sub).is_some_and(|r|r.covers(0,u64::from(width))){
                            return Err(Error::Invalid);
                        }
                    }
                }
            },
            _=>return Err(Error::Invalid),
        }
        let scalar=crate::retail_format::graphics_sampled_class(vk::Format::from_raw(format as i32)).ok_or(Error::Invalid)?;
        let NativeView::Image(view)=resolved.native else{return Err(Error::Invalid);};
        let bank=crate::shader_reflection::SampledBank{binding:16+3*u32::from(arrayed)+scalar-1,arrayed,scalar};
        Ok((bank,GraphicsView::Image{view,layout:vk::ImageLayout::GENERAL,usage:image.usage},resolved.pin))
    }
    /// Build the lookup exclusively from the resources retained by the
    /// immutable argument snapshot, not an independently supplied list.
    pub(crate) fn graphics_heap_plan(&self,args:&GraphicsArgumentSnapshot,banks:&[crate::shader_reflection::SampledBank])
        ->Result<crate::descriptor::GraphicsHeapPlan>{
        if self.arena.as_ref().map(|a|a.backing.address)!=Some(args.arena_base){return Err(Error::Invalid);}
        let mut images=Vec::with_capacity(args.image_keys.len());
        for key in &args.image_keys{
            let (bank,_,_)=self.graphics_heap_image(key)?;
            images.push((*key,bank));
        }
        let samplers:Vec<_>=args.sampler_keys.iter().copied().collect();
        let l=unsafe{self.instance.get_physical_device_properties(self.physical)}.limits;
        let sampled=l.max_descriptor_set_sampled_images.min(l.max_per_stage_descriptor_sampled_images);
        let sampler_count=l.max_descriptor_set_samplers.min(l.max_per_stage_descriptor_samplers);
        crate::descriptor::GraphicsHeapPlan::new(banks,&images,&samplers,crate::descriptor::GraphicsHeapLimits{
            per_bank:sampled,total_sampled:sampled,samplers:sampler_count,
        }).map_err(|_|Error::Invalid)
    }
    /// Cache exact translated modules plus immutable state and descriptor
    /// capacities, never a shader hash alone or a particular resource ID.
    /// Only publish a successfully created native pipeline. A failed
    /// variant creation cannot evict a valid entry.
    fn prepared_graphics_variant(&mut self,vs:&[u32],ps:&[u32],
        state:&BindlessPipelineState,plan:&crate::descriptor::GraphicsHeapPlan)
        ->Result<std::sync::Arc<crate::gpu::BindlessRetailRaster>>{
        if !self.graphics||!self.bda||vs.is_empty()||ps.is_empty()||
            vs.len()>262144||ps.len()>262144||state.extra.len()>7{return Err(Error::Invalid);}
        if let Some(at)=self.prepared_graphics_variants.iter().position(|v|
            v.vs==vs&&v.ps==ps&&v.state==*state&&v.raster.layout.split_compatible(plan)){
            let v=self.prepared_graphics_variants.remove(at).ok_or(Error::Backend)?;
            let raster=v.raster.clone();self.prepared_graphics_variants.push_back(v);
            return Ok(raster);
        }
        let raster=std::sync::Arc::new(crate::gpu::BindlessRetailRaster::new(
            &self.instance,self.physical,&self.device,self.cache,vs,ps,plan,state.key,
            state.input.as_ref(),state.depth,&state.extra,state.profile)
            .map_err(|why|{eprintln!("V07 PREPARED_GRAPHICS_VARIANT_REJECT {why}");Error::Invalid})?);
        if self.prepared_graphics_variants.len()>=PREPARED_GRAPHICS_VARIANTS{
            self.prepared_graphics_variants.pop_front();
        }
        self.prepared_graphics_variants.push_back(PreparedRasterVariant{
            vs:vs.to_vec(),ps:ps.to_vec(),state:state.clone(),raster:raster.clone()});
        Ok(raster)
    }
    /// Real native draw from a lowered exact pair and immutable resources.
    /// Build the descriptor layout from this draw's live retained snapshot,
    /// not the empty heap used during pipeline-only preflight.
    fn draw_prepared_graphics_modules(&mut self,vs:&[u32],ps:&[u32],
        state:&BindlessPipelineState,args:GraphicsArgumentSnapshot,
        banks:&[crate::shader_reflection::SampledBank],
        fallbacks:&BTreeMap<crate::shader_reflection::SampledBank,crate::descriptor::Key>,
        sampler_fallback:[u32;4],targets:&[u64],depth:Option<(u64,u32)>,
        vertices:&[crate::vertex_input::ResourceView],index:Option<crate::vertex_input::IndexView>,
        base_vertex:i32,count:u32,instances:u32,first:u32,first_instance:u32,
        dynamic:Option<crate::graphics_state::DrawState>)->Result<()>{
        // Fail before driver pipeline creation for absent fallback sources.
        // The existing draw engine still checks types, feedback, attachment
        // geometry, real input extents and synchronization.
        let plan=self.graphics_heap_plan(&args,banks)?;
        if fallbacks.len()!=plan.banks.len()||plan.banks.iter().any(|b|!fallbacks.contains_key(b)){
            return Err(Error::Invalid);
        }
        let raster=self.prepared_graphics_variant(vs,ps,state,&plan)?;
        self.bindless_graphics_draw_attachments(&raster,targets,depth,args,banks,
            fallbacks,sampler_fallback,vertices,index,base_vertex,count,instances,first,first_instance,dynamic)
    }
    /// Connect exact-pair argument preparation to the native draw path.
    /// This is host-internal; the caller must independently qualify original
    /// SGPR semantics and pointer/index provenance before invoking it.
    /// Structural preparation by itself is not a retail admission token.
    pub(crate) fn execute_prepared_graphics(&mut self,
        prepared:&crate::programs::PreparedGraphicsArguments<'_>,
        state:&BindlessPipelineState,
        resources:&BTreeMap<(u32,usize),u64>,samplers:&BTreeMap<u32,u64>,
        constants:&BTreeMap<(usize,u32),u32>,
        fallbacks:&BTreeMap<crate::shader_reflection::SampledBank,crate::descriptor::Key>,
        sampler_fallback:[u32;4],targets:&[u64],depth:Option<(u64,u32)>,
        vertices:&[crate::vertex_input::ResourceView],index:Option<crate::vertex_input::IndexView>,
        base_vertex:i32,count:u32,instances:u32,first:u32,first_instance:u32,
        dynamic:Option<crate::graphics_state::DrawState>)->Result<()>{
        let args=self.snapshot_prepared_graphics_arguments(prepared,resources,samplers,constants)?;
        let modules=prepared.bindless_modules().map_err(|why|{
            eprintln!("V07 PREPARED_GRAPHICS_MODULE_REJECT {why}");Error::Invalid
        })?;
        self.draw_prepared_graphics_modules(&modules.vs,&modules.ps,state,args,&modules.banks,
            fallbacks,sampler_fallback,targets,depth,vertices,index,base_vertex,count,instances,first,first_instance,dynamic)
    }
    /// Integrated native bindless draw. The caller must independently prove
    /// original shader/SGPR semantics, all table sources, and the fallback
    /// policy for unused typed slots. This is intentionally not an RPC or
    /// automatic retail admission. No implicit dummy resource is created.
    pub(crate) fn bindless_graphics_draw_simple(&mut self,raster:&std::sync::Arc<crate::gpu::BindlessRetailRaster>,
        target:u64,args:GraphicsArgumentSnapshot,banks:&[crate::shader_reflection::SampledBank],
        fallbacks:&BTreeMap<crate::shader_reflection::SampledBank,crate::descriptor::Key>,
        sampler_fallback:[u32;4],count:u32,instances:u32,first:u32,first_instance:u32)->Result<()>{
        self.bindless_graphics_draw_input(raster,target,args,banks,fallbacks,sampler_fallback,
            &[],None,0,count,instances,first,first_instance,None)
    }
    /// Input assembly uses the same range oracle as ordinary native raster
    /// execution. Only arena-backed inputs are admitted here: their pins
    /// prohibit destruction or placement reuse until the ticket retires.
    pub(crate) fn bindless_graphics_draw_input(&mut self,raster:&std::sync::Arc<crate::gpu::BindlessRetailRaster>,
        target:u64,args:GraphicsArgumentSnapshot,banks:&[crate::shader_reflection::SampledBank],
        fallbacks:&BTreeMap<crate::shader_reflection::SampledBank,crate::descriptor::Key>,
        sampler_fallback:[u32;4],vertices:&[crate::vertex_input::ResourceView],index_view:Option<crate::vertex_input::IndexView>,
        base_vertex:i32,count:u32,instances:u32,first:u32,first_instance:u32,dynamic:Option<crate::graphics_state::DrawState>)->Result<()>{
        self.bindless_graphics_draw_attachments(raster,&[target],None,args,banks,fallbacks,sampler_fallback,
            vertices,index_view,base_vertex,count,instances,first,first_instance,dynamic)
    }
    /// General attachment execution for the split native graphics ABI.
    /// The immutable PSO defines formats, sample count and active depth state;
    /// the draw defines ordered attachment IDs, not inferred guest addresses.
    pub(crate) fn bindless_graphics_draw_attachments(&mut self,raster:&std::sync::Arc<crate::gpu::BindlessRetailRaster>,
        targets:&[u64],depth:Option<(u64,u32)>,args:GraphicsArgumentSnapshot,banks:&[crate::shader_reflection::SampledBank],
        fallbacks:&BTreeMap<crate::shader_reflection::SampledBank,crate::descriptor::Key>,
        sampler_fallback:[u32;4],vertices:&[crate::vertex_input::ResourceView],index_view:Option<crate::vertex_input::IndexView>,
        base_vertex:i32,count:u32,instances:u32,first:u32,first_instance:u32,dynamic:Option<crate::graphics_state::DrawState>)->Result<()>{
        let mut keys=args.image_keys.clone();keys.extend(fallbacks.values().copied());
        let mut views=BTreeSet::new();
        for key in keys{
            if self.sparse_images.contains_key(&u64::from(key[0])){
                let resolved=self.resolve_sparse_sampled_view(&key).ok_or(Error::Invalid)?;
                let (id,range)=self.sparse_descriptor_range(resolved.view)?.ok_or(Error::Invalid)?;
                views.insert((id,range,false));if views.len()>64{return Err(Error::Limit);}
            }
        }
        if views.is_empty(){
            return self.bindless_graphics_draw_resident(raster,targets,depth,args,banks,fallbacks,sampler_fallback,
                vertices,index_view,base_vertex,count,instances,first,first_instance,dynamic);
        }
        let views=views.into_iter().collect::<Vec<_>>();
        self.with_sparse_sampled_views(&views,|s,_|{
            s.bindless_graphics_draw_resident(raster,targets,depth,args,banks,fallbacks,sampler_fallback,
                vertices,index_view,base_vertex,count,instances,first,first_instance,dynamic)
        })?;
        println!("CORE SPARSE_GRAPHICS_DRAW_COMPLETED views={}",views.len());
        Ok(())
    }
    fn bindless_graphics_draw_resident(&mut self,raster:&std::sync::Arc<crate::gpu::BindlessRetailRaster>,
        targets:&[u64],depth:Option<(u64,u32)>,args:GraphicsArgumentSnapshot,banks:&[crate::shader_reflection::SampledBank],
        fallbacks:&BTreeMap<crate::shader_reflection::SampledBank,crate::descriptor::Key>,
        sampler_fallback:[u32;4],vertices:&[crate::vertex_input::ResourceView],index_view:Option<crate::vertex_input::IndexView>,
        base_vertex:i32,count:u32,instances:u32,first:u32,first_instance:u32,dynamic:Option<crate::graphics_state::DrawState>)->Result<()>{
        use crate::retail_vk_descriptor::{GraphicsView,HeapResolved,HeapSource};
        use crate::vertex_input::{View,Draw,index_bounds};
        use std::sync::Arc;
        if !self.graphics||!self.bda||count==0||instances==0||
            u64::from(count)*u64::from(instances)>1048576||first.checked_add(count-1).is_none()||
            first_instance.checked_add(instances-1).is_none(){return Err(Error::Invalid);}
        self.drain()?;
        // Reserve before allocating transient GPU backing. Physical BDA
        // access cannot be reduced to the known vertex ranges, so track
        // an opaque dependency until timeline completion.
        self.pending_access.reserve().map_err(|_|Error::Limit)?;
        let mut input_pins=Vec::new();
        let mut draw=Draw{first_vertex:first,vertices:count,first_instance,instances};
        let index=if let Some(v)=index_view{
            let (width,ty)=match v.dxgi{42=>(4u64,vk::IndexType::UINT32),57=>(2u64,vk::IndexType::UINT16),_=>return Err(Error::Invalid)};
            let (size,_)=self.input_extent(v.resource)?;
            let start=u64::from(first)*width;let bytes=u64::from(count)*width;
            if v.offset%width!=0||v.bytes%width!=0||v.offset.checked_add(v.bytes).is_none_or(|end|end>size)||
                start.checked_add(bytes).is_none_or(|end|end>v.bytes){return Err(Error::Invalid);}
            let selected=v.offset.checked_add(start).ok_or(Error::Invalid)?;
            let pointer=self.resolve_arena_pointer(v.resource,selected,bytes,width)?;
            let data=self.input_indices(v.resource,selected,bytes)?;
            let (min,max)=index_bounds(&data,v.dxgi,base_vertex).map_err(|_|Error::Invalid)?;
            draw.first_vertex=min;draw.vertices=max.checked_sub(min).and_then(|n|n.checked_add(1)).ok_or(Error::Invalid)?;
            let (buffer,offset)=self.transfer_range(v.resource,selected,bytes)?;
            if offset!=u64::from(pointer.offset){return Err(Error::Invalid);}
            let bound=offset.checked_sub(start).ok_or(Error::Invalid)?;
            input_pins.push(pointer);
            Some((buffer,bound,ty,base_vertex))
        }else{if base_vertex!=0{return Err(Error::Invalid);}None};
        let mut views=Vec::with_capacity(vertices.len());
        for v in vertices{
            let (size,_)=self.input_extent(v.resource)?;
            views.push(View{slot:v.slot,offset:v.offset,bytes:v.bytes,buffer_bytes:size});
        }
        let ranges=if let Some(layout)=&raster.input_layout{
            layout.ranges(&views,draw).map_err(|_|Error::Invalid)?
        }else if views.is_empty(){BTreeMap::new()}else{return Err(Error::Invalid);};
        let mut buffers=Vec::with_capacity(vertices.len());
        for v in vertices{
            let Some(&(begin,end))=ranges.get(&v.slot) else{continue;};
            let pointer=self.resolve_arena_pointer(v.resource,begin,end-begin,1)?;
            let (buffer,offset)=self.transfer_range(v.resource,begin,end-begin)?;
            if offset!=u64::from(pointer.offset){return Err(Error::Invalid);}
            buffers.push((v.slot,buffer,offset.checked_sub(begin-v.offset).ok_or(Error::Invalid)?));
            input_pins.push(pointer);
        }
        let plan=self.graphics_heap_plan(&args,banks)?;
        if !raster.layout.split_compatible(&plan)||fallbacks.len()!=plan.banks.len(){return Err(Error::Invalid);}
        if !raster.belongs_to_device(&self.device)||targets.is_empty()||targets.len()!=raster.color_formats.len()||
            (raster.depth_format!=vk::Format::UNDEFINED)!=depth.is_some(){return Err(Error::Invalid);}
        let first_target=self.images.get(&targets[0]).ok_or(Error::Invalid)?;
        let (width,height)=(first_target.width,first_target.height);
        let mut attachment_ids=BTreeSet::new();
        let mut attachment_handles=BTreeSet::new();
        let mut colors=Vec::with_capacity(targets.len());
        for (&id,&format) in targets.iter().zip(&raster.color_formats){
            let t=self.images.get(&id).ok_or(Error::Invalid)?;
            if !attachment_ids.insert(id)||!attachment_handles.insert(t.handle.as_raw())||
                t.format!=format||t.width!=width||t.height!=height||t.dimension!=Plane||t.depth!=1||
                t.samples!=raster.samples||!t.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT)||
                t.microtile||t.typed_backing.is_some()||t.linear_backing.is_some(){return Err(Error::Invalid);}
            colors.push((t.handle,t.view,t.initialized));
        }
        let depth_attachment=if let Some((id,reference))=depth{
            let z=self.images.get(&id).ok_or(Error::Invalid)?;
            if !attachment_ids.insert(id)||!attachment_handles.insert(z.handle.as_raw())||
                z.format!=raster.depth_format||z.width!=width||z.height!=height||z.dimension!=Plane||z.depth!=1||
                z.samples!=raster.samples||!z.initialized||reference>255||
                !z.usage.contains(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT)||
                z.microtile||z.typed_backing.is_some()||z.linear_backing.is_some(){return Err(Error::Invalid);}
            let aspects=Self::depth_aspects(z.format);
            let stencil=raster.depth_state.is_some_and(|s|s.stencil_test);
            Some((z.handle,z.view,aspects,stencil.then_some(reference)))
        }else{None};
        let color_views:Vec<_>=colors.iter().map(|&(_,view,old)|(view,old)).collect();
        let l=unsafe{self.instance.get_physical_device_properties(self.physical)}.limits;
        let dynamic=dynamic.map(|s|s.lower(width,height,&l)).transpose().map_err(|_|Error::Invalid)?;
        let mut image_views=BTreeMap::new();
        let mut keys=args.image_keys.clone();
        keys.extend(fallbacks.values().copied());
        let integer=plan.banks.iter().any(|b|b.scalar!=1);
        let mut sampler_keys=args.sampler_keys.clone();sampler_keys.insert(sampler_fallback);
        let mut sampler_views=BTreeMap::new();let mut linear=false;
        for key in sampler_keys{
            let sampler=Arc::new(crate::retail_compute::NativeSampler::from_physical_graphics(&self.device,key,integer,&l).map_err(|_|Error::Invalid)?);
            linear|=sampler.linear;
            sampler_views.insert(key,(GraphicsView::Sampler(sampler.handle),Arc::new(GraphicsHeapPin::Sampler{_sampler:sampler})));
        }
        for key in keys{
            let id=u64::from(key[0]);
            let (handle,format)=if let Some(source)=self.images.get(&id){(source.handle,source.format)}else{
                let resolved=self.resolve_sparse_sampled_view(&key).ok_or(Error::Invalid)?;
                let (id,range)=self.sparse_descriptor_range(resolved.view)?.ok_or(Error::Invalid)?;
                if !self.sparse_descriptor_protected(id,range)?{return Err(Error::Invalid);}
                self.sparse_sample_source(id).ok_or(Error::Invalid)?
            };
            if attachment_handles.contains(&handle.as_raw()){return Err(Error::Invalid);}
            let features=unsafe{self.instance.get_physical_device_format_properties(self.physical,format)}.optimal_tiling_features;
            if !features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE)||
                (linear&&!features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)){return Err(Error::Invalid);}
            let (bank,native,pin)=self.graphics_heap_image(&key)?;
            image_views.insert((bank,key),(native,Arc::new(GraphicsHeapPin::Image{_view:pin})));
        }
        for bank in &plan.banks{
            let key=fallbacks.get(bank).ok_or(Error::Invalid)?;
            if !image_views.contains_key(&(*bank,*key)){return Err(Error::Invalid);}
        }
        // Pack the lookup and all three argument buffers into one coherent
        // backing. Physical table pointers remain pinned by args.
        let align=l.min_storage_buffer_offset_alignment.max(l.min_uniform_buffer_offset_alignment).max(4);
        if !align.is_power_of_two(){return Err(Error::Backend);}
        let lookup=plan.lookup.bytes();
        let vertex=args.payloads.vertex.push_bytes();
        let vtail=args.payloads.vertex.tail_bytes();
        let ftail=args.payloads.fragment.tail_bytes();
        let mut data=Vec::new();let mut offsets=Vec::new();
        for bytes in [lookup.as_slice(),vertex.as_slice(),vtail.as_slice(),ftail.as_slice()]{
            let offset=(data.len() as u64).checked_add(align-1).ok_or(Error::Limit)?&!(align-1);
            let end=offset.checked_add(bytes.len() as u64).filter(|&v|v<=self.resource_limit).ok_or(Error::Limit)?;
            data.resize(usize::try_from(end).map_err(|_|Error::Limit)?,0);
            data[offset as usize..end as usize].copy_from_slice(bytes);
            offsets.push((offset,bytes.len() as u64));
        }
        let backing=self.create(data.len() as u64)?;
        let batch=(||->Result<_>{
            self.write(backing,0,&data)?;
            let buffer=self.live.get(&backing).ok_or(Error::Backend)?.handle;
            let pin=Arc::new(GraphicsHeapPin::Backing);
            let view_buffer=|i:usize,usage|Some(HeapResolved{
                view:GraphicsView::Buffer{buffer,offset:offsets[i].0,bytes:offsets[i].1,buffer_bytes:data.len() as u64,usage},
                pin:pin.clone(),
            });
            unsafe{raster.layout.allocate(&plan,args.payloads.fragment.push,|source|match source{
                HeapSource::Image{bank,key}=>{
                    let key=key.or_else(||fallbacks.get(&bank).copied())?;
                    let (view,pin)=image_views.get(&(bank,key))?;
                    Some(HeapResolved{view:*view,pin:pin.clone()})
                },
                HeapSource::Sampler{key}=>{
                    let (view,pin)=sampler_views.get(&key.unwrap_or(sampler_fallback))?;
                    Some(HeapResolved{view:*view,pin:pin.clone()})
                },
                HeapSource::Lookup=>view_buffer(0,vk::BufferUsageFlags::STORAGE_BUFFER),
                HeapSource::VertexWords=>view_buffer(1,vk::BufferUsageFlags::STORAGE_BUFFER),
                HeapSource::VertexTail=>view_buffer(2,vk::BufferUsageFlags::UNIFORM_BUFFER),
                HeapSource::UniformTail=>view_buffer(3,vk::BufferUsageFlags::UNIFORM_BUFFER),
            })}.map_err(|_|Error::Invalid)
        })();
        let batch=match batch{Ok(b)=>b,Err(e)=>{self.destroy(backing)?;return Err(e);}};
        let mut recorded=false;
        let queued=self.enqueue(|d,cb|{
            let transition=|image,aspects,from,to|{
                let barriers=[vk::ImageMemoryBarrier2::default().image(image).subresource_range(Self::image_range().aspect_mask(aspects))
                    .old_layout(from).new_layout(to).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .src_stage_mask(if from==vk::ImageLayout::UNDEFINED{vk::PipelineStageFlags2::NONE}else{vk::PipelineStageFlags2::ALL_COMMANDS})
                    .src_access_mask(if from==vk::ImageLayout::UNDEFINED{vk::AccessFlags2::NONE}else{vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE})
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
                unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barriers));}
            };
            for &(image,_,old) in &colors{
                transition(image,vk::ImageAspectFlags::COLOR,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            }
            if let Some((z,_,aspects,_))=depth_attachment{
                transition(z,aspects,vk::ImageLayout::GENERAL,vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
            }
            recorded=unsafe{raster.record(cb,&batch,&color_views,width,height,&buffers,index,count,instances,first,first_instance,
                depth_attachment.map(|(_,v,aspects,reference)|(v,aspects.contains(vk::ImageAspectFlags::STENCIL),reference)),dynamic)}.is_ok();
            if let Some((z,_,aspects,_))=depth_attachment{
                transition(z,aspects,vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,vk::ImageLayout::GENERAL);
            }
            for &(image,_,_) in &colors{transition(image,vk::ImageAspectFlags::COLOR,vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,vk::ImageLayout::GENERAL);}
        });
        let ticket=match queued{Ok(t)=>t,Err(e)=>{drop(batch);self.destroy(backing)?;return Err(e);}};
        self.record_async_access(ticket,None);
        // Publish the ownership bundle before waiting. A failed wait cannot
        // drop descriptors, physical table pins or shader argument backing.
        self.pending_graphics_heap=Some(PendingGraphicsHeapDraw{_batch:batch,_raster:raster.clone(),_arguments:args,_inputs:input_pins,backing,colors:targets.to_vec(),depth:depth.map(|(id,_)|id),recorded});
        self.drain()?;
        if !recorded{return Err(Error::Backend);}
        println!("V07 NATIVE_BINDLESS_DRAW_COMPLETED images={} samplers={}",plan.images.len(),plan.samplers.len());
        Ok(())
    }
    fn arena_offset(&self,id:u64,offset:u64,size:u64)->Result<u64>{
        Ok(u64::from(self.resolve_arena_pointer(id,offset,size,1)?.offset))
    }
    /// Immutable snapshot of one raw UAV. Allocate only the descriptor bytes;
    /// materialize them after whole-batch preflight, in the consuming command
    /// buffer. This is a trusted-input profile, not a sandbox.
    pub(crate) fn table_snapshot(&mut self,backing:u64,offset:u64,size:u64)->Result<u64>{
        if self.arena_capacity.is_none()||std::env::var("WORMHOLE_NATIVE_BUFFER_TABLES").as_deref()!=Ok("1")||
            std::env::var("WORMHOLE_NATIVE_INLINE_ROOTS").as_deref()!=Ok("1")||
            self.table_snapshots.contains_key(&backing){return Err(Error::Invalid);}
        if self.table_snapshots.len()>=256{return Err(Error::Limit);}
        let va=self.arena_offset(backing,offset,size)?;
        crate::descriptor::raw_buffer_vsharp(va,size).map_err(|_|Error::Invalid)?;
        let logical=self.logical.checked_add(32).filter(|&n|n<=self.logical_limit).ok_or(Error::Limit)?;
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let arena=self.arena.as_mut().ok_or(Error::Backend)?;
        let slot=arena.ranges.allocate(32,32).map_err(|_|Error::Limit)?;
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
        let mut usage=vk::BufferUsageFlags::TRANSFER_SRC|vk::BufferUsageFlags::TRANSFER_DST;
        if self.graphics{usage|=vk::BufferUsageFlags::VERTEX_BUFFER|vk::BufferUsageFlags::INDEX_BUFFER;}
        let handle=unsafe{d.create_buffer(&vk::BufferCreateInfo::default().size(size)
            .flags(vk::BufferCreateFlags::SPARSE_BINDING|vk::BufferCreateFlags::SPARSE_RESIDENCY)
            .usage(usage)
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
            if self.sparse_dedicated_pages()>=64||self.allocation_slots()>=self.max_count{return Err(Error::Limit);}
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
    fn direct_host_buffer(&self,id:u64)->bool{
        !self.heaps.contains_key(&id)&&self.live.get(&id).is_some_and(|b|
            b.arena_slot.is_none()&&b.offset==0&&b.mapped.is_some())
    }
    // Use VkDeviceMemory identity, not a guest handle or VkBuffer identity.
    // Backings cannot be recycled while referenced by an outstanding
    // submission. All sparse/placed mapping mutations retain their drain.
    fn physical_accesses(&self,id:u64,offset:u64,bytes:u64,write:bool,out:&mut Vec<crate::hazards::Access>)->Result<bool>{
        use crate::hazards::Access;
        const MAX_SPANS:usize=8192;
        self.transfer_range(id,offset,bytes)?;
        let mut push=|memory:vk::DeviceMemory,start:u64,bytes:u64|->Result<bool>{
            if out.len()>=MAX_SPANS{return Ok(false);}
            out.try_reserve(1).map_err(|_|Error::Limit)?;
            out.push(Access::new(memory.as_raw(),start,bytes,write).ok_or(Error::Invalid)?);
            Ok(true)
        };
        if let Some(v)=self.tile_views.get(&id){
            let pool=self.tile_pools.get(&v.pool).ok_or(Error::Backend)?;
            return push(pool.memory,v.offset.checked_add(offset).ok_or(Error::Backend)?,bytes);
        }
        if let Some(b)=self.sparse.get(&id){
            let end=offset.checked_add(bytes).ok_or(Error::Invalid)?;
            let mut cursor=offset;
            while cursor<end{
                let page=(cursor/PLACEMENT_ALIGN)*PLACEMENT_ALIGN;
                let within=cursor-page;
                let count=(end-cursor).min(PLACEMENT_ALIGN-within);
                let (memory,base)=match *b.pages.get(&page).ok_or(Error::Invalid)?{
                    SparsePage::Owned(memory)=>(memory,0),
                    SparsePage::Tile{pool,index}=>{
                        let p=self.tile_pools.get(&pool).ok_or(Error::Backend)?;
                        (p.memory,index.checked_mul(PLACEMENT_ALIGN).ok_or(Error::Backend)?)
                    },
                };
                if !push(memory,base.checked_add(within).ok_or(Error::Backend)?,count)?{return Ok(false);}
                cursor+=count;
            }
            return Ok(true);
        }
        if let Some(p)=self.placed.get(&id){
            let b=self.live.get(&p.heap).ok_or(Error::Backend)?;
            let start=b.offset.checked_add(p.offset).and_then(|v|v.checked_add(offset)).ok_or(Error::Backend)?;
            return push(b.memory,start,bytes);
        }
        let b=self.range(id,offset,bytes)?;
        push(b.memory,b.offset.checked_add(offset).ok_or(Error::Backend)?,bytes)
    }
    fn host_access(&mut self,id:u64,offset:u64,bytes:u64,write:bool)->Result<()>{
        let b=self.range(id,offset,bytes)?;
        b.mapping()?;
        if !self.direct_host_buffer(id){return self.drain();}
        let access=crate::hazards::Access::new(b.memory.as_raw(),offset,bytes,write).ok_or(Error::Invalid)?;
        if let Some(ticket)=self.pending_access.conflict(access){
            self.core_stats.host_conflicts=self.core_stats.host_conflicts.saturating_add(1);
            self.wait_through(ticket)?;
        }else if self.progress.pending.is_some(){
            self.core_stats.host_independent=self.core_stats.host_independent.saturating_add(1);
        }
        Ok(())
    }
    pub(crate) fn write_coherent(&mut self,id:u64,offset:u64,data:&[u8])->Result<()>{
        if !(self.managed.contains_key(&id)&&self.evicted.contains_key(&id)){
            self.host_access(id,offset,data.len() as u64,true)?;
        }
        self.write(id,offset,data)?;
        self.touch_managed(id);Ok(())
    }
    pub(crate) fn read_coherent(&mut self,id:u64,offset:u64,bytes:usize)->Result<Vec<u8>>{
        if !(self.managed.contains_key(&id)&&self.evicted.contains_key(&id)){
            self.host_access(id,offset,bytes as u64,false)?;
        }
        let result=self.read(id,offset,bytes)?;
        self.touch_managed(id);Ok(result)
    }
    fn copy_accesses(&self,items:&[[u64;5]])->Result<Option<Vec<crate::hazards::Access>>>{
        let mut accesses=Vec::new();
        accesses.try_reserve_exact(items.len()*2).map_err(|_|Error::Limit)?;
        for &[src,so,dst,doff,size] in items{
            if !self.physical_accesses(src,so,size,false,&mut accesses)?||
               !self.physical_accesses(dst,doff,size,true,&mut accesses)?{return Ok(None);}
        }
        Ok(Some(accesses))
    }
    pub(crate) fn write(&mut self,id:u64,offset:u64,data:&[u8])->Result<()>{
        if self.managed.contains_key(&id){
            if let Some(bytes)=self.evicted.get_mut(&id){
                let start=usize::try_from(offset).map_err(|_|Error::Invalid)?;
                let end=start.checked_add(data.len()).filter(|&n|n<=bytes.len()).ok_or(Error::Invalid)?;
                if data.is_empty(){return Err(Error::Invalid);}
                bytes[start..end].copy_from_slice(data);return Ok(());
            }
        }
        let b=self.range(id,offset,data.len() as u64)?;
        let ptr=b.mapping()?;
        unsafe{std::ptr::copy_nonoverlapping(data.as_ptr(),ptr.add(offset as usize),data.len());}
        Ok(())
    }
    pub(crate) fn read(&self,id:u64,offset:u64,size:usize)->Result<Vec<u8>>{
        if self.managed.contains_key(&id){
            if let Some(bytes)=self.evicted.get(&id){
                let start=usize::try_from(offset).map_err(|_|Error::Invalid)?;
                let end=start.checked_add(size).filter(|&n|n<=bytes.len()).ok_or(Error::Invalid)?;
                if size==0{return Err(Error::Invalid);}
                let mut out=Vec::new();out.try_reserve_exact(size).map_err(|_|Error::Limit)?;
                out.extend_from_slice(&bytes[start..end]);return Ok(out);
            }
        }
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
    fn record_async_access(&mut self,ticket:u64,mut access:Option<Vec<crate::hazards::Access>>){
        if let Some(spans)=&mut access{spans.sort_unstable_by_key(|a|(a.backing,a.start,a.end));}
        let (edges,unknown)=self.pending_access.dependency_count(access.as_deref());
        self.core_stats.async_submissions=self.core_stats.async_submissions.saturating_add(1);
        self.core_stats.dependency_edges=self.core_stats.dependency_edges.saturating_add(edges as u64);
        self.core_stats.opaque_submissions=self.core_stats.opaque_submissions.saturating_add(u64::from(unknown));
        self.pending_access.issued(ticket,access);
    }
    pub(crate) fn core_stats(&self)->[u64;24]{
        let t=&self.core_stats;
        [1,self.logical,self.allocated,self.logical_limit,self.allocation_limit,self.allocation_slots() as u64,self.max_count as u64,
         self.progress.completed.unwrap_or(0),self.progress.pending.unwrap_or(0),self.retired_buffers.len() as u64,self.retired_images.len() as u64,
         t.submissions,t.async_submissions,t.dependency_edges,t.opaque_submissions,t.counter_queries,t.blocking_waits,t.wait_ns,
         t.host_conflicts,t.host_independent,t.retire_requests,t.retired_freed,t.pressure_reclaims,t.pressure_rejections]
    }
    fn completed_timeline(&mut self)->Result<u64>{
        if self.progress.completed.is_none(){
            let observed=unsafe{self.device.get_semaphore_counter_value(self.timeline)?};
            self.progress.observe(observed)?;
        }
        self.progress.completed.ok_or(Error::Backend)
    }
    pub(crate) fn has_pending_submission(&self)->bool{self.progress.pending.is_some()}
    fn wait_through(&mut self,ticket:u64)->Result<()>{
        if self.progress.completed.is_some_and(|done|done>=ticket){return self.collect_retired_buffers();}
        // A nonblocking counter query can retire already completed work
        // without entering a blocking driver wait. It is not a prediction.
        if let Some(last)=self.progress.pending{
            self.core_stats.counter_queries=self.core_stats.counter_queries.saturating_add(1);
            let actual=unsafe{self.device.get_semaphore_counter_value(self.timeline)?};
            if actual>last{return Err(Error::Backend);}
            self.progress.retire_through(actual)?;
            self.collect_retired_buffers()?;
            if self.progress.completed.is_some_and(|done|done>=ticket){return Ok(());}
        }
        self.core_stats.blocking_waits=self.core_stats.blocking_waits.saturating_add(1);
        let start=std::time::Instant::now();
        let waited=unsafe{self.device.wait_semaphores(&vk::SemaphoreWaitInfo::default().semaphores(&[self.timeline]).values(&[ticket]),30_000_000_000)};
        self.core_stats.wait_ns=self.core_stats.wait_ns.saturating_add(start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64);
        waited?;
        self.progress.retire_through(ticket)?;
        self.collect_retired_buffers()
    }
    fn collect_retired_buffers(&mut self)->Result<()>{
        let done=self.progress.completed.unwrap_or(0);
        self.pending_access.retire(done);
        self.collect_retired_sparse(done)?;
        while self.retired_buffers.front().is_some_and(|(ticket,_)|*ticket<=done){
            let (_,b)=self.retired_buffers.pop_front().ok_or(Error::Backend)?;
            self.logical=self.logical.checked_sub(b.size).ok_or(Error::Backend)?;
            self.release_physical_buffer(b);
            self.core_stats.retired_freed=self.core_stats.retired_freed.saturating_add(1);
        }
        while self.retired_images.front().is_some_and(|(ticket,_)|*ticket<=done){
            let (_,image)=self.retired_images.pop_front().ok_or(Error::Backend)?;
            self.free_image(image)?;
            self.core_stats.retired_freed=self.core_stats.retired_freed.saturating_add(1);
        }
        Ok(())
    }
    pub(crate) fn drain(&mut self)->Result<()>{
        if let Some(ticket)=self.progress.pending{self.wait_through(ticket)?;}
        self.collect_retired_buffers()?;
        self.draw_samplers.clear();
        if let Some(draw)=self.pending_graphics_heap.take(){
            let (backing,colors,recorded)=(draw.backing,draw.colors.clone(),draw.recorded);
            drop(draw);
            self.destroy(backing)?;
            if recorded{
                for id in colors{
                    let target=self.images.get_mut(&id).ok_or(Error::Backend)?;
                    target.initialized=true;target.retail_drawn=true;
                }
            }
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
        if self.progress.needs_wait(ticket)?{self.wait_through(ticket)?;}
        println!("V06R WAIT ticket={ticket}");
        Ok(())
    }
    fn submit(&mut self,record:impl FnOnce(&Device,vk::CommandBuffer))->Result<()>{
        let ticket=self.enqueue(record)?;
        self.drain()?;
        if self.progress.completed!=Some(ticket){return Err(Error::Backend);}
        Ok(())
    }
    // Reserve the next timeline bank before touching its mapped root data.
    // The registry lock prevents another producer from changing the ticket
    // between this reservation and enqueue.
    fn reserve_submission_bank(&mut self)->Result<(u64,usize)>{
        self.completed_timeline()?;
        let (_,next)=self.progress.next()?;
        if let Some(old)=self.progress.slot_wait(next)?{
            self.wait_through(old)?;
            println!("V07 SUBMISSION_RING_REUSE retired={old} next={next}");
        }
        Ok((next,(next%SUBMISSION_SLOTS) as usize*64))
    }
    fn record_submission(d:&Device,cb:vk::CommandBuffer,record:impl FnOnce(&Device,vk::CommandBuffer))->Result<()>{
        unsafe{
            d.reset_command_buffer(cb,vk::CommandBufferResetFlags::empty())?;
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
        }
        Ok(())
    }
    fn enqueue(&mut self,record:impl FnOnce(&Device,vk::CommandBuffer))->Result<u64>{self.enqueue_with_wsi(record,None)}
    fn enqueue_with_wsi(&mut self,record:impl FnOnce(&Device,vk::CommandBuffer),wsi:Option<(vk::Semaphore,vk::Semaphore)>)->Result<u64>{
        // WSI and all synchronous callers keep their existing full drain.
        // Only copy_many_async reaches here through the non-draining host path.
        if wsi.is_some(){self.drain()?;}
        self.completed_timeline()?;
        let (current,next)=self.progress.next()?;
        if let Some(old)=self.progress.slot_wait(next)?{
            self.wait_through(old)?;
            println!("V07 SUBMISSION_RING_REUSE retired={old} next={next}");
        }
        let d=&self.device;let cb=self.cbs[(next%SUBMISSION_SLOTS) as usize];
        unsafe{
            Self::record_submission(d,cb,record)?;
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
            self.core_stats.submissions=self.core_stats.submissions.saturating_add(1);
            Ok(next)
        }
    }
    pub(crate) fn fill(&mut self,id:u64,offset:u64,size:u64,value:u32)->Result<()>{
        if offset%4!=0||size%4!=0{return Err(Error::Invalid);}
        self.prepare_managed([id])?;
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
    fn parallel_copy_split(&self,items:&[[u64;5]])->Result<Option<usize>>{
        if self.copy_lane.is_none()||items.len()<4||
            items.iter().try_fold(0u64,|sum,r|sum.checked_add(r[4])).ok_or(Error::Invalid)?<MIB{
            return Ok(None);
        }
        // Sparse bindings and tile-view alias transitions retain the
        // existing one-queue path until their lifetime/alias rules qualify.
        if items.iter().any(|r|[r[0],r[2]].iter().any(|id|self.sparse.contains_key(id)||self.tile_views.contains_key(id))){
            return Ok(None);
        }
        let split=items.len()/2;
        let (Some(mut first),Some(mut second))=(self.copy_accesses(&items[..split])?,self.copy_accesses(&items[split..])?)else{return Ok(None);};
        first.sort_unstable_by_key(|a|(a.backing,a.start,a.end));
        second.sort_unstable_by_key(|a|(a.backing,a.start,a.end));
        Ok((!crate::hazards::overlap(&first,&second)).then_some(split))
    }
    fn enqueue_parallel_copy(&mut self,native:&[NativeCopy],split:usize,policy:CopyPolicy)->Result<u64>{
        let ticket=self.enqueue_joined(
            |d,cb|Self::record_copies(d,cb,&native[..split],policy),
            |d,cb|Self::record_copies(d,cb,&native[split..],policy))?;
        println!("CORE COPY_LANE_SPLIT ticket={ticket} first={split} second={}",native.len()-split);
        Ok(ticket)
    }
    fn enqueue_joined(&mut self,primary:impl FnOnce(&Device,vk::CommandBuffer),
        secondary:impl FnOnce(&Device,vk::CommandBuffer))->Result<u64>{
        self.completed_timeline()?;
        let (current,next)=self.progress.next()?;
        if let Some(old)=self.progress.slot_wait(next)?{self.wait_through(old)?;}
        let slot=(next%SUBMISSION_SLOTS) as usize;
        let lane=self.copy_lane.as_ref().ok_or(Error::Backend)?;
        let d=&self.device;
        // Both command buffers must be completely recorded before either
        // queue receives work. The public timeline only signals after join.
        Self::record_submission(d,self.cbs[slot],primary)?;
        Self::record_submission(d,lane.cbs[slot],secondary)?;
        let semaphore_info=|semaphore,value|vk::SemaphoreSubmitInfo::default()
            .semaphore(semaphore).value(value).stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS);
        let prior=[semaphore_info(self.timeline,current)];
        let primary_cmd=[vk::CommandBufferSubmitInfo::default().command_buffer(self.cbs[slot])];
        let secondary_cmd=[vk::CommandBufferSubmitInfo::default().command_buffer(lane.cbs[slot])];
        let primary_signal=[semaphore_info(lane.primary_done,next)];
        let secondary_signal=[semaphore_info(lane.secondary_done,next)];
        let both=[primary_signal[0],secondary_signal[0]];
        let joined=[semaphore_info(self.timeline,next)];
        let secondary=[vk::SubmitInfo2::default().wait_semaphore_infos(&prior)
            .command_buffer_infos(&secondary_cmd).signal_semaphore_infos(&secondary_signal)];
        let primary=[
            vk::SubmitInfo2::default().wait_semaphore_infos(&prior)
                .command_buffer_infos(&primary_cmd).signal_semaphore_infos(&primary_signal),
            vk::SubmitInfo2::default().wait_semaphore_infos(&both).signal_semaphore_infos(&joined),
        ];
        // Failure after a partial queue submission is fatal to the
        // session; device-idle teardown retains every referenced object.
        unsafe{d.queue_submit2(lane.queue,&secondary,vk::Fence::null())}.map_err(|e|{
            eprintln!("CORE COPY_LANE secondary submit {e:?}");Error::Backend
        })?;
        unsafe{d.queue_submit2(self.queue,&primary,vk::Fence::null())}.map_err(|e|{
            eprintln!("CORE COPY_LANE primary/join submit {e:?}");Error::Backend
        })?;
        self.progress.issued(next);
        self.core_stats.submissions=self.core_stats.submissions.saturating_add(1);
        self.core_stats.parallel_batches=self.core_stats.parallel_batches.saturating_add(1);
        Ok(next)
    }
    fn copy_many_inner(&mut self,items:&[[u64;5]],asynchronous:bool)->Result<u64>{
        if items.is_empty()||items.len()>4096{return Err(Error::Invalid);}
        self.prepare_managed(items.iter().flat_map(|r|[r[0],r[2]]))?;
        let access=if asynchronous{
            self.pending_access.reserve().map_err(|_|Error::Limit)?;
            self.copy_accesses(items)?
        }else{None};
        let policy=self.copy_policy;
        // A common synchronous one-region upload/copy needs neither a heap allocation
        // nor a dependency scan. Use the same preflight as larger batches.
        let ticket=if let [item]=items{
            let (src,dst,region)=self.plan_copy(*item)?;
            self.enqueue(|d,cb|unsafe{d.cmd_copy_buffer(cb,src,dst,&[region])})?
        }else{
            let native=self.plan_copies(items)?;
            if let Some(split)=self.parallel_copy_split(items)?{
                self.enqueue_parallel_copy(&native,split,policy)?
            }else{
                self.enqueue(|d,cb|Self::record_copies(d,cb,&native,policy))?
            }
        };
        if asynchronous{
            self.record_async_access(ticket,access);
            let unretired=ticket-self.progress.completed.ok_or(Error::Backend)?;
            println!("V06R COPY_ASYNC ticket={ticket} count={}",items.len());
            println!("V07 SUBMISSION_RING issued={ticket} unretired={unretired} slots={SUBMISSION_SLOTS}");
        }else{self.drain()?;}
        println!("V06C COPY_BATCH count={} submissions=1",items.len());
        Ok(ticket)
    }
    fn color_format(&self,dxgi:u32)->Result<(vk::Format,u64)>{
        supported_color_format(self.color_mask,dxgi)
    }
    // Conservative format capability projection. Native image usage and
    // hardware checks must both succeed; never copy desktop support bits
    // wholesale into the guest ABI. No allocation or command submission.
    pub(crate) fn retail_feature_format(&self,dxgi:u32,samples:u32)->Result<[u32;3]>{
        if dxgi>191||!matches!(samples,1|2|4|8){return Err(Error::Invalid);}
        let mut support=0u32;
        let mut quality=0u32;
        let admitted=|flags:u32,count:u32|self.image_spec_dim(4,4,1,Plane,dxgi,Some(flags),true,count).is_ok();
        if let Some(f)=crate::retail_format::info(dxgi).filter(|f|f.general){
            if admitted(0,1){
                support|=0x20; // TEXTURE2D
                let props=unsafe{self.instance.get_physical_device_format_properties(self.physical,f.typed.vk)}.optimal_tiling_features;
                if let Some(class)=crate::retail_format::graphics_sampled_class(f.typed.vk){
                    support|=0x100; // SHADER_LOAD
                    if class==1&&props.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR){support|=0x200;}
                }
                if crate::retail_format::xg_format(dxgi).is_some()&&
                    self.image_spec_dim(4,4,1,MipPlane{mips:2},dxgi,Some(0),true,1).is_ok(){support|=0x1000;}
            }
            if admitted(1,1){support|=0x20|0x4000;}
            if samples==1&&support!=0{quality=1;}
            if samples>1&&matches!(dxgi,10|24|26|28|29|61|87|91)&&admitted(1,samples){quality=1;}
        }
        // Depth-format admission is separate from typed color formats;
        // typeless aliases are metadata only, not a advertised DSV format.
        if matches!(dxgi,20|40|45|55)&&admitted(10,1){
            support|=0x20|0x10000;
            if admitted(10,samples){quality=1;}
        }
        Ok([support,0,quality])
    }
    fn image_format(&self,dxgi:u32,required:vk::FormatFeatureFlags)->Result<(vk::Format,u64)>{
        if dxgi==65&&!self.maintenance5{return Err(Error::Invalid);}
        let f=crate::retail_format::info(dxgi).ok_or(Error::Invalid)?.typed;
        let (format,texel)=(f.vk,u64::from(f.bytes));
        let props=unsafe{self.instance.get_physical_device_format_properties(self.physical,format)};
        if !props.optimal_tiling_features.contains(required){
            return Err(Error::Invalid);
        }
        Ok((format,texel))
    }
    // The old wire records imply color-attachment usage. Extended records
    // carry the actual supported D3D resource flags, not Vulkan bit values.
    fn image_spec(&self,width:u32,height:u32,dxgi:u32,flags:Option<u32>,metadata_only:bool)->Result<(vk::ImageCreateInfo<'static>,u64)>{
        self.image_spec_dim(width,height,1,Plane,dxgi,flags,metadata_only,1)
    }
    // Typeless depth resources use the matching native depth attachment format.
    // This does not authorize typeless reinterpretation or plane sampling.
    fn depth_format(dxgi:u32)->Option<(vk::Format,u64)>{
        use crate::frontend_depth::DepthFamily::*;
        let family=crate::frontend_depth::DepthFamily::from_dxgi(dxgi)?;
        let format=match family{D32S8=>vk::Format::D32_SFLOAT_S8_UINT,D32=>vk::Format::D32_SFLOAT,
            D24S8=>vk::Format::D24_UNORM_S8_UINT,D16=>vk::Format::D16_UNORM};
        Some((format,family.attachment_bytes()))
    }
    fn depth_aspects(format:vk::Format)->vk::ImageAspectFlags{
        match format{vk::Format::D32_SFLOAT_S8_UINT|vk::Format::D24_UNORM_S8_UINT=>vk::ImageAspectFlags::DEPTH|vk::ImageAspectFlags::STENCIL,
            vk::Format::D32_SFLOAT|vk::Format::D16_UNORM=>vk::ImageAspectFlags::DEPTH,_=>vk::ImageAspectFlags::COLOR}
    }
    fn image_spec_dim(&self,width:u32,height:u32,depth:u32,dimension:ImageDimension,dxgi:u32,flags:Option<u32>,metadata_only:bool,samples:u32)->Result<(vk::ImageCreateInfo<'static>,u64)>{
        self.image_spec_dim_with_depth_transfer(width,height,depth,dimension,dxgi,flags,metadata_only,samples,false)
    }
    fn image_spec_dim_with_depth_transfer(&self,width:u32,height:u32,depth:u32,dimension:ImageDimension,dxgi:u32,flags:Option<u32>,metadata_only:bool,samples:u32,depth_transfer:bool)->Result<(vk::ImageCreateInfo<'static>,u64)>{
        if depth_transfer&&(dimension!=Plane||samples!=1||!matches!(flags,Some(2)|Some(10))){return Err(Error::Invalid);}
        let volume=dimension==Volume;
        let line=dimension.is_line();
        let mips=dimension.mips();
        if line && (height!=1 || samples!=1 || mips==0 || mips>u32::BITS-width.leading_zeros()
            || !matches!(flags,Some(0|4)) || crate::retail_format::line_format(dxgi).is_none()
            || (matches!(dxgi,29|65|67) && flags==Some(4))) { return Err(Error::Invalid); }
        let mip_plane=dimension.is_mip_plane();
        let compressed=crate::retail_format::block_info(dxgi).is_some();
        if compressed&&(!mip_plane||flags!=Some(0)||unsafe{self.instance.get_physical_device_features(self.physical)}.texture_compression_bc!=vk::TRUE){return Err(Error::Invalid);}
        if mip_plane&&(samples!=1||mips==0||mips>32-width.max(height).leading_zeros()||
            depth==0||depth>64||!matches!(flags,Some(0|4))||
            (!compressed&&crate::retail_format::xg_format(dxgi).is_none())||
            (flags==Some(4)&&!crate::retail_format::xg_storage(dxgi))){return Err(Error::Invalid);}
        let sample_flags=Self::image_sample_flags(samples)?;
        if matches!(flags,Some(2)|Some(10)){
            let (format,texel)=Self::depth_format(dxgi).ok_or(Error::Invalid)?;
            if volume||depth!=1||width==0||height==0||width>16384||height>16384{return Err(Error::Invalid);}
            let mut usage=vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;
            let mut features=vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT;
            if flags==Some(2){usage|=vk::ImageUsageFlags::SAMPLED;features|=vk::FormatFeatureFlags::SAMPLED_IMAGE;}
            if depth_transfer{
                usage|=vk::ImageUsageFlags::TRANSFER_SRC|vk::ImageUsageFlags::TRANSFER_DST;
                features|=vk::FormatFeatureFlags::TRANSFER_SRC|vk::FormatFeatureFlags::TRANSFER_DST;
            }
            let props=unsafe{self.instance.get_physical_device_format_properties(self.physical,format)};
            if !props.optimal_tiling_features.contains(features){return Err(Error::Invalid);}
            let limits=unsafe{self.instance.get_physical_device_image_format_properties(self.physical,format,vk::ImageType::TYPE_2D,vk::ImageTiling::OPTIMAL,usage,vk::ImageCreateFlags::empty())}?;
            if width>limits.max_extent.width||height>limits.max_extent.height||!limits.sample_counts.contains(sample_flags){return Err(Error::Invalid);}
            return Ok((vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D).format(format)
                .extent(vk::Extent3D{width,height,depth:1}).mip_levels(1).array_layers(1).samples(sample_flags)
                .tiling(vk::ImageTiling::OPTIMAL).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE)
                .initial_layout(vk::ImageLayout::UNDEFINED),texel));
        }
        if samples!=1&&(volume||depth!=1||!matches!(dxgi,10|24|26|28|29|61|87|91)||!matches!(flags,Some(1)|Some(9))){return Err(Error::Invalid);}
        if volume&&(flags!=Some(0)||!crate::retail_format::by_dxgi(dxgi).is_some_and(|f|f.single_volume_tile(width,height,depth))){return Err(Error::Invalid);}
        if !volume&&(depth==0||depth>64||depth>1&&!line&&!mip_plane&&(samples!=1||flags!=Some(0))){return Err(Error::Invalid);}
        let layers=if volume{1}else{depth};let image_depth=if volume{depth}else{1};
        let mut create_flags=if (dimension==Plane||mip_plane)&&layers>=6&&width==height{vk::ImageCreateFlags::CUBE_COMPATIBLE}else{vk::ImageCreateFlags::empty()};
        let image_type=dimension.image_type();
        let mut usage=vk::ImageUsageFlags::TRANSFER_SRC|vk::ImageUsageFlags::TRANSFER_DST;
        let mut features=vk::FormatFeatureFlags::TRANSFER_SRC|vk::FormatFeatureFlags::TRANSFER_DST;
        let flags=flags.unwrap_or(1|8);
        if dxgi==67&&flags!=0{return Err(Error::Invalid);}
        // Do not let the legacy image fallback bypass typed sRGB usage policy.
        if matches!(dxgi,29|91)&&flags&4!=0{return Err(Error::Invalid);}
        if dxgi==65&&(!self.maintenance5||samples!=1||
            !(line&&flags==0 || dimension==Plane&&layers==1&&matches!(flags,0|1))){return Err(Error::Invalid);}
        let general_plane=if dimension==Plane&&layers==1&&samples==1{
            crate::retail_format::native_plane_usage(dxgi,flags,width,height)
        }else{None};
        if general_plane.is_none()&&!line&&!mip_plane&&!matches!(dxgi,10|24|26|28|29|61|65|87|91)&&
            ((flags!=0&&!(dxgi==2&&flags==4&&dimension==Plane&&layers==1&&samples==1))||!crate::retail_format::by_dxgi(dxgi).is_some_and(|f|if volume{f.single_tile(width,height)}else{f.small_native(width,height)})){return Err(Error::Invalid);}
        if flags&!13!=0||flags==8{return Err(Error::Invalid);}
        if flags&1!=0{usage|=vk::ImageUsageFlags::COLOR_ATTACHMENT;features|=vk::FormatFeatureFlags::COLOR_ATTACHMENT;}
        if flags&4!=0{usage|=vk::ImageUsageFlags::STORAGE;features|=vk::FormatFeatureFlags::STORAGE_IMAGE;}
        if flags&8==0{usage|=vk::ImageUsageFlags::SAMPLED;features|=vk::FormatFeatureFlags::SAMPLED_IMAGE;}
        if let Some((u,f))=general_plane{usage=u;features=f;}
        // Metadata queries create only a temporary unbound VkImage. They
        // must not inherit the deliberately small allocation smoke profile.
        let limit=if metadata_only||std::env::var_os("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB").is_some(){16384}else{2048};
        let limit=if dimension==Plane||mip_plane {limit.min(self.max_image_dimension)} else {limit};
        if width==0||height==0||width>limit||height>limit{return Err(Error::Invalid);}
        let packed_storage=dxgi==86&&flags&4!=0;
        let (format,texel)=if packed_storage{
            if dimension!=Plane||layers!=1||samples!=1{return Err(Error::Invalid);}
            // R16_UINT is the bit-identical storage backing; typed color views
            // retain A1R5G5B5. Do not require STORAGE on the normalized view.
            self.image_format(86,features&!vk::FormatFeatureFlags::STORAGE_IMAGE)?;
            self.image_format(57,vk::FormatFeatureFlags::STORAGE_IMAGE)?;
            create_flags|=vk::ImageCreateFlags::MUTABLE_FORMAT|vk::ImageCreateFlags::EXTENDED_USAGE;
            (vk::Format::R16_UINT,2)
        }else if general_plane.is_none()&&features==vk::FormatFeatureFlags::COLOR_ATTACHMENT|vk::FormatFeatureFlags::TRANSFER_SRC|vk::FormatFeatureFlags::TRANSFER_DST {
            self.color_format(dxgi)?
        }else{self.image_format(dxgi,features)?};
        let limits=match unsafe{self.instance.get_physical_device_image_format_properties(self.physical,format,image_type,vk::ImageTiling::OPTIMAL,usage,create_flags)}{
            Ok(v)=>v,
            Err(vk::Result::ERROR_FORMAT_NOT_SUPPORTED)=>return Err(Error::Invalid),
            Err(_)=>return Err(Error::Backend),
        };
        if mips>limits.max_mip_levels||width>limits.max_extent.width||height>limits.max_extent.height||image_depth>limits.max_extent.depth||layers>limits.max_array_layers||!limits.sample_counts.contains(sample_flags){
            return Err(Error::Invalid);
        }
        let info=vk::ImageCreateInfo::default().image_type(image_type).format(format)
            .flags(create_flags).extent(vk::Extent3D{width,height,depth:image_depth}).mip_levels(mips).array_layers(layers).samples(sample_flags)
            .tiling(vk::ImageTiling::OPTIMAL).usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE).initial_layout(vk::ImageLayout::UNDEFINED);
        Ok((info,texel))
    }
    fn create_image_checked(&self,info:&vk::ImageCreateInfo<'_>)->Result<vk::Image>{
        if info.format==vk::Format::R16_UINT&&info.flags.contains(vk::ImageCreateFlags::MUTABLE_FORMAT){
            let formats=[vk::Format::R16_UINT,vk::Format::A1R5G5B5_UNORM_PACK16];
            let mut list=vk::ImageFormatListCreateInfo::default().view_formats(&formats);
            let info=(*info).push_next(&mut list);
            Ok(unsafe{self.device.create_image(&info,None)?})
        }else{Ok(unsafe{self.device.create_image(info,None)?})}
    }
    fn image_sample_flags(samples:u32)->Result<vk::SampleCountFlags>{
        match samples{1=>Ok(vk::SampleCountFlags::TYPE_1),2=>Ok(vk::SampleCountFlags::TYPE_2),
            4=>Ok(vk::SampleCountFlags::TYPE_4),8=>Ok(vk::SampleCountFlags::TYPE_8),_=>Err(Error::Invalid)}
    }
    // Native UNKNOWN-layout color MSAA only. The guest default is 4 MiB;
    // accept a conservative small-resource subset on explicit 64 KiB requests.
    // Both query and creation check the same actual VkImage requirements.
    fn msaa_extent(req:vk::MemoryRequirements,logical:u64,requested:u64,dedicated:bool)->Result<(u64,u64)>{
        let alignment=match requested{0|4194304=>4194304,65536=>65536,_=>return Err(Error::Invalid)};
        if logical==0||req.size<logical||!req.alignment.is_power_of_two()||req.alignment>alignment{return Err(Error::Invalid);}
        if alignment==65536&&(logical>65536||req.size>4194304||dedicated){return Err(Error::Invalid);}
        let bytes=req.size.checked_add(alignment-1).ok_or(Error::Limit)?&!(alignment-1);
        Ok((bytes,alignment))
    }
    pub(crate) fn msaa_image_requirements(&self,width:u32,height:u32,dxgi:u32,flags:u32,samples:u32,alignment:u64)->Result<(u64,u64)>{
        let depth=matches!(flags,2|10)&&Self::depth_format(dxgi).is_some();
        let color=flags==1&&matches!(dxgi,10|65);
        if samples==1&&(!(depth||color)||!matches!(alignment,0|65536)){return Err(Error::Invalid);}
        let (info,texel)=self.image_spec_dim(width,height,1,Plane,dxgi,Some(flags),true,samples)?;
        let logical=u64::from(width)*u64::from(height)*texel*u64::from(samples);
        let handle=self.create_image_checked(&info)?;
        let (req,dedicated)=self.image_requirements_native(handle);
        unsafe{self.device.destroy_image(handle,None);}
        let (bytes,align)=if samples==1{Self::image_extent(req)?}else{Self::msaa_extent(req,logical,alignment,dedicated)?};
        if depth{println!("V07 DEPTH_REQUIREMENTS format={dxgi} samples={samples} bytes={bytes} alignment={align}");}
        if samples==1&&color{println!("V07 NATIVE_COLOR_REQUIREMENTS format={dxgi} bytes={bytes} alignment={align}");}
        println!("V07 MSAA_REQUIREMENTS format={dxgi} samples={samples} requested={alignment} bytes={bytes} alignment={align} native_size={} native_alignment={}",req.size,req.alignment);
        Ok((bytes,align))
    }
    pub(crate) fn msaa_image_create(&mut self,width:u32,height:u32,dxgi:u32,flags:u32,samples:u32,alignment:u64,place:Option<(u64,u64)>)->Result<u64>{
        let depth=matches!(flags,2|10)&&Self::depth_format(dxgi).is_some();
        let color=flags==1&&matches!(dxgi,10|65);
        if samples==1&&(!(depth||color)||!matches!(alignment,0|65536)){return Err(Error::Invalid);}
        self.image_create_dim(width,height,1,Plane,dxgi,Some(flags),place,false,samples,alignment)
    }
    fn array_profile(width:u32,height:u32,layers:u32,dxgi:u32,flags:u32,alignment:u64)->Result<()> {
        let f=crate::retail_format::by_dxgi(dxgi).ok_or(Error::Invalid)?;
        if !(2..=64).contains(&layers)||flags!=0||!matches!(alignment,0|4096|65536)||!f.small_native(width,height)||
            u64::from(width)*u64::from(height)*u64::from(layers)*u64::from(f.bytes)>65536{return Err(Error::Invalid);}
        Ok(())
    }
    pub(crate) fn array_requirements(&self,width:u32,height:u32,layers:u32,dxgi:u32,flags:u32,alignment:u64)->Result<(u64,u64)>{
        Self::array_profile(width,height,layers,dxgi,flags,alignment)?;
        let (info,_)=self.image_spec_dim(width,height,layers,Plane,dxgi,Some(flags),true,1)?;
        let handle=self.create_image_checked(&info)?;let (req,dedicated)=self.image_requirements_native(handle);
        unsafe{self.device.destroy_image(handle,None);}
        if alignment==4096{if dedicated{return Err(Error::Invalid);}Self::small_image_extent(req)}else{Self::image_extent(req)}
    }
    pub(crate) fn array_create(&mut self,width:u32,height:u32,layers:u32,dxgi:u32,flags:u32,alignment:u64,place:Option<(u64,u64)>)->Result<u64>{
        Self::array_profile(width,height,layers,dxgi,flags,alignment)?;
        self.image_create_dim(width,height,layers,Plane,dxgi,Some(flags),place,alignment==4096,1,0)
    }
    pub(crate) fn retail_array_create(&mut self,width:u32,height:u32,layers:u32,dxgi:u32)->Result<u64>{
        crate::xg::CopyPlan::retail_array(width,height,layers,dxgi).map_err(|_|Error::Invalid)?;
        self.image_create_dim(width,height,layers,Plane,dxgi,Some(0),None,false,1,0)
    }
    pub(crate) fn line_requirements(&self,width:u32,height:u32,layers:u32,mips:u32,format:u32,flags:u32,alignment:u64)->Result<(u64,u64)>{
        Self::line_alignment(width,layers,format,alignment)?;
        let (info,_)=self.image_spec_dim(width,height,layers,Line{mips},format,Some(flags),true,1)?;
        let handle=self.create_image_checked(&info)?;
        let (req,dedicated)=self.image_requirements_native(handle);
        unsafe{self.device.destroy_image(handle,None);}
        if alignment==4096 {
            if dedicated {return Err(Error::Invalid);}
            Self::small_image_extent(req)
        } else {Self::image_extent(req)}
    }
    fn line_alignment(width:u32,layers:u32,format:u32,alignment:u64)->Result<()> {
        let f=crate::retail_format::line_format(format).ok_or(Error::Invalid)?;
        let top=u64::from(width).checked_mul(u64::from(layers)).and_then(|n|n.checked_mul(u64::from(f.bytes))).ok_or(Error::Invalid)?;
        if !matches!(alignment,0|4096|65536) || (alignment==4096 && top>65536) {return Err(Error::Invalid);}
        Ok(())
    }
    pub(crate) fn line_create(&mut self,width:u32,height:u32,layers:u32,mips:u32,format:u32,flags:u32,alignment:u64,place:Option<(u64,u64)>)->Result<u64>{
        Self::line_alignment(width,layers,format,alignment)?;
        self.image_create_dim(width,height,layers,Line{mips},format,Some(flags),place,alignment==4096,1,0)
    }
    pub(crate) fn linear_requirements(&self,desc:crate::xg::LinearDesc)->Result<(u64,u64)>{
        let backing=desc.plan().map_err(|_|Error::Invalid)?;
        let dim=if desc.dimension==2{Line{mips:desc.mips}}else{Plane};
        let _spec=self.image_spec_dim(desc.width,desc.height,desc.layers,dim,desc.format,Some(desc.flags & 4),true,1)?;
        Ok((backing.bytes,backing.alignment))
    }
    pub(crate) fn linear_create(&mut self,desc:crate::xg::LinearDesc)->Result<u64>{
        let backing=desc.plan().map_err(|_|Error::Invalid)?;
        let dim=if desc.dimension==2{Line{mips:desc.mips}}else{Plane};
        let id=self.image_create_dim(desc.width,desc.height,desc.layers,dim,desc.format,Some(desc.flags & 4),None,false,1,0)?;
        self.images.get_mut(&id).expect("created linear image").linear_backing=Some(backing);
        Ok(id)
    }
    pub(crate) fn xg_line_transfer(&mut self,id:u64,input:&[u8],download:bool)->Result<Vec<u8>>{
        let backing=self.images.get(&id).and_then(|i|i.linear_backing.as_ref()).ok_or(Error::Invalid)?;
        let bytes=backing.bytes;
        if input.len() as u64!=bytes{return Err(Error::Invalid);}
        let d=backing.desc;
        let exact=(d.dimension,d.width,d.height,d.layers,d.mips,d.format,d.flags)==(2,256,1,1,1,29,0x300000)
            && matches!(d.requested,0|4096);
        let mut ops:Vec<_>=if d.dimension==3 {
            vec![[if download{2}else{4},id,0,0,backing.pitch,0]]
        }else{
            backing.rows.iter().enumerate().map(|(sub,&(offset,width))|
                [if download{8}else{9},id,0,offset,u64::from(width),sub as u64]).collect()
        };
        let staging=self.create(bytes)?;
        for row in &mut ops{row[2]=staging;}
        let result=(||{
            // Seed padding on download; Vulkan touches only the visible texels.
            self.write(staging,0,input)?;
            self.image_batch(&ops)?;
            if download{self.read(staging,0,input.len())}else{Ok(Vec::new())}
        })();
        if self.has_pending_submission(){self.drain()?;}
        self.destroy(staging)?;
        let output=result?;
        if exact {
            let direction=if download{"READBACK"}else{"UPLOAD"};
            println!("V07 MVP_LINEAR_1D_{direction} format=29 requested={} storage={bytes} id={id}",d.requested);
        }
        Ok(output)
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
    fn small_image_extent(req:vk::MemoryRequirements)->Result<(u64,u64)>{
        const ALIGN:u64=4096;
        if req.size<4||!req.alignment.is_power_of_two(){return Err(Error::Backend);}
        if req.alignment>ALIGN{return Err(Error::Invalid);}
        let size=req.size.checked_add(ALIGN-1).ok_or(Error::Limit)?&!(ALIGN-1);
        Ok((size,ALIGN))
    }
    fn small_image_profile(width:u32,height:u32,dxgi:u32,flags:u32,alignment:u64)->Result<()>{
        if flags!=0||alignment!=4096||!crate::retail_format::by_dxgi(dxgi).is_some_and(|f|f.small_native(width,height)){return Err(Error::Invalid);}
        Ok(())
    }
    pub(crate) fn small_image_requirements(&self,width:u32,height:u32,dxgi:u32,flags:u32,alignment:u64)->Result<(u64,u64)>{
        Self::small_image_profile(width,height,dxgi,flags,alignment)?;
        let (info,_)=self.image_spec(width,height,dxgi,Some(flags),true)?;
        let handle=self.create_image_checked(&info)?;
        let (req,dedicated)=self.image_requirements_native(handle);
        unsafe{self.device.destroy_image(handle,None);}
        if dedicated{return Err(Error::Invalid);}
        let (size,align)=Self::small_image_extent(req)?;
        println!("V07 SMALL_RGBA_REQUIREMENTS size={size} alignment={align} native_size={} native_alignment={}",req.size,req.alignment);
        Ok((size,align))
    }
    pub(crate) fn image_requirements(&self,width:u32,height:u32,dxgi:u32)->Result<(u64,u64)>{
        self.image_requirements_with_usage(width,height,dxgi,None)
    }
    pub(crate) fn image_requirements_with_usage(&self,width:u32,height:u32,dxgi:u32,flags:Option<u32>)->Result<(u64,u64)>{
        let (info,texel)=self.image_spec(width,height,dxgi,flags,true)?;
        let handle=self.create_image_checked(&info)?;
        let (req,dedicated)=self.image_requirements_native(handle);
        unsafe{self.device.destroy_image(handle,None);}
        let (bytes,alignment)=Self::image_extent(req)?;
        if bytes<u64::from(width)*u64::from(height)*texel{return Err(Error::Backend);}
        println!("V07 IMAGE_REQUIREMENTS width={width} height={height} format={dxgi} bytes={bytes} alignment={alignment} dedicated={dedicated} usage=0x{:x}",info.usage.as_raw());
        Ok((bytes,alignment))
    }
    fn admit_image_slots(&mut self,logical:u64)->Result<()>{
        loop{
            if self.logical.checked_add(logical).ok_or(Error::Limit)?<=self.logical_limit&&
                slots_fit(self.allocation_slots(),1,self.max_count){return Ok(());}
            if !self.reclaim_one()?{return Err(Error::Limit);}
        }
    }
    pub(crate) fn image_heap_create(&mut self,bytes:u64)->Result<u64>{
        if bytes==0||bytes%PLACEMENT_ALIGN!=0{return Err(Error::Invalid);}
        if bytes>self.resource_limit{return Err(Error::Limit);}
        self.admit_image_slots(bytes)?;
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        // Separate optimal-image-only heap: never mix linear buffer and
        // optimal image bindings or assume bufferImageGranularity is zero.
        let local=|i:u32|self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL);
        let ty=(0..self.props.memory_type_count).find(|&i|local(i)&&!self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE))
            .or_else(||(0..self.props.memory_type_count).find(|&i|local(i))).ok_or(Error::Backend)?;
        let heap=heap_for_type(&self.props,ty);
        let memory=if self.deferred_image_heaps||self.independent_image_heaps{
            vk::DeviceMemory::null()
        }else{
            self.admit_allocation(bytes,ty)?;
            let memory=unsafe{self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(ty),None)?};
            self.allocated+=bytes;self.heap_usage[heap]+=bytes;memory
        };
        self.image_heaps.insert(id,ImageHeap{memory,ty,heap,bytes,open:true,independent:self.independent_image_heaps,ranges:BTreeMap::new()});
        self.next=next;self.logical+=bytes;
        println!("V02M IMAGE_HEAP_CREATE id={id} bytes={bytes}");
        if memory==vk::DeviceMemory::null(){println!("CORE IMAGE_HEAP_DEFERRED id={id} bytes={bytes}");}
        Ok(id)
    }
    fn release_image_heap_if_unused(&mut self,id:u64)->Result<()>{
        let p=self.image_heaps.get(&id).ok_or(Error::Backend)?;
        if !p.open&&p.ranges.is_empty(){
            let p=self.image_heaps.remove(&id).ok_or(Error::Backend)?;
            if p.memory!=vk::DeviceMemory::null(){
                unsafe{self.device.free_memory(p.memory,None);}
                self.allocated-=p.bytes;self.heap_usage[p.heap]-=p.bytes;
            }
            self.logical-=p.bytes;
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
        self.image_create_internal(width,height,dxgi,None,None,false)
    }
    pub(crate) fn image_placed_create(&mut self,heap:u64,offset:u64,width:u32,height:u32,dxgi:u32)->Result<u64>{
        self.image_create_internal(width,height,dxgi,None,Some((heap,offset)),false)
    }
    pub(crate) fn image_create_with_usage(&mut self,width:u32,height:u32,dxgi:u32,flags:u32,place:Option<(u64,u64)>)->Result<u64>{
        self.image_create_internal(width,height,dxgi,Some(flags),place,false)
    }
    pub(crate) fn small_image_create(&mut self,width:u32,height:u32,dxgi:u32,flags:u32,alignment:u64,place:Option<(u64,u64)>)->Result<u64>{
        Self::small_image_profile(width,height,dxgi,flags,alignment)?;
        self.image_create_internal(width,height,dxgi,Some(flags),place,true)
    }
    pub(crate) fn retail_microtile_create(&mut self,width:u32,height:u32)->Result<u64>{
        self.retail_typed_microtile_create(width,height,42,0x00300004)
    }
    // Native-owned UNKNOWN-layout mip chains. Do not send them through
    // the XG allocator or expose a fictitious CPU swizzle.
    fn native_mip_profile(desc:crate::xg::TypedLayout)->Result<()>{
        if desc.layout!=0||desc.flags&!0x00300004!=0{return Err(Error::Invalid);}
        if let Some(f)=crate::retail_format::block_info(desc.format){
            if desc.mips==0||desc.flags&4!=0||!matches!(desc.alignment,0|4096|65536){return Err(Error::Invalid);}
            let top=u64::from(desc.width.div_ceil(4))*u64::from(desc.height.div_ceil(4))*u64::from(f.typed.bytes);
            if desc.alignment==4096&&top.checked_mul(u64::from(desc.layers)).is_none_or(|n|n>65536){return Err(Error::Invalid);}
        }else if !matches!(desc.alignment,0|65536)||desc.mips<2{return Err(Error::Invalid);}
        Ok(())
    }
    pub(crate) fn native_mip_requirements(&self,desc:crate::xg::TypedLayout)->Result<(u64,u64)>{
        Self::native_mip_profile(desc)?;
        let (info,texel)=self.image_spec_dim(desc.width,desc.height,desc.layers,MipPlane{mips:desc.mips},
            desc.format,Some(desc.flags&4),true,1)?;
        let handle=self.create_image_checked(&info)?;
        let (req,dedicated)=self.image_requirements_native(handle);
        unsafe{self.device.destroy_image(handle,None);}
        let (bytes,alignment)=if desc.alignment==4096{
            if dedicated{return Err(Error::Invalid);}
            Self::small_image_extent(req)?
        }else{Self::image_extent(req)?};
        let block=crate::retail_format::block_width(info.format);
        let minimum=(0..desc.mips).map(|m|u64::from((desc.width>>m).max(1).div_ceil(block))*u64::from((desc.height>>m).max(1).div_ceil(block))*u64::from(desc.layers)*texel).sum::<u64>();
        if bytes<minimum{return Err(Error::Backend);}
        Ok((bytes,alignment))
    }
    pub(crate) fn native_mip_create(&mut self,desc:crate::xg::TypedLayout,place:Option<(u64,u64)>)->Result<u64>{
        Self::native_mip_profile(desc)?;
        self.image_create_dim(desc.width,desc.height,desc.layers,MipPlane{mips:desc.mips},
            desc.format,Some(desc.flags&4),place,desc.alignment==4096,1,0)
    }
    // Native-owned typed XG plane, including a single mip: validate the
    // actual guest backing geometry without claiming coherent CPU aliasing.
    pub(crate) fn typed_xg_create(&mut self,desc:crate::xg::TypedLayout,place:Option<(u64,u64)>)->Result<u64>{
        desc.requirements().map_err(|_|Error::Invalid)?;
        let id=self.image_create_dim(desc.width,desc.height,desc.layers,MipPlane{mips:desc.mips},desc.format,Some(desc.flags&4),place,false,1,0)?;
        self.images.get_mut(&id).ok_or(Error::Backend)?.typed_backing=Some(desc);
        println!("G03 MIP_PLANE_CREATE id={id} format={} width={} height={} layers={} mips={} placed={}",desc.format,desc.width,desc.height,desc.layers,desc.mips,place.is_some());
        Ok(id)
    }
    pub(crate) fn retail_typed_microtile_create(&mut self,width:u32,height:u32,format:u32,flags:u32)->Result<u64>{
        let plan=crate::xg::CopyPlan::typed_microtile(width,height,format,flags).map_err(|_|Error::Invalid)?;
        let id=self.image_create_internal(width,height,format,Some(flags&4),None,false)?;
        self.images.get_mut(&id).ok_or(Error::Backend)?.microtile=true;
        println!("V07 MICROTILE_NATIVE_CREATE width={width} height={height} bytes={} id={id}",plan.source_bytes);
        Ok(id)
    }
    pub(crate) fn retail_volume_create(&mut self,width:u32,height:u32,depth:u32,dxgi:u32)->Result<u64>{
        crate::xg::retail_volume_requirements(width,height,depth,dxgi,261,0x00300000,4096).map_err(|_|Error::Invalid)?;
        self.image_create_dim(width,height,depth,Volume,dxgi,Some(0),None,false,1,0)
    }
    fn image_create_internal(&mut self,width:u32,height:u32,dxgi:u32,flags:Option<u32>,place:Option<(u64,u64)>,small:bool)->Result<u64>{
        self.image_create_dim(width,height,1,Plane,dxgi,flags,place,small,1,0)
    }
    fn image_create_dim(&mut self,width:u32,height:u32,depth:u32,dimension:ImageDimension,dxgi:u32,flags:Option<u32>,place:Option<(u64,u64)>,small:bool,samples:u32,msaa_alignment:u64)->Result<u64>{
        self.image_create_dim_with_depth_transfer(width,height,depth,dimension,dxgi,flags,place,small,samples,msaa_alignment,false)
    }
    // Wait only on retired images occupying the requested logical range.
    // Live overlapping placements are invalid, even if another overlapping
    // extent could be reclaimed. Validate the entire interval before waiting.
    fn await_image_placement(&mut self,pool:u64,offset:u64,end:u64)->Result<()>{
        let heap=self.image_heaps.get(&pool).filter(|p|p.open).ok_or(Error::Invalid)?;
        if end<=offset||end>heap.bytes{return Err(Error::Invalid);}
        let mut last=None;
        for (&base,&(limit,id)) in heap.ranges.range(..end).rev(){
            if limit<=offset{break;}
            if self.images.contains_key(&id){return Err(Error::Invalid);}
            let ticket=self.retired_images.iter().find_map(|(ticket,image)|
                (image.placement==Some((pool,base,limit-base))).then_some(*ticket)).ok_or(Error::Backend)?;
            last=Some(last.map_or(ticket,|old:u64|old.max(ticket)));
        }
        if let Some(ticket)=last{self.wait_through(ticket)?;}
        let heap=self.image_heaps.get(&pool).filter(|p|p.open).ok_or(Error::Backend)?;
        if placement_conflicts(&heap.ranges,offset,end){return Err(Error::Backend);}
        Ok(())
    }
    fn image_create_dim_with_depth_transfer(&mut self,width:u32,height:u32,depth:u32,dimension:ImageDimension,dxgi:u32,flags:Option<u32>,place:Option<(u64,u64)>,small:bool,samples:u32,msaa_alignment:u64,depth_transfer:bool)->Result<u64>{
        let volume=dimension==Volume;
        let (info,texel)=self.image_spec_dim_with_depth_transfer(width,height,depth,dimension,dxgi,flags,false,samples,depth_transfer)?;
        let packed_storage=dxgi==86&&info.format==vk::Format::R16_UINT;
        let format=if packed_storage{vk::Format::A1R5G5B5_UNORM_PACK16}else{info.format};
        let block=crate::retail_format::block_width(format);
        let logical=(0..dimension.mips()).map(|m|u64::from((width>>m).max(1).div_ceil(block))*u64::from((if dimension.is_mip_plane(){(height>>m).max(1)}else{height}).div_ceil(block))*u64::from(depth)*texel*u64::from(samples)).sum::<u64>();
        if logical>self.resource_limit{return Err(Error::Limit);}
        self.admit_image_slots(if place.is_none(){logical}else{0})?;
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let d=self.device.clone();
        let handle=self.create_image_checked(&info)?;
        let mut memory=vk::DeviceMemory::null();let mut owns_memory=false;
        let result=(||->Result<(vk::ImageView,u64,usize,Option<(u64,u64,u64)>)>{
            let (req,dedicated)=self.image_requirements_native(handle);
            let small_extent=if samples!=1{Some(Self::msaa_extent(req,logical,msaa_alignment,dedicated)?)}else if small{
                if dedicated{return Err(Error::Invalid);}
                Some(Self::small_image_extent(req)?)
            }else{None};
            let (allocated,heap,placement,offset)=if let Some((pool,offset))=place{
                let (size,align)=match small_extent{Some(v)=>v,None=>Self::image_extent(req)?};
                let p=self.image_heaps.get(&pool).filter(|p|p.open).ok_or(Error::Invalid)?;
                let end=offset.checked_add(size).ok_or(Error::Invalid)?;
                if dedicated||offset%align!=0||end>p.bytes||req.memory_type_bits&(1<<p.ty)==0{return Err(Error::Invalid);}
                self.await_image_placement(pool,offset,end)?;
                let p=self.image_heaps.get(&pool).filter(|p|p.open).ok_or(Error::Backend)?;
                let (previous,ty,heap,bytes,independent)=(p.memory,p.ty,p.heap,p.bytes,p.independent);
                if independent{
                    // The non-aliasing logical placement is preserved, but
                    // the image is bound at physical offset zero. Only its
                    // actual VkMemoryRequirements extent is committed.
                    if req.size>size{return Err(Error::Backend);}
                    self.admit_allocation(req.size,ty)?;
                    memory=unsafe{d.allocate_memory(&vk::MemoryAllocateInfo::default()
                        .allocation_size(req.size).memory_type_index(ty),None)?};
                    owns_memory=true;
                    (req.size,heap,Some((pool,offset,size)),0)
                }else{
                memory=if previous==vk::DeviceMemory::null(){
                    // First backing or rematerialization of an empty heap.
                    // Allocate privately; publish only after bind and view succeed.
                    self.admit_allocation(bytes,ty)?;
                    let allocated=unsafe{d.allocate_memory(&vk::MemoryAllocateInfo::default()
                        .allocation_size(bytes).memory_type_index(ty),None)?};
                    owns_memory=true;
                    allocated
                }else{previous};
                (0,heap,Some((pool,offset,size)),offset)
                }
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
            let mut view_usage=vk::ImageViewUsageCreateInfo::default().usage(info.usage&!vk::ImageUsageFlags::STORAGE);
            let mut view_info=vk::ImageViewCreateInfo::default().image(handle).view_type(dimension.view_type(depth))
                .format(format).subresource_range(Self::image_range().level_count(dimension.mips()).layer_count(if volume{1}else{depth}).aspect_mask(Self::depth_aspects(format)));
            if packed_storage{view_info=view_info.push_next(&mut view_usage);}
            let view=unsafe{d.create_image_view(&view_info,None)?};
            Ok((view,allocated,heap,placement))
        })();
        let (view,allocated,heap,placement)=match result{Ok(v)=>v,Err(e)=>{unsafe{d.destroy_image(handle,None);if owns_memory{d.free_memory(memory,None);}}return Err(e);}};
        if let Some((pool,offset,size))=placement{
            // Commit the reserved extent only after image binding and view
            // creation succeed. Earlier failures leave the index untouched.
            let p=self.image_heaps.get_mut(&pool).expect("validated image heap retained");
            debug_assert!(!placement_conflicts(&p.ranges,offset,offset+size));
            if p.independent{
                debug_assert!(owns_memory&&allocated>0&&p.memory==vk::DeviceMemory::null());
                self.allocated+=allocated;self.heap_usage[heap]+=allocated;
                println!("CORE IMAGE_RANGE_BACKED id={id} heap={pool} bytes={allocated}");
            }else if p.memory==vk::DeviceMemory::null(){
                debug_assert!(owns_memory);
                p.memory=memory;
                self.allocated+=p.bytes;self.heap_usage[p.heap]+=p.bytes;
                println!("CORE IMAGE_HEAP_MATERIALIZED id={pool} bytes={}",p.bytes);
            }
            p.ranges.insert(offset,(offset+size,id));
            println!("V02M IMAGE_PLACE id={id} heap={pool} offset={offset} bytes={size}");
        }else{self.logical+=logical;self.allocated+=allocated;self.heap_usage[heap]+=allocated;}
        self.images.insert(id,Image{handle,view,retail_views:BTreeMap::new(),memory,width,height,depth,dimension,defined_lines:Default::default(),defined_regions:Default::default(),linear_backing:None,microtile:false,typed_backing:None,packed_storage,logical,samples,format,usage:info.usage,texel,allocated,initialized:false,retail_drawn:false,heap,placement});
        if matches!(flags,Some(2)|Some(10)){println!("V07 DEPTH_NATIVE_CREATE format={dxgi} samples={samples} placed={} id={id}",placement.is_some());}
        else if samples!=1{println!("V07 MSAA_NATIVE_CREATE format={dxgi} samples={samples} placed={} id={id}",placement.is_some());}
        if dimension.is_line(){println!("V07 MVP_1D_NATIVE_CREATE format={dxgi} width={width} layers={depth} mips={} id={id}",dimension.mips());}
        if dimension==Plane&&depth>1{println!("V07 ARRAY_NATIVE_CREATE format={dxgi} layers={depth} id={id}");}
        if volume{println!("V07 XG_VOLUME_NATIVE_CREATE width={width} height={height} depth={depth} format={dxgi} id={id}");}
        if samples==1&&flags==Some(1)&&matches!(dxgi,10|65){println!("V07 NATIVE_COLOR_CREATE format={dxgi} width={width} height={height} placed={} id={id}",placement.is_some());}
        if flags.is_some(){println!("V07 IMAGE_USAGE_CREATE id={id} width={width} height={height} usage=0x{:x}",info.usage.as_raw());}
        self.next=next;Ok(id)
    }
    pub(crate) fn compute_create(&mut self,dir:&std::path::Path,data:&[u8])->Result<u64>{
        if !self.translated||!self.bda{return Err(Error::Invalid);}
        if self.compute_handles.len()>=128{return Err(Error::Limit);}
        if self.compute_library.is_none(){self.compute_library=Some(crate::programs::ComputeLibrary::load(dir).map_err(|e|{eprintln!("V06Q library: {e}");Error::Backend})?);}
        let software=self.cpu_device&&std::env::var_os("WORMHOLE_REQUIRE_CPU").is_some();
        let resolve_start=pipeline_timing(self.pipeline_timings);
        let (identity,package)=self.compute_library.as_mut().ok_or(Error::Backend)?.resolve(data,software).map_err(|e|{eprintln!("V06 compute resolution: {e}");Error::Invalid})?.ok_or(Error::Invalid)?;
        report_pipeline_timing(resolve_start,"compute","resolve");
        if package.inline.is_some()&&(self.arena_capacity.is_none()||std::env::var("WORMHOLE_NATIVE_INLINE_ROOTS").as_deref()!=Ok("1")){return Err(Error::Invalid);}
        if package.inline.is_none()&&std::env::var("WORMHOLE_NATIVE_INLINE_ROOTS").as_deref()==Ok("1"){return Err(Error::Invalid);}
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
    pub(crate) fn retail_compute_create(&mut self,data:&[u8])->Result<u64>{
        if self.retail_compute_handles.len()>=256{return Err(Error::Limit);}
        if self.retail_compute.is_none(){
            let path=std::env::var_os("WORMHOLE_NATIVE_RETAIL_COMPUTE").ok_or(Error::Invalid)?;
            self.retail_compute=Some(crate::retail_compute::Library::load(std::path::Path::new(&path)).map_err(|e|{eprintln!("V07 RETAIL_COMPUTE_PACKAGE_ERROR {e}");Error::Invalid})?);
        }
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let limits=unsafe{self.instance.get_physical_device_properties(self.physical)}.limits;
        let index=self.retail_compute.as_mut().ok_or(Error::Invalid)?.create(&self.device,self.cache,data,&limits)?;
        self.retail_compute_handles.insert(id,index);self.next=next;
        println!("V07 RETAIL_COMPUTE_PSO index={index} id={id}");Ok(id)
    }
    pub(crate) fn image_binding_masks(&self,pipeline:u64)->Result<[u32;2]>{
        let [read,write,uniform]=self.typed_binding_masks(pipeline)?;
        if uniform!=0{return Err(Error::Invalid);}
        Ok([read,write])
    }
    /// Explicit versioned dispatch requirements: the three physical table
    /// masks followed by the low/high words of the inline initialization mask.
    /// No guest value is accepted as evidence that a shader consumes it.
    pub(crate) fn typed_dispatch_profile(&self,pipeline:u64)->Result<[u32;5]>{
        let masks=self.typed_binding_masks(pipeline)?;
        let index=*self.retail_compute_handles.get(&pipeline).ok_or(Error::Invalid)?;
        let plan=self.retail_compute.as_ref().and_then(|lib|lib.dispatch_plan(index)).ok_or(Error::Invalid)?;
        let mut inline=0u32;
        for r in plan.requirements(){
            if let crate::retail_descriptor::Source::RootConstant{root_parameter}=r.source{
                // Current independently admitted profile is one DWORD at
                // parameter 1; its packed constant ordinal is zero.
                if root_parameter!=1||inline!=0{return Err(Error::Invalid);}
                inline=1;
            }
        }
        Ok([masks[0],masks[1],masks[2],inline,0])
    }
    pub(crate) fn typed_binding_masks(&self,pipeline:u64)->Result<[u32;3]>{
        let index=*self.retail_compute_handles.get(&pipeline).ok_or(Error::Invalid)?;
        let plan=self.retail_compute.as_ref().and_then(|lib|lib.dispatch_plan(index)).ok_or(Error::Invalid)?;
        let mut masks=[0;3];
        for r in plan.requirements(){
            if matches!(r.source,crate::retail_descriptor::Source::StaticSampler{..}|crate::retail_descriptor::Source::RootConstant{..}){continue;}
            let crate::retail_descriptor::Source::Table{root_parameter:0,byte_offset}=r.source else{return Err(Error::Invalid)};
            let access=match r.binding.kind{
                crate::retail_descriptor::Kind::SampledImage=>0,
                crate::retail_descriptor::Kind::StorageImage=>1,
                crate::retail_descriptor::Kind::UniformBuffer=>2,
                _=>return Err(Error::Invalid),
            };
            masks[access]|=1u32.checked_shl(byte_offset/32).ok_or(Error::Limit)?;
        }
        Ok(masks)
    }

    pub(crate) fn capture_image_table(&mut self,pipeline:u64,table:&[crate::descriptor::Key])->Result<u64>{
        self.capture_image_table_impl(pipeline,table,None)
    }
    /// The current admitted native inline ABI consumes one DWORD. The wire
    /// reserves a complete root snapshot, but unsupported masks cannot
    /// introduce dummy values or table-backed aliases.
    pub(crate) fn capture_image_table_constants(&mut self,pipeline:u64,table:&[crate::descriptor::Key],
        mask:u64,words:&[u32;64])->Result<u64>{
        use crate::retail_descriptor::Source;
        let profile=self.typed_dispatch_profile(pipeline)?;
        let required=u64::from(profile[3])|(u64::from(profile[4])<<32);
        if !self.bda||required!=1||mask!=required||words[1..].iter().any(|&v|v!=0){return Err(Error::Invalid);}
        let index=*self.retail_compute_handles.get(&pipeline).ok_or(Error::Invalid)?;
        let plan=self.retail_compute.as_ref().and_then(|lib|lib.dispatch_plan(index)).ok_or(Error::Invalid)?;
        if plan.requirements().iter().filter(|r|matches!(r.source,Source::RootConstant{..})).count()!=1{
            return Err(Error::Invalid);
        }
        let masks=self.typed_binding_masks(pipeline)?;
        if table.len()!=(32-(masks[0]|masks[1]|masks[2]).leading_zeros()) as usize{return Err(Error::Invalid);}
        if self.image_batches.len()>=256||self.logical.checked_add(4).is_none_or(|v|v>self.logical_limit)||
            !slots_fit(self.allocation_slots(),1,self.max_count){return Err(Error::Limit);}
        let b=self.allocate_backing(4,false,false)?;
        let ptr=match b.mapping(){Ok(p)=>p,Err(e)=>{unsafe{b.free_owned(&self.device);}return Err(e);}};
        unsafe{std::ptr::copy_nonoverlapping(words[0].to_le_bytes().as_ptr(),ptr,4);}
        // Publish the private backing only after the descriptor snapshot
        // succeeds. No guest buffer handle is issued for this allocation.
        let id=match self.capture_image_table_impl(pipeline,table,Some(&b)){
            Ok(id)=>id,Err(e)=>{unsafe{b.free_owned(&self.device);}return Err(e);},
        };
        self.logical+=b.size;self.allocated+=b.allocated;self.heap_usage[b.heap]+=b.allocated;
        self.inline_constant_buffers.insert(id,b);
        println!("V07 RETAIL_INLINE_CONSTANT_CAPTURED batch={id} words=1");
        Ok(id)
    }
    fn capture_image_table_impl(&mut self,pipeline:u64,table:&[crate::descriptor::Key],inline:Option<&Buffer>)->Result<u64>{
        use crate::{retail_descriptor as rd,retail_vk_descriptor as vd};
        if self.image_batches.len()>=256{return Err(Error::Limit);}
        let index=*self.retail_compute_handles.get(&pipeline).ok_or(Error::Invalid)?;
        let lib=self.retail_compute.as_ref().ok_or(Error::Invalid)?;
        let plan=lib.dispatch_plan(index).ok_or(Error::Invalid)?;
        if plan.requirements().iter().any(|r|matches!(r.source,rd::Source::RootConstant{..}))!=inline.is_some(){
            return Err(Error::Invalid);
        }
        let native=lib.pipeline(index).ok_or(Error::Invalid)?;
        let masks=self.typed_binding_masks(pipeline)?;
        if table.len()!=(32-(masks[0]|masks[1]|masks[2]).leading_zeros()) as usize{return Err(Error::Invalid);}
        let limits=unsafe{self.instance.get_physical_device_properties(self.physical)}.limits;
        let error=|e|match e{vd::Error::Vulkan(v)=>Error::from(v),_=>Error::Invalid};
        let layout=lib.layout(index).ok_or(Error::Invalid)?;
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let linear=plan.requirements().iter().any(|r|match r.source{
            rd::Source::StaticSampler{space,register}=>lib.sampler(index,space,register).is_some_and(|s|s.linear),
            _=>false,
        });
        let mut owners=BTreeMap::new();
        let batch=unsafe{layout.allocate::<dyn Send+Sync>(id,|source|{
            if let rd::Source::RootConstant{..}=source{
                let b=inline?;
                // This buffer belongs exclusively to this batch, and is
                // retained in Store until the batch's final GPU ticket retires.
                return Some(vd::Resolved{view:rd::View::Uniform{resource:rd::Resource{id,generation:1},
                    offset:0,bytes:4,resource_bytes:4},native:vd::NativeView::Uniform{buffer:b.handle,base:0,buffer_bytes:4},
                    pin:std::sync::Arc::new(())});
            }
            if let rd::Source::StaticSampler{space,register}=source{
                let pin=lib.sampler(index,space,register)?;
                // Pipeline identity + register namespace, never a guest address.
                let resource=rd::Resource{id:pipeline,generation:1+u64::from(space)*1024+u64::from(register)};
                return Some(vd::Resolved{view:rd::View::Sampler{resource},native:vd::NativeView::Sampler(pin.handle),pin});
            }
            let rd::Source::Table{byte_offset,..}=source else{return None};
            let slot=byte_offset/32;
            let write=(masks[1]>>slot)&1!=0;
            let key=table.get(slot as usize)?;
            if (masks[2]>>slot)&1!=0{
                // Canonical native CBV record, not an Xbox physical address.
                // Only live placed buffers with real uniform-buffer usage.
                if !self.bda||key[6]!=0x57484342||key[7]!=0{return None;}
                let wide=|i:usize|u64::from(key[i])|(u64::from(key[i+1])<<32);
                let (buffer_id,offset,bytes)=(wide(0),wide(2),wide(4));
                if offset%256!=0||bytes==0||bytes%256!=0||bytes>65536{return None;}
                let p=self.placed.get(&buffer_id)?;
                let b=self.live.get(&p.heap)?;
                let base=b.offset.checked_add(p.offset)?;
                let buffer_bytes=if b.arena_slot.is_some(){self.arena.as_ref()?.backing.size}else{b.size};
                return Some(vd::Resolved{view:rd::View::Uniform{resource:rd::Resource{id:buffer_id,generation:1},
                    offset,bytes,resource_bytes:p.size},native:vd::NativeView::Uniform{buffer:b.handle,base,buffer_bytes},pin:p.pin.clone()});
            }
            if self.sparse_images.contains_key(&u64::from(key[0])){
                if write{return None;}
                let view=self.resolve_sparse_sampled_view(key)?;
                let resource=view.view.resource().id;
                if owners.insert(resource,false).is_some_and(|prior|prior){return None;}
                if linear{
                    let rd::View::Image{format,..}=view.view else{return None};
                    let features=self.instance.get_physical_device_format_properties(self.physical,vk::Format::from_raw(format as i32));
                    if !features.optimal_tiling_features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR){return None;}
                }
                return Some(vd::Resolved{view:view.view,native:view.native,pin:view.pin});
            }
            let view=self.resolve_descriptor_view(key,if write{2}else{1})?;
            let resource=view.view.resource().id;
            let image=self.images.get(&resource)?;
            // No sampling through an integer view or an unverified alias.
            if !matches!(image.format,vk::Format::R32_SFLOAT|vk::Format::R32G32B32A32_SFLOAT|vk::Format::R8G8B8A8_UNORM|vk::Format::R8G8B8A8_SRGB)
                ||owners.insert(resource,write).is_some_and(|prior|prior||write){return None;}
            if !write&&linear{
                let rd::View::Image{format,..}=view.view else{return None};
                let features=self.instance.get_physical_device_format_properties(self.physical,vk::Format::from_raw(format as i32));
                if !features.optimal_tiling_features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR){return None;}
            }
            Some(vd::Resolved{view:view.view,native:view.native,pin:view.pin})
        })}.map_err(error)?;
        self.image_batches.insert(id,std::sync::Arc::new(ImageBatch{batch,native,pipeline,group_limit:limits.max_compute_work_group_count,logical_addressing:lib.logical_addressing(index),last_use:std::sync::atomic::AtomicU64::new(0)}));
        self.next=next;Ok(id)
    }
    pub(crate) fn release_image_table(&mut self,id:u64)->Result<()>{
        let last=self.image_batches.get(&id).ok_or(Error::Invalid)?.last_use.load(std::sync::atomic::Ordering::Relaxed);
        if last>self.progress.completed.unwrap_or(0){self.wait_ticket(last)?;}
        self.image_batches.remove(&id).ok_or(Error::Invalid)?;
        if let Some(b)=self.inline_constant_buffers.remove(&id){
            self.logical-=b.size;self.release_physical_buffer(b);
        }
        Ok(())
    }
    pub(crate) fn compute_destroy(&mut self,id:u64)->Result<()>{
        if self.image_batches.values().any(|b|b.pipeline==id){return Err(Error::Invalid);}
        if self.retail_compute_handles.remove(&id).is_some(){return Ok(());}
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
        if items.len()>64||base.checked_add(items.len()).filter(|&n|n<=crate::gpu::COMPUTE_ROOT_SLOTS as usize).is_none(){return Err(Error::Invalid);}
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
        if self.graphics_handles.len()+self.retail_handles.len()>=128{return Err(Error::Limit);}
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
    // Distinct handles cannot enter the fixture draw path or its push-constant ABI.
    pub(crate) fn retail_graphics_create(&mut self,data:&[u8],key:crate::gpu::RetailRasterKey)->Result<u64>{
        self.retail_graphics_create_input(data,key,None)
    }
    pub(crate) fn retail_graphics_create_input(&mut self,data:&[u8],key:crate::gpu::RetailRasterKey,input:Option<crate::vertex_input::Spec>)->Result<u64>{
        self.retail_graphics_create_request(data,key,input.map(crate::vertex_input::InputRequest::Explicit),None,vec![])
    }
    pub(crate) fn retail_graphics_create_named(&mut self,data:&[u8],key:crate::gpu::RetailRasterKey,input:crate::vertex_input::NamedSpec)->Result<u64>{
        self.retail_graphics_create_request(data,key,Some(crate::vertex_input::InputRequest::Named(input)),None,vec![])
    }
    pub(crate) fn retail_graphics_create_depth(&mut self,data:&[u8],key:crate::gpu::RetailRasterKey,input:Option<crate::vertex_input::NamedSpec>,depth:crate::graphics_state::DepthStencil)->Result<u64>{
        self.retail_graphics_create_request(data,key,input.map(crate::vertex_input::InputRequest::Named),Some(depth),vec![])
    }
    pub(crate) fn retail_graphics_create_mrt(&mut self,data:&[u8],key:crate::gpu::RetailRasterKey,input:Option<crate::vertex_input::NamedSpec>,depth:Option<crate::graphics_state::DepthStencil>,extra:Vec<crate::gpu::RetailRasterKey>)->Result<u64>{
        if extra.is_empty()||extra.len()>7||extra.iter().any(|k|k.depth_stencil!=0||k.formats().is_err()){return Err(Error::Invalid);}
        self.retail_graphics_create_request(data,key,input.map(crate::vertex_input::InputRequest::Named),depth,extra)
    }
    pub(crate) fn retail_graphics_create_profile(&mut self,data:&[u8],key:crate::gpu::RetailRasterKey,input:Option<crate::vertex_input::NamedSpec>,depth:Option<crate::graphics_state::DepthStencil>,extra:Vec<crate::gpu::RetailRasterKey>,profile:crate::graphics_state::RasterProfile)->Result<u64>{
        if extra.len()>7||extra.iter().any(|k|k.depth_stencil!=0||k.formats().is_err()){return Err(Error::Invalid);}
        self.retail_graphics_create_request_profile(data,key,input.map(crate::vertex_input::InputRequest::Named),depth,extra,profile)
    }
    fn retail_graphics_create_request(&mut self,data:&[u8],key:crate::gpu::RetailRasterKey,input:Option<crate::vertex_input::InputRequest>,depth_state:Option<crate::graphics_state::DepthStencil>,extra_colors:Vec<crate::gpu::RetailRasterKey>)->Result<u64>{
        self.retail_graphics_create_request_profile(data,key,input,depth_state,extra_colors,Default::default())
    }
    fn retail_graphics_create_request_profile(&mut self,data:&[u8],key:crate::gpu::RetailRasterKey,input:Option<crate::vertex_input::InputRequest>,depth_state:Option<crate::graphics_state::DepthStencil>,extra_colors:Vec<crate::gpu::RetailRasterKey>,profile:crate::graphics_state::RasterProfile)->Result<u64>{
        if !self.graphics || key.formats().is_err(){return Err(Error::Invalid);}
        let color=key.color;let depth_stencil=key.depth_stencil;
        if self.graphics_handles.len()+self.retail_handles.len()>=128{return Err(Error::Limit);}
        let parts=crate::programs::request(data).map_err(|_|Error::Invalid)?;
        let matches=|p:&crate::programs::Package| p.root.as_slice()==parts[0] && p.vs_code.as_slice()==parts[1] && p.ps_code.as_slice()==parts[2];
        let normalize=|p:&crate::programs::Package|input.as_ref().map(|spec|spec.resolve(&p.semantics)).transpose()
            .map_err(|why|{eprintln!("P1 INPUT_SEMANTIC_REJECT {why}");Error::Invalid});
        let id=self.next;let next_id=id.checked_add(1).ok_or(Error::Limit)?;
        let existing=self.retail_rasters.iter().find(|(_, (p,_))|matches(p)).map(|(_, (p,_))|p);
        // Resolve against an admitted package first. The ordinary cache-hit
        // path never clones shader blobs or invokes the compiler again.
        let normalized=if let Some(p)=existing{normalize(p)?}else{None};
        let family=if let Some(index)=self.retail_rasters.iter().find_map(|(&i,(p,r))|
            (existing.is_some()&&matches(p)&&r.input_spec==normalized&&r.depth_state==depth_state&&r.extra_colors==extra_colors&&r.profile==profile).then_some(i)){
            index
        }else{
            // A library is a translation cache, not a bypass for shader
            // validation. Never select by length or approximate identity.
            // Exact cache hits retain the old behavior. On an exact miss,
            // a configured host compiler can produce a new pair; its result
            // must pass the same root, interface and native driver gates.
            // Preserve the explicitly configured qualified package when
            // adding a broader candidate library. An exact identity match
            // is preferred to an unqualified alternate translation.
            let baseline=if existing.is_none(){
                crate::programs::configured_retail_baseline(parts)
                    .map_err(|why|{eprintln!("V07 RETAIL_PACKAGE_ERROR {why}");Error::Invalid})?
            }else{None};
            // The observer can explicitly prefer its physically replayed
            // library. Keep an existing live family immutable and preserve
            // the old baseline for identities absent from that library.
            // Otherwise a legacy WHPSO1 baseline can shadow a newly
            // qualified WHPSO2 named-input package for the exact same pair.
            let prefer=std::env::var("WORMHOLE_NATIVE_RETAIL_PSO_PREFER_LIBRARY").as_deref()==Ok("1");
            let cached=if let Some(package)=existing{Some(package.clone())}
            else if baseline.is_some()&&!prefer{baseline}
            else{
                let library=if let Some(dir)=std::env::var_os("WORMHOLE_NATIVE_RETAIL_PSO_LIBRARY"){
                    let dir=std::path::Path::new(&dir);
                    if !dir.is_absolute()||!dir.is_dir(){return Err(Error::Invalid);}
                    if self.retail_library.is_none(){
                        self.retail_library=Some(crate::programs::Library::load(dir)
                            .map_err(|why|{eprintln!("V07 RETAIL_LIBRARY_ERROR {why}");Error::Invalid})?);
                    }
                    self.retail_library.as_ref().ok_or(Error::Backend)?
                        .resolve_parts(parts[0],parts[1],parts[2]).map(|(_,p)|p.clone())
                }else{None};
                if prefer&&library.is_some()&&baseline.is_some(){
                    println!("V07 RETAIL_QUALIFIED_LIBRARY_SELECTED");
                }
                library.or(baseline)
            };
            let (package,jit)=match cached{
                Some(p)=>(p,false),
                None=>{
                    let p=crate::programs::compile_runtime_graphics(data)
                        .map_err(|why|{eprintln!("G07 GRAPHICS_JIT_REJECT {why}");Error::Invalid})?
                        .ok_or_else(||{
                            if std::env::var_os("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS").is_some(){
                                eprintln!("V07 RETAIL_GRAPHICS_REJECT reason=exact_package_miss_no_jit color={color} dsv={depth_stencil}");
                            }
                            Error::Invalid
                        })?;
                    (p,true)
                }
            };
            if !matches(&package){return Err(Error::Invalid);}
            // Raw translator argument payloads require the existing split
            // bindless layout, not the ordinary root-buffer pipeline layout.
            // This is a guest PSO contract rejection, not a fatal transport
            // or device failure. Never hand a push-constant shader to an
            // incompatible Vulkan layout or report a dummy executable PSO.
            for (words,model) in [(&package.vs,0),(&package.ps,4)]{
                let inventory=crate::shader_reflection::reflect_graphics(words,model)
                    .map_err(|why|{eprintln!("V07 RETAIL_SHADER_INTERFACE_REJECT {why}");Error::Invalid})?;
                if inventory.push_constants{
                    eprintln!("V07 RETAIL_GRAPHICS_REJECT reason=split_argument_abi_required");
                    return Err(Error::Invalid);
                }
            }
            let input=normalize(&package)?;
            let bytes=package.retained_bytes();
            self.reserve_raster_family(bytes)?;
            let index=self.retail_next_family;
            let next=index.checked_add(1).ok_or(Error::Limit)?;
            let raster=crate::gpu::RetailRaster::new_profile(&self.instance,self.physical,&self.device,self.cache,&package.root,&package.vs,&package.ps,&[key],input,depth_state,extra_colors,profile)
                .map_err(|why|{eprintln!("V07 RETAIL_RUNTIME_PIPELINE_ERROR {why}");Error::Backend})?;
            self.retail_rasters.insert(index,(package,raster));
            self.retail_next_family=next;self.retail_bytes+=bytes;
            if jit{println!("G07 GRAPHICS_JIT_ADMITTED family={index}");}
            println!("V07 RETAIL_RASTER_FAMILY_CREATED family={index}");
            index
        };
        let (package,raster)=self.retail_rasters.get_mut(&family).ok_or(Error::Backend)?;
        raster.ensure_variant(&self.instance,self.physical,self.cache,&package.vs,&package.ps,key)
            .map_err(|why|{eprintln!("V07 RETAIL_VARIANT_ERROR {why}");Error::Invalid})?;
        self.next=next_id;
        self.retail_handles.insert(id,(family,key));
        self.retail_idle.retain(|&i|i!=family);
        println!("V07 RETAIL_RUNTIME_PSO color={color} dsv={depth_stencil} id={id} family={family}");
        Ok(id)
    }
    /// A finite immutable plan for guest descriptor snapshots. Return only
    /// reflected table slots, not the declared (possibly unbounded) spans.
    pub(crate) fn graphics_table_plan(&self,pipeline:u64)->Result<Vec<[u32;4]>>{
        use crate::rootsig::{BindingLocation,DescriptorKind};
        let (family,_)=self.retail_handles.get(&pipeline).ok_or(Error::Invalid)?;
        let (_,raster)=self.retail_rasters.get(family).ok_or(Error::Invalid)?;
        let mut rows=BTreeMap::<(usize,u32),(u32,u32)>::new();
        for b in raster.root_bindings(){
            if let BindingLocation::Table{parameter,descriptor,flags}=b.source{
                if flags&!1!=0{return Err(Error::Invalid);}
                let kind=match b.kind{DescriptorKind::ConstantBuffer=>0,DescriptorKind::ReadBuffer=>1,DescriptorKind::SampledImage=>2,DescriptorKind::Sampler=>3,DescriptorKind::WriteBuffer=>4,DescriptorKind::StorageImage=>5};
                // RPC 111: preserve the four-DWORD record and reserve the
                // high kind bit for execution-time descriptor snapshots.
                let kind=kind|((flags&1)<<31);
                let row=rows.entry((parameter,descriptor)).or_insert((kind,0));
                if row.0!=kind{return Err(Error::Invalid);}row.1|=b.stages;
            }else if let BindingLocation::Constants{parameter,words}=b.source{
                if b.kind!=DescriptorKind::ConstantBuffer||!(1..=64).contains(&words){return Err(Error::Invalid);}
                for word in 0..words{
                    let row=rows.entry((parameter,word)).or_insert((6,0));
                    if row.0!=6{return Err(Error::Invalid);}row.1|=b.stages;
                }
            }
        }
        if rows.len()>128{return Err(Error::Limit);}
        Ok(rows.into_iter().map(|((p,d),(k,s))|[p as u32,d,k,s]).collect())
    }
    /// Specialize a live input pipeline for the actual bound vertex strides.
    /// The exact source package, render state and semantics remain immutable.
    /// An independent handle owns the selected family; no mutable PSO state.
    pub(crate) fn retail_input_specialize(&mut self,template:u64,data:&[u8])->Result<u64>{
        let (family,key)=*self.retail_handles.get(&template).ok_or(Error::Invalid)?;
        let (package,raster)=self.retail_rasters.get(&family).ok_or(Error::Invalid)?;
        let spec=raster.input_spec.as_ref().ok_or(Error::Invalid)?.specialize(data).map_err(|_|Error::Invalid)?;
        // Validate guest state before creating a native family; invalid
        // layouts are nonfatal input errors, not driver/session failures.
        let props=unsafe{self.instance.get_physical_device_properties(self.physical)};
        crate::vertex_input::Layout::from_spec(&spec,&props.limits,|format|
            unsafe{self.instance.get_physical_device_format_properties(self.physical,format)}.buffer_features.contains(vk::FormatFeatureFlags::VERTEX_BUFFER))
            .map_err(|_|Error::Invalid)?;
        let mut request=Vec::new();
        let parts=[&package.root,&package.vs_code,&package.ps_code];
        let size=12+parts.iter().map(|p|p.len()).sum::<usize>();
        request.try_reserve_exact(size).map_err(|_|Error::Limit)?;
        for p in parts{request.extend((p.len() as u32).to_le_bytes());}
        for p in parts{request.extend(p);}
        let depth_state=raster.depth_state;
        let extra_colors=raster.extra_colors.clone();
        let profile=raster.profile;
        self.retail_graphics_create_request_profile(&request,key,Some(crate::vertex_input::InputRequest::Explicit(spec)),depth_state,extra_colors,profile)
    }
    /// Resolve guest logical extent separately from native backing extent.
    /// Placed buffers may share one VkBuffer (including an arena offset).
    fn input_extent(&self,id:u64)->Result<(u64,u64)>{
        if let Some(p)=self.placed.get(&id){
            let heap=self.live.get(&p.heap).ok_or(Error::Backend)?;
            let physical=if heap.arena_slot.is_some(){self.arena.as_ref().ok_or(Error::Backend)?.backing.size}else{heap.size};
            return Ok((p.size,physical));
        }
        if let Some(b)=self.sparse.get(&id){return Ok((b.size,b.size));}
        let b=self.range(id,0,1)?;
        if b.arena_slot.is_some()||b.offset!=0{return Err(Error::Invalid);}
        Ok((b.size,b.size))
    }
    /// Read only the selected index interval. Vulkan buffer copies require
    /// four-byte alignment in the existing transfer profile; round outward
    /// within the resource, not the guest view, then discard padding.
    fn input_indices(&mut self,resource:u64,offset:u64,bytes:u64)->Result<Vec<u8>>{
        let (size,_)=self.input_extent(resource)?;
        self.transfer_range(resource,offset,bytes)?;
        if self.direct_host_buffer(resource){return self.read(resource,offset,bytes as usize);}
        let start=offset&!3;
        let end=offset.checked_add(bytes).and_then(|n|n.checked_add(3)).ok_or(Error::Invalid)?&!3;
        if end>size||end<=start||end-start>4*1048576+4{return Err(Error::Invalid);}
        // Temporary coherent staging follows normal budget and retirement
        // rules; no persistent mirror of the entire device-local resource.
        let staging=self.create(end-start)?;
        let result=(||->Result<Vec<u8>>{
            self.copy(resource,start,staging,0,end-start)?;
            self.read(staging,offset-start,bytes as usize)
        })();
        let cleanup=self.destroy(staging);
        match (result,cleanup){(Ok(data),Ok(()))=>Ok(data),(Err(e),_)|(_,Err(e))=>Err(e)}
    }
    /// Synchronous normalized draw. A validated translated input layout is
    /// part of the family identity. Index bytes are inspected after draining,
    /// so same-batch GPU-generated indices cannot bypass bounds checks.
    pub(crate) fn retail_input_draw(&mut self,request:&crate::vertex_input::DrawRequest)->Result<()>{
        self.retail_input_draw_depth(request,None)
    }
    pub(crate) fn retail_input_draw_depth(&mut self,request:&crate::vertex_input::DrawRequest,depth:Option<(u64,u32)>)->Result<()>{
        self.retail_input_draw_mrt(request,depth,&[])
    }
    pub(crate) fn retail_input_draw_mrt(&mut self,request:&crate::vertex_input::DrawRequest,depth:Option<(u64,u32)>,extra:&[u64])->Result<()>{
        self.retail_draw_dynamic(request,depth,extra,None)
    }
    pub(crate) fn retail_draw_dynamic(&mut self,request:&crate::vertex_input::DrawRequest,depth:Option<(u64,u32)>,extra:&[u64],dynamic:Option<crate::graphics_state::DrawState>)->Result<()>{
        self.retail_draw_tables(request,depth,extra,dynamic,&[])
    }
    // Table rows name the root parameter and logical descriptor offset,
    // never a Vulkan set or raw GPU address. Exact coverage is mandatory.
    pub(crate) fn retail_draw_tables(&mut self,request:&crate::vertex_input::DrawRequest,depth:Option<(u64,u32)>,extra:&[u64],dynamic:Option<crate::graphics_state::DrawState>,table:&[[u64;5]])->Result<()>{
        use crate::rootsig::{BindingLocation,DescriptorKind};
        if table.len()>128{return Err(Error::Invalid);}
        let (family,_)=*self.retail_handles.get(&request.pipeline).ok_or(Error::Invalid)?;
        let (_,raster)=self.retail_rasters.get(&family).ok_or(Error::Invalid)?;
        let mut sparse=BTreeSet::new();
        for b in raster.root_bindings(){
            if b.kind!=DescriptorKind::SampledImage{continue;}
            if let BindingLocation::Table{parameter,descriptor,..}=b.source{
                for &[p,d,id,first,count] in table{
                    if p==parameter as u64&&d==u64::from(descriptor)&&self.sparse_images.contains_key(&id){
                        sparse.insert((id,self.sparse_graphics_range(id,first,count)?,false));
                    }
                }
            }
        }
        if sparse.is_empty(){return self.retail_draw_tables_resident(request,depth,extra,dynamic,table);}
        let sparse=sparse.into_iter().collect::<Vec<_>>();
        self.with_sparse_sampled_views(&sparse,|s,_|s.retail_draw_tables_resident(request,depth,extra,dynamic,table))
    }
    fn retail_draw_tables_resident(&mut self,request:&crate::vertex_input::DrawRequest,depth:Option<(u64,u32)>,extra:&[u64],dynamic:Option<crate::graphics_state::DrawState>,table:&[[u64;5]])->Result<()>{
        use crate::rootsig::BindingLocation;
        use crate::retail_vk_descriptor::GraphicsView;
        let (family,_)=*self.retail_handles.get(&request.pipeline).ok_or(Error::Invalid)?;
        let (_,raster)=self.retail_rasters.get(&family).ok_or(Error::Invalid)?;
        let mut required=BTreeMap::new();
        for b in raster.root_bindings(){
            if let BindingLocation::Constants{parameter,words}=b.source{
                if required.insert(parameter,words).is_some_and(|old|old!=words){return Err(Error::Invalid);}
            }
        }
        if required.is_empty(){return self.retail_draw_tables_impl(request,depth,extra,dynamic,table,&BTreeMap::new());}
        if table.len()>128{return Err(Error::Invalid);}
        // A constant row encodes (parameter, word, raw DWORD, zero, zero).
        // Separate it before resolving resource IDs. Exact word coverage is
        // mandatory and missing words never become a fabricated zero.
        let mut words=BTreeMap::new();let mut resource_rows=Vec::new();
        for &row in table{
            let parameter=usize::try_from(row[0]).map_err(|_|Error::Invalid)?;
            if let Some(&extent)=required.get(&parameter){
                let word=u32::try_from(row[1]).map_err(|_|Error::Invalid)?;
                let value=u32::try_from(row[2]).map_err(|_|Error::Invalid)?;
                if word>=extent||row[3]!=0||row[4]!=0||words.insert((parameter,word),value).is_some(){return Err(Error::Invalid);}
            }else{resource_rows.push(row);}
        }
        if words.len()!=required.values().map(|&n|n as usize).sum::<usize>(){return Err(Error::Invalid);}
        let limits=unsafe{self.instance.get_physical_device_properties(self.physical)}.limits;
        let align=limits.min_uniform_buffer_offset_alignment.max(4);
        if !align.is_power_of_two(){return Err(Error::Backend);}
        let mut ranges=BTreeMap::new();let mut total=0u64;
        for (&parameter,&extent) in &required{
            let offset=total.checked_add(align-1).ok_or(Error::Limit)?&!(align-1);
            let bytes=u64::from(extent)*4;
            if bytes==0||bytes>u64::from(limits.max_uniform_buffer_range){return Err(Error::Invalid);}
            total=offset.checked_add(bytes).ok_or(Error::Limit)?;
            ranges.insert(parameter,(offset,bytes));
        }
        // A single host-coherent backing holds all constant blocks, aligned
        // independently. Use the existing allocation budget and lifetime
        // tracking; no unaccounted per-parameter Vulkan allocations.
        self.drain()?;
        let id=self.create(total)?;
        let result=(||->Result<()>{
            let mut data=vec![0u8;usize::try_from(total).map_err(|_|Error::Limit)?];
            for ((parameter,word),value) in words{
                let at=(ranges[&parameter].0+u64::from(word)*4) as usize;
                data[at..at+4].copy_from_slice(&value.to_le_bytes());
            }
            self.write(id,0,&data)?;
            let buffer=self.live.get(&id).ok_or(Error::Backend)?.handle;
            let views=ranges.into_iter().map(|(parameter,(offset,bytes))|
                (parameter,GraphicsView::Buffer{buffer,offset,bytes,buffer_bytes:total,usage:vk::BufferUsageFlags::UNIFORM_BUFFER})).collect();
            self.retail_draw_tables_impl(request,depth,extra,dynamic,&resource_rows,&views)
        })();
        // On failed timeline retirement, leave the backing owned by Store;
        // never destroy memory that might still be referenced by the GPU.
        self.drain()?;
        self.destroy(id)?;
        result
    }
    fn retail_draw_tables_impl(&mut self,request:&crate::vertex_input::DrawRequest,depth:Option<(u64,u32)>,extra:&[u64],dynamic:Option<crate::graphics_state::DrawState>,table:&[[u64;5]],constant_views:&BTreeMap<usize,crate::retail_vk_descriptor::GraphicsView>)->Result<()>{

        use crate::vertex_input::{View,Draw,index_bounds};
        use crate::rootsig::{Binding,BindingLocation,DescriptorKind};
        use crate::retail_vk_descriptor::GraphicsView;
        if !self.graphics||!self.bda||request.count==0||request.instances==0||
            u64::from(request.count)*u64::from(request.instances)>1048576{return Err(Error::Invalid);}
        self.drain()?;
        let (family,key)=*self.retail_handles.get(&request.pipeline).ok_or(Error::Invalid)?;
        let (_,candidate)=self.retail_rasters.get(&family).ok_or(Error::Invalid)?;
        // A vertex shader can generate its inputs from VertexIndex without
        // fetching any attributes. Indexed draws still bind and validate
        // their actual index resource. Keep the legacy non-profile gate.
        if candidate.input_layout.is_none()&&(!request.vertices.is_empty()||(depth.is_none()&&extra.is_empty()&&dynamic.is_none())){return Err(Error::Invalid);}
        if candidate.depth_state.is_some()!=depth.is_some()||candidate.extra_colors.len()!=extra.len(){return Err(Error::Invalid);}
        // Resolve selected indices before borrowing the pipeline or image:
        // staging can submit and retire a transfer on this same Store.
        let mut draw=Draw{first_vertex:request.first,vertices:request.count,first_instance:request.first_instance,instances:request.instances};
        let index=if let Some(v)=request.index{
            let (width,ty)=match v.dxgi{42=>(4u64,vk::IndexType::UINT32),57=>(2u64,vk::IndexType::UINT16),_=>return Err(Error::Invalid)};
            let (size,_)=self.input_extent(v.resource)?;
            if v.offset%width!=0||v.bytes%width!=0||v.offset.checked_add(v.bytes).is_none_or(|end|end>size){return Err(Error::Invalid);}
            let start=u64::from(request.first)*width;
            let bytes=u64::from(request.count)*width;
            if start.checked_add(bytes).is_none_or(|end|end>v.bytes){return Err(Error::Invalid);}
            let data=self.input_indices(v.resource,v.offset+start,bytes)?;
            let (min,max)=index_bounds(&data,v.dxgi,request.base_vertex).map_err(|_|Error::Invalid)?;
            draw.first_vertex=min;draw.vertices=max.checked_sub(min).and_then(|n|n.checked_add(1)).ok_or(Error::Invalid)?;
            // Bound view can contain unmapped pages outside the selected
            // index span. Require only the actual fetch to be resident.
            let (buffer,selected)=self.transfer_range(v.resource,v.offset+start,bytes)?;
            let offset=selected.checked_sub(start).ok_or(Error::Invalid)?;
            if offset%width!=0{return Err(Error::Invalid);}
            Some((buffer,offset,ty,request.base_vertex))
        }else{
            if request.base_vertex!=0{return Err(Error::Invalid);}None
        };
        let (package,raster)=self.retail_rasters.get(&family).ok_or(Error::Invalid)?;
        let layout=raster.input_layout.as_ref();
        let img=self.images.get(&request.image).ok_or(Error::Invalid)?;
        if img.dimension!=Plane||img.depth!=1||img.samples!=raster.profile.samples()||(key.depth_stencil!=0)!=depth.is_some()||
            key.formats().map_err(|_|Error::Invalid)?.0!=img.format||
            !img.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT){return Err(Error::Invalid);}
        // Render target identity is immutable during submission. Require a
        // distinct native image for every slot and the same render extent.
        let mut color_ids=std::collections::BTreeSet::from([request.image]);
        let mut colors=vec![(img.handle,img.view,img.initialized)];
        for (&id,key) in extra.iter().zip(&raster.extra_colors){
            let t=self.images.get(&id).ok_or(Error::Invalid)?;
            if !color_ids.insert(id)||t.handle==img.handle||colors.iter().any(|(image,_,_)|*image==t.handle)||
                t.dimension!=Plane||t.depth!=1||t.samples!=img.samples||t.width!=img.width||t.height!=img.height||
                key.formats().map_err(|_|Error::Invalid)?.0!=t.format||
                !t.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT){return Err(Error::Invalid);}
            colors.push((t.handle,t.view,t.initialized));
        }
        let mut views=Vec::new();let mut buffers=Vec::new();
        for v in &request.vertices{
            let (size,_)=self.input_extent(v.resource)?;
            views.push(View{slot:v.slot,offset:v.offset,bytes:v.bytes,buffer_bytes:size});
        }
        let ranges=if let Some(layout)=layout{layout.ranges(&views,draw).map_err(|_|Error::Invalid)?}
            else if views.is_empty(){BTreeMap::new()}else{return Err(Error::Invalid);};
        let mut accesses=Vec::new();
        for v in &request.vertices{
            let Some(&(begin,end))=ranges.get(&v.slot) else{continue;};
            if !self.physical_accesses(v.resource,begin,end-begin,false,&mut accesses)?{return Err(Error::Limit);}
            let (buffer,selected)=self.transfer_range(v.resource,begin,end-begin)?;
            let offset=selected.checked_sub(begin-v.offset).ok_or(Error::Invalid)?;
            // Resource bases are 64 KiB aligned for placed/sparse resources.
            buffers.push((v.slot,buffer,offset));
        }
        // Track the actual backing spans of all input and descriptor reads.
        // A writable descriptor may not alias another draw access in this
        // conservative profile, even through different placed resource IDs.
        if let Some(v)=request.index{
            // Preserve sparse input semantics: only selected index bytes
            // need to be resident, not the unused parts of the view.
            let width=if v.dxgi==42{4u64}else{2u64};
            let start=v.offset.checked_add(u64::from(request.first)*width).ok_or(Error::Invalid)?;
            if !self.physical_accesses(v.resource,start,u64::from(request.count)*width,false,&mut accesses)?{return Err(Error::Limit);}
        }
        let signature=crate::containers::root_signature(&package.root).map_err(|_|Error::Invalid)?;
        let mut roots=BTreeMap::new();
        if request.roots.len()>32||table.len()>128{return Err(Error::Invalid);}
        for &(parameter,resource,start) in &request.roots{
            let p=signature.parameters.get(parameter).ok_or(Error::Invalid)?;
            let Binding::Address{kind,flags:0,..}=p.binding else{return Err(Error::Invalid);};
            if !matches!(kind,2|3|4)||start%(if kind==2{256}else{4})!=0{return Err(Error::Invalid);}
            // Sparse allocations currently have only transfer/input usage,
            // not descriptor usage. Keep them out of root descriptors.
            if self.sparse.contains_key(&resource){return Err(Error::Invalid);}
            let (size,physical_size)=self.input_extent(resource)?;
            let remaining=size.checked_sub(start).filter(|n|*n>0).ok_or(Error::Invalid)?;
            let bytes=if kind==2{remaining.min(65536)}else{remaining};
            if kind!=2&&bytes%4!=0{return Err(Error::Invalid);}
            let mut spans=Vec::new();
            if !self.physical_accesses(resource,start,bytes,kind==4,&mut spans)?{return Err(Error::Limit);}
            // Apply the same physical alias rules to root UAVs as table
            // UAVs. Order is irrelevant: a read after a write is rejected
            // just as a write after a read is.
            if spans.iter().any(|a|accesses.iter().any(|b|a.backing==b.backing&&a.start<b.end&&b.start<a.end&&(a.write||b.write))){
                return Err(Error::Invalid);
            }
            accesses.extend(spans);
            let (buffer,offset)=self.transfer_range(resource,start,bytes)?;
            let usage=if kind==2{vk::BufferUsageFlags::UNIFORM_BUFFER}else{vk::BufferUsageFlags::STORAGE_BUFFER};
            if roots.insert(parameter,GraphicsView::Buffer{buffer,offset,bytes,buffer_bytes:physical_size,usage}).is_some(){return Err(Error::Invalid);}
        }
        let required_roots:std::collections::BTreeSet<_>=raster.root_bindings().iter().filter_map(|b|match b.source{
            BindingLocation::Address{parameter,..}=>Some(parameter),_=>None,
        }).collect();
        if required_roots.len()!=roots.len()||required_roots.iter().any(|i|!roots.contains_key(i)){return Err(Error::Invalid);}
        let mut table_rows=BTreeMap::new();
        for &[parameter,descriptor,id,offset,bytes] in table{
            let parameter=usize::try_from(parameter).map_err(|_|Error::Invalid)?;
            let descriptor=u32::try_from(descriptor).map_err(|_|Error::Invalid)?;
            if table_rows.insert((parameter,descriptor),(id,offset,bytes)).is_some(){return Err(Error::Invalid);}
        }
        let limits=unsafe{self.instance.get_physical_device_properties(self.physical)}.limits;
        // Keep transient sampler objects alive until the synchronous draw
        // retires. Deduplicate identical logical slots across stages.
        let mut dynamic_samplers=BTreeMap::new();
        for b in raster.root_bindings(){
            if b.kind!=DescriptorKind::Sampler{continue;}
            if let BindingLocation::Table{parameter,descriptor,..}=b.source{
                let &(packed,lods,reserved)=table_rows.get(&(parameter,descriptor)).ok_or(Error::Invalid)?;
                if !dynamic_samplers.contains_key(&(parameter,descriptor)){
                    dynamic_samplers.insert((parameter,descriptor),crate::retail_compute::NativeSampler::from_graphics_wire(&self.device,packed,lods,reserved,&limits).map_err(|_|Error::Invalid)?);
                }
            }
        }
        let linear=raster.static_samplers.values().any(|s|s.linear)||dynamic_samplers.values().any(|s|s.linear);
        let mut used_rows=std::collections::BTreeSet::new();
        let mut table_views=BTreeMap::new();
        let mut image_owners=BTreeMap::new();
        let mut storage_images=0usize;
        let mut integer_samples=0usize;
        // Static samplers may use float border colors. Dynamic samplers
        // accept only repeat/mirror/clamp-to-edge. Without proven sampler
        // pairing, conservatively exclude a static border for integer images.
        let static_border=signature.static_samplers.iter().any(|s|s[1..4].contains(&4));
        for binding in raster.root_bindings(){
            let BindingLocation::Table{parameter,descriptor,..}=binding.source else{continue;};
            let &(id,offset,bytes)=table_rows.get(&(parameter,descriptor)).ok_or(Error::Invalid)?;
            used_rows.insert((parameter,descriptor));
            let view=match binding.kind{
                DescriptorKind::ConstantBuffer|DescriptorKind::ReadBuffer|DescriptorKind::WriteBuffer=>{
                    if bytes==0||self.sparse.contains_key(&id){return Err(Error::Invalid);}
                    let (size,physical)=self.input_extent(id)?;
                    if offset.checked_add(bytes).is_none_or(|end|end>size){return Err(Error::Invalid);}
                    let write=binding.kind==DescriptorKind::WriteBuffer;
                    if write&&(offset%4!=0||bytes%4!=0){return Err(Error::Invalid);}
                    let mut spans=Vec::new();
                    if !self.physical_accesses(id,offset,bytes,write,&mut spans)?{return Err(Error::Limit);}
                    if spans.iter().any(|a|accesses.iter().any(|b|a.backing==b.backing&&a.start<b.end&&b.start<a.end&&(a.write||b.write))){
                        return Err(Error::Invalid);
                    }
                    accesses.extend(spans);
                    let (buffer,offset)=self.transfer_range(id,offset,bytes)?;
                    let usage=if binding.kind==DescriptorKind::ConstantBuffer{vk::BufferUsageFlags::UNIFORM_BUFFER}else{vk::BufferUsageFlags::STORAGE_BUFFER};
                    GraphicsView::Buffer{buffer,offset,bytes,buffer_bytes:physical,usage}
                },
                DescriptorKind::SampledImage|DescriptorKind::StorageImage=>{
                    if color_ids.contains(&id)||depth.is_some_and(|(z,_)|z==id){return Err(Error::Invalid);}
                    if let Some((image,format))=self.sparse_sample_source(id){
                        let shape=raster.sampled_shapes.get(&(binding.set,binding.binding)).ok_or(Error::Invalid)?;
                        if binding.kind!=DescriptorKind::SampledImage||shape.arrayed||shape.multisampled||shape.dim!=1||
                           Self::sparse_graphics_sampled_class(format)!=Some(shape.sampled_type)||
                           image_owners.insert(image,false).is_some_and(|prior|prior){return Err(Error::Invalid);}
                        let features=unsafe{self.instance.get_physical_device_format_properties(self.physical,format)}.optimal_tiling_features;
                        if !features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE)||
                            (linear&&!features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR))||
                            (shape.sampled_type!=1&&(linear||static_border)){return Err(Error::Invalid);}
                        let range=self.sparse_graphics_range(id,offset,bytes)?;
                        let view=self.sparse_graphics_view(id,range)?;
                        table_views.insert((binding.set,binding.binding,binding.array_element),
                            GraphicsView::Image{view,layout:vk::ImageLayout::GENERAL,usage:vk::ImageUsageFlags::SAMPLED});
                        continue;
                    }
                    if offset!=0||bytes!=0{return Err(Error::Invalid);}
                    let t=self.images.get(&id).ok_or(Error::Invalid)?;
                    let write=binding.kind==DescriptorKind::StorageImage;
                    // Image heaps enforce disjoint physical placements. Also
                    // reject repeated writable native handles within a draw.
                    if image_owners.insert(t.handle,write).is_some_and(|prior|prior||write){return Err(Error::Invalid);}
                    let shape=raster.sampled_shapes.get(&(binding.set,binding.binding)).ok_or(Error::Invalid)?;
                    if t.dimension!=Plane||t.depth!=1||t.samples!=1||!t.initialized||
                        t.microtile||t.packed_storage||t.typed_backing.is_some()||t.linear_backing.is_some()||
                        Self::depth_aspects(t.format)!=vk::ImageAspectFlags::COLOR{return Err(Error::Invalid);}
                    if write{
                        if !t.usage.contains(vk::ImageUsageFlags::STORAGE)||
                            crate::retail_format::graphics_storage_format(shape.format,shape.sampled_type)!=Some(t.format){
                            return Err(Error::Invalid);
                        }
                        storage_images+=1;
                    }else{
                        if !t.usage.contains(vk::ImageUsageFlags::SAMPLED)||
                            crate::retail_format::graphics_sampled_class(t.format)!=Some(shape.sampled_type){
                            return Err(Error::Invalid);
                        }
                        if shape.sampled_type!=1{
                            if linear||static_border{return Err(Error::Invalid);}
                            integer_samples+=1;
                        }
                        let features=unsafe{self.instance.get_physical_device_format_properties(self.physical,t.format)}.optimal_tiling_features;
                        if !features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE)||
                            (linear&&!features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)){
                            return Err(Error::Invalid);
                        }
                    }
                    GraphicsView::Image{view:t.view,layout:vk::ImageLayout::GENERAL,usage:t.usage}
                },
                DescriptorKind::Sampler=>GraphicsView::Sampler(dynamic_samplers.get(&(parameter,descriptor)).ok_or(Error::Invalid)?.handle),
                _=>return Err(Error::Invalid),
            };
            table_views.insert((binding.set,binding.binding,binding.array_element),view);
        }
        if used_rows.len()!=table_rows.len(){return Err(Error::Invalid);}
        let depth_attachment=if let Some((id,reference))=depth{
            let state=raster.depth_state.ok_or(Error::Invalid)?;
            let z=self.images.get(&id).ok_or(Error::Invalid)?;
            if color_ids.contains(&id)||reference>255||!z.initialized||z.dimension!=Plane||z.depth!=1||
                z.samples!=img.samples||z.width!=img.width||z.height!=img.height||
                key.formats().map_err(|_|Error::Invalid)?.1!=z.format||
                !z.usage.contains(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT){return Err(Error::Invalid);}
            let aspects=Self::depth_aspects(z.format);
            Some((z.handle,z.view,aspects,state.stencil_test.then_some(reference)))
        }else{None};
        raster.reset_draw_pool().map_err(|_|Error::Backend)?;
        let (pipeline,pipeline_layout,sets)=raster.draw_snapshot_views(key,|binding|match binding.source{
            BindingLocation::Address{parameter,..}=>roots.get(&parameter).copied(),
            BindingLocation::Constants{parameter,..}=>constant_views.get(&parameter).copied(),
            BindingLocation::Table{..}=>table_views.get(&(binding.set,binding.binding,binding.array_element)).copied(),_=>None,
        }).map_err(|_|Error::Invalid)?;
        let (width,height)=(img.width,img.height);
        let limits=unsafe{self.instance.get_physical_device_properties(self.physical)}.limits;
        let dynamic=dynamic.map(|s|s.lower(width,height,&limits)).transpose().map_err(|_|Error::Invalid)?;
        let color_views:Vec<_>=colors.iter().map(|&(_,view,old)|(view,old)).collect();
        // Keep ownership even when a submitted draw's timeline wait fails.
        // Only a successful drain (or device-idle teardown) may free these.
        self.draw_samplers=dynamic_samplers.into_values().collect();
        self.submit(|d,cb|{
            let transition=|image,from,to|{
                let barriers=[vk::ImageMemoryBarrier2::default().image(image).subresource_range(Self::image_range())
                    .old_layout(from).new_layout(to).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .src_stage_mask(if from==vk::ImageLayout::UNDEFINED{vk::PipelineStageFlags2::NONE}else{vk::PipelineStageFlags2::ALL_COMMANDS})
                    .src_access_mask(if from==vk::ImageLayout::UNDEFINED{vk::AccessFlags2::NONE}else{vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE})
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
                unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barriers));}
            };
            let depth_transition=|from,to|{
                if let Some((z,_,aspects,_))=depth_attachment{
                    let barriers=[vk::ImageMemoryBarrier2::default().image(z).subresource_range(Self::image_range().aspect_mask(aspects))
                        .old_layout(from).new_layout(to).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).src_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)
                        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
                    unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barriers));}
                }
            };
            for &(image,_,old) in &colors{
                transition(image,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            }
            depth_transition(vk::ImageLayout::GENERAL,vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
            crate::gpu::RetailRaster::record_input_draw(d,cb,&color_views,width,height,pipeline,pipeline_layout,&sets,
                &buffers,index,request.count,request.instances,request.first,request.first_instance,
                depth_attachment.map(|(_,v,aspects,reference)|(v,aspects.contains(vk::ImageAspectFlags::STENCIL),reference)),dynamic);
            depth_transition(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,vk::ImageLayout::GENERAL);
            for &(image,_,_) in &colors{transition(image,vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,vk::ImageLayout::GENERAL);}
        })?;
        for id in color_ids{
            let img=self.images.get_mut(&id).ok_or(Error::Backend)?;img.initialized=true;img.retail_drawn=true;
        }
        if storage_images>0{println!("V07 GRAPHICS_STORAGE_IMAGE_DRAW_COMPLETED descriptors={storage_images}");}
        if integer_samples>0{println!("V07 GRAPHICS_INTEGER_SAMPLE_DRAW_COMPLETED descriptors={integer_samples}");}
        println!("P1 INPUT_DRAW_COMPLETED indexed={} instances={}",index.is_some(),request.instances);
        Ok(())
    }
    /// Full native depth/stencil clear via dynamic rendering. No transfer
    /// usage or synthetic color clear is required. Combined formats clear
    /// both aspects before the first LOAD.
    pub(crate) fn retail_depth_clear(&mut self,id:u64,depth:f32,stencil:u32)->Result<()>{
        if !self.graphics||!depth.is_finite()||!(0.0..=1.0).contains(&depth)||stencil>255{return Err(Error::Invalid);}
        self.drain()?;
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        if img.dimension!=Plane||img.depth!=1||!img.usage.contains(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT){return Err(Error::Invalid);}
        let (image,view,width,height,old,aspects)=(img.handle,img.view,img.width,img.height,img.initialized,Self::depth_aspects(img.format));
        if !aspects.contains(vk::ImageAspectFlags::STENCIL)&&stencil!=0{return Err(Error::Invalid);}
        self.submit(|d,cb|{
            let transition=|from,to|{
                let barriers=[vk::ImageMemoryBarrier2::default().image(image).subresource_range(Self::image_range().aspect_mask(aspects))
                    .old_layout(from).new_layout(to).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .src_stage_mask(if from==vk::ImageLayout::UNDEFINED{vk::PipelineStageFlags2::NONE}else{vk::PipelineStageFlags2::ALL_COMMANDS})
                    .src_access_mask(if from==vk::ImageLayout::UNDEFINED{vk::AccessFlags2::NONE}else{vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE})
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
                unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barriers));}
            };
            transition(if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
            let attachment=vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR).store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(vk::ClearValue{depth_stencil:vk::ClearDepthStencilValue{depth,stencil}});
            let rect=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}};
            let mut rendering=vk::RenderingInfo::default().render_area(rect).layer_count(1).depth_attachment(&attachment);
            if aspects.contains(vk::ImageAspectFlags::STENCIL){rendering=rendering.stencil_attachment(&attachment);}
            unsafe{d.cmd_begin_rendering(cb,&rendering);d.cmd_end_rendering(cb);}
            transition(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,vk::ImageLayout::GENERAL);
        })?;
        self.images.get_mut(&id).ok_or(Error::Backend)?.initialized=true;
        Ok(())
    }
    /// Internal native full-aspect transfer. No guest flag admission. The
    /// caller owns the buffer representation and must serialize shader writes
    /// with these transfers. Never interpret its bytes as an Xbox XG layout.
    #[allow(dead_code)]
    fn depth_plane_transfer(&mut self,id:u64,dxgi:u32,buffer:u64,upload:bool)->Result<()>{
        use crate::frontend_depth::{DepthFamily,TransferLayout};
        self.drain()?;
        let family=DepthFamily::from_dxgi(dxgi).ok_or(Error::Invalid)?;
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        let (format,_)=Self::depth_format(dxgi).ok_or(Error::Invalid)?;
        if img.format!=format||img.dimension!=Plane||img.depth!=1||img.samples!=1||
            !img.usage.contains(vk::ImageUsageFlags::TRANSFER_SRC|vk::ImageUsageFlags::TRANSFER_DST)||
            (!upload&&!img.initialized){return Err(Error::Invalid);}
        let plan=TransferLayout::new(family,img.width,img.height).ok_or(Error::Invalid)?;
        let (image,width,height,old)=(img.handle,img.width,img.height,img.initialized);
        let aspects=Self::depth_aspects(format);
        let (buf,offset)=self.transfer_range(buffer,0,plan.total)?;
        if offset%4!=0{return Err(Error::Invalid);}
        let region=|p:crate::frontend_depth::Plane,aspect|{
            vk::BufferImageCopy::default().buffer_offset(offset+p.offset)
                .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(aspect).layer_count(1))
                .image_extent(vk::Extent3D{width,height,depth:1})
        };
        let mut regions=vec![region(plan.depth,vk::ImageAspectFlags::DEPTH)];
        if let Some(stencil)=plan.stencil{regions.push(region(stencil,vk::ImageAspectFlags::STENCIL));}
        let layout=if upload{vk::ImageLayout::TRANSFER_DST_OPTIMAL}else{vk::ImageLayout::TRANSFER_SRC_OPTIMAL};
        self.submit(|d,cb|{
            let transition=|from,to|{
                let barriers=[vk::ImageMemoryBarrier2::default().image(image).subresource_range(Self::image_range().aspect_mask(aspects))
                    .old_layout(from).new_layout(to).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .src_stage_mask(if from==vk::ImageLayout::UNDEFINED{vk::PipelineStageFlags2::NONE}else{vk::PipelineStageFlags2::ALL_COMMANDS})
                    .src_access_mask(if from==vk::ImageLayout::UNDEFINED{vk::AccessFlags2::NONE}else{vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE})
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
                unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barriers));}
            };
            transition(if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},layout);
            unsafe{
                if upload{d.cmd_copy_buffer_to_image(cb,buf,image,layout,&regions);}
                else{d.cmd_copy_image_to_buffer(cb,image,layout,buf,&regions);}
            }
            transition(layout,vk::ImageLayout::GENERAL);
        })?;
        if upload{self.images.get_mut(&id).ok_or(Error::Backend)?.initialized=true;}
        Ok(())
    }
    // Retired families remain reusable until pressure, but cannot accumulate
    // forever. Never evict a family with a live guest handle. The queue is
    // drained before destroying descriptor pools or native pipeline objects.
    fn reserve_raster_family(&mut self,bytes:usize)->Result<()>{
        const LIMIT:usize=64*1024*1024;
        if bytes>LIMIT{return Err(Error::Limit);}
        while self.retail_rasters.len()>=128||self.retail_bytes.checked_add(bytes).ok_or(Error::Limit)?>LIMIT{
            let family=*self.retail_idle.front().ok_or(Error::Limit)?;
            if self.retail_handles.values().any(|&(i,_)|i==family){return Err(Error::Backend);}
            self.drain()?;
            let (package,raster)=self.retail_rasters.remove(&family).ok_or(Error::Backend)?;
            self.retail_idle.pop_front();
            self.retail_bytes=self.retail_bytes.checked_sub(package.retained_bytes()).ok_or(Error::Backend)?;
            drop(raster);
            println!("CORE RASTER_CACHE_EVICT family={family} retained_bytes={}",self.retail_bytes);
        }
        Ok(())
    }
    pub(crate) fn graphics_destroy(&mut self,id:u64)->Result<()>{
        if let Some((family,_))=self.retail_handles.remove(&id){
            if !self.retail_handles.values().any(|&(i,_)|i==family){
                self.retail_idle.push_back(family);
            }
            return Ok(());
        }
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
    fn plan_images(&self,items:&[[u64;6]],initialized:&mut ImageWrites)->Result<Vec<ImageCommand>>{
        if items.is_empty()||items.len()>6464||items.iter().filter(|r|r[0]!=11).count()>256{return Err(Error::Invalid);}
        let mut native=Vec::with_capacity(items.len().min(256));
        // Binding rows are local to the immediately following draw, never
        // mutable pipeline state or state that can leak across submissions.
        let mut pending=BTreeMap::<usize,(u64,u64)>::new();
        let mut pending_draw=None;
        for &[op,id,a,b,c,e] in items{
            if op==11{
                let parameter=usize::try_from(b).map_err(|_|Error::Invalid)?;
                if parameter>=32||!self.images.contains_key(&id)||!self.retail_handles.contains_key(&a)||
                    pending_draw.is_some_and(|p|p!=(id,a))||pending.insert(parameter,(c,e)).is_some(){
                    return Err(Error::Invalid);
                }
                pending_draw=Some((id,a));continue;
            }
            if op!=12&&pending_draw.is_some(){return Err(Error::Invalid);}
            let img=self.images.get(&id).ok_or(Error::Invalid)?;
            if matches!(op,16|17|18){
                self.plan_image_region([op,id,a,b,c,e],initialized,&mut native)?;
                continue;
            }
            if img.dimension.is_mip_plane(){
                match op{
                    // Full selected 2D subresource; offset and pitch are bytes.
                    13|14=>{
                        let (sub,slice,height)=img.plane_slice(e)?;
                        let old=initialized.coverage(img,id,sub).is_some();
                        if op==13&&!old{return Err(Error::Invalid);}
                        let (bytes,row)=img.copy_shape(slice.width,height,c)?;
                        let (buffer,offset)=self.transfer_range(a,b,bytes)?;
                        if offset%4!=0||offset%img.texel!=0{return Err(Error::Invalid);}
                        native.push(ImageCommand::PlaneBuffer{slice,buffer,offset,row,height,upload:op==14,old});
                        if op==14{initialized.write(img,id,sub,0,slice.width)?;}
                    },
                    // CopyResource or one complete matching subresource.
                    5|15=>{
                        let src=self.images.get(&a).ok_or(Error::Invalid)?;
                        if id==a||!src.dimension.is_mip_plane()||src.format!=img.format||e!=0{return Err(Error::Invalid);}
                        let count=if op==5{
                            if b!=0||c!=0||src.width!=img.width||src.height!=img.height||src.depth!=img.depth||src.dimension!=img.dimension{return Err(Error::Invalid);}
                            u64::from(img.depth*img.dimension.mips())
                        }else{1};
                        if native.len()+count as usize>4096{return Err(Error::Limit);}
                        for i in 0..count{
                            let (from,source,sh)=src.plane_slice(c+i)?;
                            let (to,dest,dh)=img.plane_slice(b+i)?;
                            if source.width!=dest.width||sh!=dh||initialized.coverage(src,a,from).is_none(){return Err(Error::Invalid);}
                            let old=initialized.coverage(img,id,to).is_some();
                            native.push(ImageCommand::PlaneCopy{src:source,dst:dest,height:dh,old});
                            initialized.write(img,id,to,0,dest.width)?;
                        }
                    },
                    _=>return Err(Error::Invalid),
                }
                continue;
            }
            if img.dimension.is_line() {
                match op {
                    // Single row: byte offset in the buffer, texel count, packed image x and subresource.
                    8|9=>{
                        let (sub,slice)=img.line_slice(e & 0xffff_ffff)?;
                        let x=(e>>32) as u32;
                        let width=u32::try_from(c).map_err(|_|Error::Invalid)?;
                        if width==0||x.checked_add(width).is_none_or(|end|end>slice.width){return Err(Error::Invalid);}
                        let coverage=initialized.coverage(img,id,sub);
                        let old=coverage.is_some();
                        if op==8&&!coverage.is_some_and(|v|v.covers(u64::from(x),u64::from(x+width))){return Err(Error::Invalid);}
                        let (buffer,offset)=self.transfer_range(a,b,u64::from(width)*img.texel)?;
                        if offset%img.texel!=0{return Err(Error::Invalid);}
                        native.push(ImageCommand::LineBuffer{slice,buffer,offset,x,width,upload:op==9,old});
                        if op==9{initialized.write(img,id,sub,x,width)?;}
                    }
                    // Whole resource (5) or one selected interval between subresources (10).
                    5|10=>{
                        let src=self.images.get(&a).ok_or(Error::Invalid)?;
                        if id==a||!src.dimension.is_line()||src.format!=img.format{return Err(Error::Invalid);}
                        let count=if op==5 {
                            if b!=0||c!=0||e!=0||src.width!=img.width||src.depth!=img.depth||src.dimension!=img.dimension{return Err(Error::Invalid);}
                            u64::from(img.depth*img.dimension.mips())
                        }else{1};
                        if native.len()+count as usize>4096{return Err(Error::Limit);}
                        for i in 0..count {
                            let (from,source)=src.line_slice((c&0xffff_ffff)+i)?;
                            let (to,dest)=img.line_slice((b&0xffff_ffff)+i)?;
                            let src_x=(c>>32) as u32;let dst_x=(b>>32) as u32;
                            let width=if e==0{source.width}else{u32::try_from(e).map_err(|_|Error::Invalid)?};
                            if src_x.checked_add(width).is_none_or(|end|end>source.width)||
                               dst_x.checked_add(width).is_none_or(|end|end>dest.width)||
                               !initialized.coverage(src,a,from).is_some_and(|r|r.covers(u64::from(src_x),u64::from(src_x+width))){return Err(Error::Invalid);}
                            let old=initialized.coverage(img,id,to).is_some();
                            native.push(ImageCommand::LineCopy{src:source,dst:dest,src_x,dst_x,width,old});
                            initialized.write(img,id,to,dst_x,width)?;
                        }
                    }
                    _=>return Err(Error::Invalid)
                }
                continue;
            }
            // No depth operation is routed through the color transfer/render path.
            if img.usage.contains(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT){return Err(Error::Invalid);}
            if img.samples!=1&&!matches!(op,1|5){return Err(Error::Invalid);}
            if img.dimension!=Volume&&img.depth>1&&!matches!(op,2|4|5){return Err(Error::Invalid);}
            let (depth,layers)=if img.dimension==Volume{(img.depth,1)}else{(1,img.depth)};
            match op{
                1=>{
                    if !img.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT){return Err(Error::Invalid);}
                    let rgba=[a,b,c,e].map(|x|u32::try_from(x).map(f32::from_bits));
                    let [Ok(r),Ok(g),Ok(b),Ok(alpha)]=rgba else{return Err(Error::Invalid);};
                    let rgba=[r,g,b,alpha];
                    let color=if let Some(f)=crate::retail_format::by_vk(img.format).filter(|f|crate::retail_format::integer_color(f.dxgi).is_some()){
                        crate::retail_format::integer_clear(f.dxgi,rgba).ok_or(Error::Invalid)?
                    }else{
                        if !rgba.iter().all(|v|v.is_finite()&&*v>=0.0&&*v<=1.0){return Err(Error::Invalid);}
                        vk::ClearColorValue{float32:rgba}
                    };
                    let old=img.initialized||initialized.whole.contains(&id);
                    native.push(ImageCommand::Clear(img.view,img.width,img.height,color,old,img.handle));
                    initialized.whole.insert(id);
                },
                2=>{
                    if e!=0||(!img.initialized&&!initialized.whole.contains(&id))||b%img.texel!=0||c%img.texel!=0||c<u64::from(img.width)*img.texel||c>u64::from(u32::MAX){return Err(Error::Invalid);}
                    let n=c.checked_mul(u64::from(img.height)*u64::from(img.depth)-1).and_then(|v|v.checked_add(u64::from(img.width)*img.texel)).ok_or(Error::Invalid)?;
                    let (buf,offset)=self.transfer_range(a,b,n)?;
                    if offset%img.texel!=0{return Err(Error::Invalid);}
                    native.push(ImageCommand::Read(img.handle,buf,offset,(c/img.texel) as u32,img.width,img.height,depth,layers));
                },
                4=>{
                    if e!=0||b%img.texel!=0||c%img.texel!=0||c<u64::from(img.width)*img.texel||c>u64::from(u32::MAX){return Err(Error::Invalid);}
                    let n=c.checked_mul(u64::from(img.height)*u64::from(img.depth)-1).and_then(|v|v.checked_add(u64::from(img.width)*img.texel)).ok_or(Error::Invalid)?;
                    let (buf,offset)=self.transfer_range(a,b,n)?;
                    if offset%img.texel!=0{return Err(Error::Invalid);}
                    let old=img.initialized||initialized.whole.contains(&id);
                    native.push(ImageCommand::Upload(img.handle,buf,offset,(c/img.texel) as u32,img.width,img.height,depth,layers,old));
                    initialized.whole.insert(id);
                },
                5=>{
                    if id==a||b!=0||c!=0||e!=0{return Err(Error::Invalid);}
                    let src=self.images.get(&a).ok_or(Error::Invalid)?;
                    if src.format!=img.format||src.width!=img.width||src.height!=img.height||src.depth!=img.depth||src.dimension!=img.dimension||src.samples!=img.samples||
                        (!src.initialized&&!initialized.whole.contains(&a)){return Err(Error::Invalid);}
                    let old=img.initialized||initialized.whole.contains(&id);
                    native.push(ImageCommand::Copy(src.handle,img.handle,img.width,img.height,depth,layers,old));
                    initialized.whole.insert(id);
                },
                7=>{
                    // Full color resolve. No reinterpretation, no depth/stencil,
                    // no partial subresources, no fabricated sample data.
                    if id==a||b!=0||c!=0||e!=0||img.dimension!=Plane||img.samples!=1{return Err(Error::Invalid);}
                    let src=self.images.get(&a).ok_or(Error::Invalid)?;
                    if src.samples<=1||src.dimension!=Plane||src.format!=img.format||src.width!=img.width||src.height!=img.height||
                        (!src.initialized&&!initialized.whole.contains(&a)){return Err(Error::Invalid);}
                    let old=img.initialized||initialized.whole.contains(&id);
                    native.push(ImageCommand::Resolve(src.handle,img.handle,img.width,img.height,old));
                    initialized.whole.insert(id);
                },
                3=>{
                    if !img.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT)||(!img.initialized&&!initialized.whole.contains(&id)){return Err(Error::Invalid);}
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
                6=>{
                    // [6, image, retail PSO, root buffer, byte offset, first<<32|count]
                    if !self.bda || !img.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT){return Err(Error::Invalid);}
                    let (family,key)=*self.retail_handles.get(&a).ok_or(Error::Invalid)?;
                    if key.depth_stencil!=0||key.formats().map_err(|_|Error::Invalid)?.0!=img.format{return Err(Error::Invalid);}
                    let count=e as u32;let first=(e>>32) as u32;
                    if count==0||count>1048576||first.checked_add(count).is_none(){return Err(Error::Invalid);}
                    let (size,physical_size)=if let Some(p)=self.placed.get(&b){
                        let heap=self.live.get(&p.heap).ok_or(Error::Backend)?;
                        let physical=if heap.arena_slot.is_some(){self.arena.as_ref().ok_or(Error::Backend)?.backing.size}else{heap.size};
                        (p.size,physical)
                    }else{
                        if self.heaps.contains_key(&b){return Err(Error::Invalid);}
                        let buf=self.live.get(&b).ok_or(Error::Invalid)?;
                        if buf.arena_slot.is_some(){return Err(Error::Invalid);}
                        (buf.size,buf.size)
                    };
                    let range=size.checked_sub(c).filter(|n|*n>0).ok_or(Error::Invalid)?;
                    let (buf,offset)=self.transfer_range(b,c,range)?;
                    let (_,raster)=self.retail_rasters.get(&family).ok_or(Error::Invalid)?;
                    if raster.input_layout.is_some()||!raster.extra_colors.is_empty()||raster.profile.samples()!=1||raster.depth_state.is_some(){return Err(Error::Invalid);}
                    let (pipeline,layout,set,set_index)=raster.draw_snapshot(key,buf,offset,range,physical_size)
                        .map_err(|e|{eprintln!("V07 RETAIL_DRAW_DESCRIPTOR_REJECT {e}");Error::Invalid})?;
                    let old=img.initialized||initialized.whole.contains(&id);
                    // Do not invent a clear color for an undefined target.
                    // The title determines coverage; unrendered texels remain undefined.
                    native.push(ImageCommand::RetailDraw(img.handle,img.view,img.width,img.height,pipeline,layout,set,set_index,count,first,old));
                    initialized.whole.insert(id);
                },
                12=>{
                    // [12, target, PSO, vertex count | instance count << 32, first vertex, binding rows]
                    // Zero upper word preserves the original one-instance wire contract.
                    if pending_draw.is_some_and(|p|p!=(id,a))||e!=pending.len() as u64||!self.bda||
                        !img.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT){return Err(Error::Invalid);}
                    let (family,key)=*self.retail_handles.get(&a).ok_or(Error::Invalid)?;
                    if key.depth_stencil!=0||key.formats().map_err(|_|Error::Invalid)?.0!=img.format{return Err(Error::Invalid);}
                    let count=b as u32;
                    let instances=((b>>32) as u32).max(1);
                    let first=u32::try_from(c).map_err(|_|Error::Invalid)?;
                    if count==0||u64::from(count)*u64::from(instances)>1048576||first.checked_add(count).is_none(){return Err(Error::Invalid);}
                    let (package,raster)=self.retail_rasters.get(&family).ok_or(Error::Invalid)?;
                    if raster.input_layout.is_some()||!raster.extra_colors.is_empty()||raster.profile.samples()!=1||raster.depth_state.is_some()||pending.is_empty()!=raster.root_bindings().is_empty(){return Err(Error::Invalid);}
                    let signature=crate::containers::root_signature(&package.root).map_err(|_|Error::Invalid)?;
                    use crate::rootsig::{Binding,BindingLocation,DescriptorKind};
                    use crate::retail_vk_descriptor::GraphicsView;
                    let mut views=BTreeMap::new();
                    for (&parameter,&(resource,start)) in &pending{
                        let p=signature.parameters.get(parameter).ok_or(Error::Invalid)?;
                        let Binding::Address{kind,flags:0,..}=p.binding else{return Err(Error::Invalid);};
                        if !matches!(kind,2|3)||start%(if kind==2{256}else{4})!=0{return Err(Error::Invalid);}
                        let (size,physical_size)=if let Some(p)=self.placed.get(&resource){
                            let heap=self.live.get(&p.heap).ok_or(Error::Backend)?;
                            let physical=if heap.arena_slot.is_some(){self.arena.as_ref().ok_or(Error::Backend)?.backing.size}else{heap.size};
                            (p.size,physical)
                        }else{
                            if self.heaps.contains_key(&resource){return Err(Error::Invalid);}
                            let buf=self.live.get(&resource).ok_or(Error::Invalid)?;
                            if buf.arena_slot.is_some(){return Err(Error::Invalid);}
                            (buf.size,buf.size)
                        };
                        let remaining=size.checked_sub(start).filter(|n|*n>0).ok_or(Error::Invalid)?;
                        let bytes=if kind==2{remaining.min(65536)}else{remaining};
                        if kind==3&&bytes%4!=0{return Err(Error::Invalid);}
                        let (buffer,offset)=self.transfer_range(resource,start,bytes)?;
                        let usage=if kind==2{vk::BufferUsageFlags::UNIFORM_BUFFER}else{vk::BufferUsageFlags::STORAGE_BUFFER};
                        views.insert(parameter,GraphicsView::Buffer{buffer,offset,bytes,buffer_bytes:physical_size,usage});
                    }
                    if raster.root_bindings().iter().any(|b|!matches!(b.kind,DescriptorKind::ConstantBuffer|DescriptorKind::ReadBuffer)){
                        return Err(Error::Invalid);
                    }
                    let (pipeline,layout,sets)=raster.draw_snapshot_views(key,|binding|match binding.source{
                        BindingLocation::Address{parameter,..}=>views.get(&parameter).copied(),_=>None,
                    }).map_err(|e|{eprintln!("V07 MULTI_ROOT_DRAW_REJECT {e}");Error::Invalid})?;
                    if sets.len()>32{return Err(Error::Limit);}
                    let mut handles=[vk::DescriptorSet::null();32];handles[..sets.len()].copy_from_slice(&sets);
                    let old=img.initialized||initialized.whole.contains(&id);
                    native.push(ImageCommand::RetailMultiDraw(img.handle,img.view,img.width,img.height,pipeline,layout,handles,sets.len(),count,first,instances,old));
                    initialized.whole.insert(id);
                    pending.clear();pending_draw=None;
                },
                _=>return Err(Error::Invalid)
            }
        }
        if pending_draw.is_some(){return Err(Error::Invalid);}
        Ok(native)
    }
    fn plan_image_region(&self,row:[u64;6],initialized:&mut ImageWrites,native:&mut Vec<ImageCommand>)->Result<()>{
        let [op,id,a,b,c,e]=row;
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        if op==18{
            let src=self.images.get(&a).ok_or(Error::Invalid)?;
            if a==id||src.format!=img.format||src.texel!=img.texel{return Err(Error::Invalid);}
            let (si,source,sh)=src.region_slice(b>>32)?;
            let (di,dest,dh)=img.region_slice(b&0xffff_ffff)?;
            let width=u32::try_from(e&0xffff_ffff).map_err(|_|Error::Invalid)?;
            let height=u32::try_from(e>>32).map_err(|_|Error::Invalid)?;
            let xy=CopyRect::unpack(c);
            let from=CopyRect{x:xy.x,y:xy.y,w:width,h:height};
            let to=CopyRect{x:xy.w,y:xy.h,w:width,h:height};
            if !src.block_rect(from,source.width,sh)||!img.block_rect(to,dest.width,dh)||
                !initialized.region_readable(src,a,si,from){return Err(Error::Invalid);}
            let (ss,sn)=src.physical_extent();let (ds,dn)=img.physical_extent();
            if src.memory==img.memory&&ss<ds.checked_add(dn).ok_or(Error::Backend)?&&ds<ss.checked_add(sn).ok_or(Error::Backend)?{return Err(Error::Invalid);}
            let old=initialized.region_old(img,id,di);
            initialized.region_write(img,id,di,to,dest.width,dh)?;
            native.push(ImageCommand::RegionCopy{src:source,dst:dest,from,to,old});
        }else{
            let upload=op==17;
            let (sub,slice,height)=img.region_slice(c>>32)?;
            let pitch=c&0xffff_ffff;
            let rect=CopyRect::unpack(e);
            if !img.block_rect(rect,slice.width,height)||
                (!upload&&!initialized.region_readable(img,id,sub,rect)){return Err(Error::Invalid);}
            let (bytes,row)=img.copy_shape(rect.w,rect.h,pitch)?;
            let (buffer,offset)=self.transfer_range(a,b,bytes)?;
            if offset%4!=0||offset%img.texel!=0{return Err(Error::Invalid);}
            let old=initialized.region_old(img,id,sub);
            if upload{initialized.region_write(img,id,sub,rect,slice.width,height)?;}
            native.push(ImageCommand::RegionBuffer{slice,buffer,offset,row,rect,upload,old});
        }
        Ok(())
    }
    fn record_images(d:&Device,cb:vk::CommandBuffer,native:&[ImageCommand]){
        let transition=|d:&Device,cb:vk::CommandBuffer,image:vk::Image,old:vk::ImageLayout,new:vk::ImageLayout|{
            let (stage,access)=if old==vk::ImageLayout::UNDEFINED{(vk::PipelineStageFlags2::NONE,vk::AccessFlags2::NONE)}else{
                (vk::PipelineStageFlags2::ALL_COMMANDS,vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)};
            let barriers=[vk::ImageMemoryBarrier2::default().image(image).subresource_range(Self::image_range().layer_count(vk::REMAINING_ARRAY_LAYERS))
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
                    ImageCommand::RegionBuffer{slice,buffer,offset,row,rect,upload,old}=>{
                        // Image-scoped barriers do not make staging buffer
                        // writes visible to a later overlapping transfer.
                        let barriers=[vk::MemoryBarrier2::default()
                            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                            .src_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)
                            .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                            .dst_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)];
                        d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
                        slice.barrier(d,cb,old);
                        let region=[vk::BufferImageCopy::default().buffer_offset(offset).buffer_row_length(row).image_subresource(slice.layers())
                            .image_offset(rect.offset()).image_extent(rect.extent())];
                        if upload{d.cmd_copy_buffer_to_image(cb,buffer,slice.image,vk::ImageLayout::GENERAL,&region);}
                        else{d.cmd_copy_image_to_buffer(cb,slice.image,vk::ImageLayout::GENERAL,buffer,&region);}
                    },
                    ImageCommand::RegionCopy{src,dst,from,to,old}=>{
                        src.barrier(d,cb,true);dst.barrier(d,cb,old);
                        let region=[vk::ImageCopy::default().src_subresource(src.layers()).dst_subresource(dst.layers())
                            .src_offset(from.offset()).dst_offset(to.offset()).extent(from.extent())];
                        d.cmd_copy_image(cb,src.image,vk::ImageLayout::GENERAL,dst.image,vk::ImageLayout::GENERAL,&region);
                    },
                    ImageCommand::PlaneBuffer{slice,buffer,offset,row,height,upload,old}=>{
                        slice.barrier(d,cb,old);
                        let region=[vk::BufferImageCopy::default().buffer_offset(offset).buffer_row_length(row).image_subresource(slice.layers())
                            .image_extent(vk::Extent3D{width:slice.width,height,depth:1})];
                        if upload{d.cmd_copy_buffer_to_image(cb,buffer,slice.image,vk::ImageLayout::GENERAL,&region);}
                        else{d.cmd_copy_image_to_buffer(cb,slice.image,vk::ImageLayout::GENERAL,buffer,&region);}
                    },
                    ImageCommand::PlaneCopy{src,dst,height,old}=>{
                        src.barrier(d,cb,true);dst.barrier(d,cb,old);
                        let region=[vk::ImageCopy::default().src_subresource(src.layers()).dst_subresource(dst.layers())
                            .extent(vk::Extent3D{width:src.width,height,depth:1})];
                        d.cmd_copy_image(cb,src.image,vk::ImageLayout::GENERAL,dst.image,vk::ImageLayout::GENERAL,&region);
                    },
                    ImageCommand::LineBuffer{slice,buffer,offset,x,width,upload,old}=>{
                        slice.barrier(d,cb,old);
                        let region=[vk::BufferImageCopy::default().buffer_offset(offset).image_subresource(slice.layers())
                            .image_offset(vk::Offset3D{x:x as i32,y:0,z:0}).image_extent(vk::Extent3D{width,height:1,depth:1})];
                        if upload{d.cmd_copy_buffer_to_image(cb,buffer,slice.image,vk::ImageLayout::GENERAL,&region);}
                        else{d.cmd_copy_image_to_buffer(cb,slice.image,vk::ImageLayout::GENERAL,buffer,&region);}
                    }
                    ImageCommand::LineCopy{src,dst,src_x,dst_x,width,old}=>{
                        src.barrier(d,cb,true);dst.barrier(d,cb,old);
                        let region=[vk::ImageCopy::default().src_subresource(src.layers()).dst_subresource(dst.layers())
                            .src_offset(vk::Offset3D{x:src_x as i32,y:0,z:0}).dst_offset(vk::Offset3D{x:dst_x as i32,y:0,z:0})
                            .extent(vk::Extent3D{width,height:1,depth:1})];
                        d.cmd_copy_image(cb,src.image,vk::ImageLayout::GENERAL,dst.image,vk::ImageLayout::GENERAL,&region);
                    }
                    ImageCommand::Clear(view,width,height,rgba,old,image)=>{
                        transition(d,cb,image,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                        let attachment=[vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                            .load_op(vk::AttachmentLoadOp::CLEAR).store_op(vk::AttachmentStoreOp::STORE)
                            .clear_value(vk::ClearValue{color:rgba})];
                        d.cmd_begin_rendering(cb,&vk::RenderingInfo::default().render_area(vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}})
                            .layer_count(1).color_attachments(&attachment));
                        d.cmd_end_rendering(cb);
                        transition(d,cb,image,vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,vk::ImageLayout::GENERAL);
                    },
                    ImageCommand::Read(image,buffer,offset,row,width,height,depth,layers)=>{
                        transition(d,cb,image,vk::ImageLayout::GENERAL,vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
                        let copy=[vk::BufferImageCopy::default().buffer_offset(offset).buffer_row_length(row).buffer_image_height(height)
                            .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(layers))
                            .image_extent(vk::Extent3D{width,height,depth})];
                        d.cmd_copy_image_to_buffer(cb,image,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,buffer,&copy);
                        transition(d,cb,image,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,vk::ImageLayout::GENERAL);
                    },
                    ImageCommand::Upload(image,buffer,offset,row,width,height,depth,layers,old)=>{
                        transition(d,cb,image,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::TRANSFER_DST_OPTIMAL);
                        let copy=[vk::BufferImageCopy::default().buffer_offset(offset).buffer_row_length(row).buffer_image_height(height)
                            .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(layers))
                            .image_extent(vk::Extent3D{width,height,depth})];
                        d.cmd_copy_buffer_to_image(cb,buffer,image,vk::ImageLayout::TRANSFER_DST_OPTIMAL,&copy);
                        transition(d,cb,image,vk::ImageLayout::TRANSFER_DST_OPTIMAL,vk::ImageLayout::GENERAL);
                    },
                    ImageCommand::Copy(source,dest,width,height,depth,layers,old)=>{
                        transition(d,cb,source,vk::ImageLayout::GENERAL,vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
                        transition(d,cb,dest,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::TRANSFER_DST_OPTIMAL);
                        let sub=vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(layers);
                        let region=[vk::ImageCopy::default().src_subresource(sub).dst_subresource(sub).extent(vk::Extent3D{width,height,depth})];
                        d.cmd_copy_image(cb,source,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,dest,vk::ImageLayout::TRANSFER_DST_OPTIMAL,&region);
                        transition(d,cb,source,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,vk::ImageLayout::GENERAL);
                        transition(d,cb,dest,vk::ImageLayout::TRANSFER_DST_OPTIMAL,vk::ImageLayout::GENERAL);
                    },
                    ImageCommand::Resolve(source,dest,width,height,old)=>{
                        transition(d,cb,source,vk::ImageLayout::GENERAL,vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
                        transition(d,cb,dest,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::TRANSFER_DST_OPTIMAL);
                        let sub=vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
                        let region=[vk::ImageResolve::default().src_subresource(sub).dst_subresource(sub).extent(vk::Extent3D{width,height,depth:1})];
                        d.cmd_resolve_image(cb,source,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,dest,vk::ImageLayout::TRANSFER_DST_OPTIMAL,&region);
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
                    },
                    ImageCommand::RetailDraw(image,view,width,height,pipeline,layout,set,set_index,count,first,old)=>{
                        transition(d,cb,image,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                        crate::gpu::RetailRaster::record_draw(d,cb,view,width,height,pipeline,layout,set,set_index,count,first,old);
                        transition(d,cb,image,vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,vk::ImageLayout::GENERAL);
                    },
                    ImageCommand::RetailMultiDraw(image,view,width,height,pipeline,layout,sets,n,count,first,instances,old)=>{
                        transition(d,cb,image,if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED},vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                        crate::gpu::RetailRaster::record_draw_instances(d,cb,view,width,height,pipeline,layout,&sets[..n],0,count,first,instances,old);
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
    // Provenance is conservative: full overwrite/clear invalidates a prior
    // retail draw, image copies propagate it. This is not a pixel-correctness proof.
    fn update_retail_provenance(&mut self,items:impl Iterator<Item=[u64;6]>)->Result<()> {
        for [op,id,a,_,_,_] in items {
            if op==8{
                let image=self.images.get(&id).ok_or(Error::Backend)?;
                let f=if image.dimension.is_line()&&image.format==vk::Format::A8_UNORM_KHR{
                    crate::retail_format::line_format(65)
                }else{crate::retail_format::by_vk(image.format)}.ok_or(Error::Backend)?;
                println!("V07 MVP_1D_READBACK format={} id={id}",f.dxgi);
            }
            let flag=match op{1|3|4|9|10|14|15|17|18=>false,5|7=>self.images.get(&a).ok_or(Error::Backend)?.retail_drawn,6|12=>true,_=>continue};
            self.images.get_mut(&id).ok_or(Error::Backend)?.retail_drawn=flag;
        }Ok(())
    }
    fn prepare_retail_draw_batch(&mut self)->Result<()> {
        self.drain()?;
        if self.retail_rasters.is_empty(){return Err(Error::Invalid);}
        for (_,raster) in self.retail_rasters.values(){raster.reset_draw_pool().map_err(|_|Error::Backend)?;}
        Ok(())
    }
    pub(crate) fn image_batch(&mut self,items:&[[u64;6]])->Result<()>{
        // A failed prior bindless wait may leave image initialization
        // pending. Retire that work before planning layout transitions.
        if self.pending_graphics_heap.is_some(){self.drain()?;}
        if items.is_empty()||items.len()>6464{return Err(Error::Invalid);}
        self.prepare_managed(items.iter().filter(|r|matches!(r[0],2|4|8|9|13|14|16|17)).map(|r|r[2]))?;
        let draws=items.iter().filter(|r|matches!(r[0],6|12)).count();
        if draws!=0{self.prepare_retail_draw_batch()?;}
        let mut initialized=ImageWrites::default();
        let native=self.plan_images(items,&mut initialized)?;
        self.submit(|d,cb|Self::record_images(d,cb,&native))?;
        initialized.commit(&mut self.images)?;
        self.update_retail_provenance(items.iter().copied())?;
        let resolves=items.iter().filter(|r|r[0]==7).count();if resolves!=0{println!("V07 MSAA_RESOLVE_COMPLETED count={resolves}");}
        if draws!=0{println!("V07 RETAIL_DRAW_COMPLETED count={draws}");}
        println!("V06G IMAGE_BATCH count={} submissions=1",native.len());
        Ok(())
    }
    /// Import/export the real guest 4 KiB tiled backing through a checked
    /// CPU swizzle plan and a synchronous native image transfer. The guest
    /// must serialize CPU access and remapping across this operation.
    fn retail_xg_plan(&self,id:u64)->Result<crate::xg::CopyPlan>{
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        if img.dimension.is_line()||img.dimension.is_mip_plane()||img.samples!=1||img.microtile{return Err(Error::Invalid);}
        let format=crate::retail_format::by_vk(img.format).ok_or(Error::Invalid)?;
        if img.texel!=u64::from(format.bytes){return Err(Error::Backend);}
        if img.dimension==Volume{crate::xg::CopyPlan::retail_volume(img.width,img.height,img.depth,format.dxgi)}else if img.depth>1{crate::xg::CopyPlan::retail_array(img.width,img.height,img.depth,format.dxgi)}else{crate::xg::CopyPlan::retail(img.width,img.height,format.dxgi)}.map_err(|_|Error::Invalid)
    }
    fn microtile_plan(&self,id:u64)->Result<crate::xg::CopyPlan>{
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        if !img.microtile||img.dimension!=Plane||img.depth!=1||img.samples!=1{return Err(Error::Invalid);}
        let format=crate::retail_format::by_vk(img.format).ok_or(Error::Invalid)?.dxgi;
        let flags=0x00300000|if img.usage.contains(vk::ImageUsageFlags::STORAGE){4}else{0};
        crate::xg::CopyPlan::typed_microtile(img.width,img.height,format,flags).map_err(|_|Error::Invalid)
    }
    pub(crate) fn typed_xg_span(&self,id:u64,sub:u32)->Result<(u64,u64)>{
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        img.plane_slice(u64::from(sub))?;
        let d=img.typed_backing.ok_or(Error::Invalid)?;
        let r=d.projected_span(sub%d.mips,sub/d.mips).map_err(|_|Error::Invalid)?;
        Ok((r.start,r.end-r.start))
    }
    // All three XG frontends reuse the exact same checked layout plan.
    // The staging allocation is private and coherent. Never expose a
    // mapped slice beyond this synchronous operation or while GPU work
    // might be accessing it.
    fn with_xg_staging<T>(&mut self,bytes:u32,op:impl FnOnce(&mut Self,u64)->Result<T>)->Result<T>{
        if bytes==0{return Err(Error::Invalid);}
        let staging=self.create(u64::from(bytes).next_multiple_of(4))?;
        let result=op(self,staging);
        // Keep ownership if a submitted transfer cannot be retired.
        if self.has_pending_submission(){self.drain()?;}
        let cleanup=self.destroy(staging);
        let value=result?;cleanup?;Ok(value)
    }
    fn xg_upload_mapped(&mut self,id:u64,sub:Option<u32>,pitch:u64,tiled:&[u8],plan:&impl crate::xg::MappedCopy)->Result<()>{
        if tiled.len()!=plan.source_bytes() as usize{return Err(Error::Invalid);}
        self.with_xg_staging(plan.linear_bytes(),|s,staging|{
            let n=plan.linear_bytes() as usize;
            s.host_access(staging,0,n as u64,true)?;
            if !s.direct_host_buffer(staging){return Err(Error::Backend);}
            {
                let b=s.range(staging,0,n as u64)?;
                // Store is exclusively borrowed; private coherent staging
                // has no alias or unretired conflicting access.
                let mapped=unsafe{std::slice::from_raw_parts_mut(b.mapping()?,n)};
                plan.copy(tiled,mapped).map_err(|_|Error::Invalid)?;
            }
            s.image_batch(&[[if sub.is_some(){14}else{4},id,staging,0,pitch,u64::from(sub.unwrap_or(0))]])
        })
    }
    fn xg_download_mapped(&mut self,id:u64,sub:Option<u32>,pitch:u64,original:&[u8],
        plan:&impl crate::xg::MappedCopy,zero_padding:bool)->Result<Vec<u8>>{
        let bytes=plan.source_bytes() as usize;
        if !(original.len()==bytes||(zero_padding&&original.is_empty())){return Err(Error::Invalid);}
        self.with_xg_staging(plan.linear_bytes(),|s,staging|{
            // Charge the additional output allocation against current RAM
            // headroom; staging has already passed physical admission.
            if !crate::host_pressure::allows(s.host_reserve,bytes as u64){return Err(Error::Limit);}
            let mut tiled=Vec::new();
            tiled.try_reserve_exact(bytes).map_err(|_|Error::Limit)?;
            if original.is_empty(){tiled.resize(bytes,0);}else{tiled.extend_from_slice(original);}
            s.image_batch(&[[if sub.is_some(){13}else{2},id,staging,0,pitch,u64::from(sub.unwrap_or(0))]])?;
            let n=plan.linear_bytes() as usize;
            s.host_access(staging,0,n as u64,false)?;
            if !s.direct_host_buffer(staging){return Err(Error::Backend);}
            {
                let b=s.range(staging,0,n as u64)?;
                // image_batch has retired the transfer; host_access also
                // checks the independent hazard tracker before reading.
                let mapped=unsafe{std::slice::from_raw_parts(b.mapping()?,n)};
                plan.retile(mapped,&mut tiled).map_err(|_|Error::Invalid)?;
            }
            Ok(tiled)
        })
    }
    pub(crate) fn typed_xg_transfer(&mut self,id:u64,sub:u32,tiled:&[u8],download:bool)->Result<Vec<u8>>{
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        let (_,slice,_)=img.plane_slice(u64::from(sub))?;
        let d=img.typed_backing.ok_or(Error::Invalid)?;
        let (_,plan)=d.projected_plan(sub%d.mips,sub/d.mips).map_err(|why|{
            eprintln!("G05 PROJECTED_PLAN_REJECT id={id} subresource={sub} reason={why}");Error::Invalid
        })?;
        if tiled.len()!=plan.source_bytes as usize{return Err(Error::Invalid);}
        let pitch=u64::from(slice.width)*img.texel;
        let result=if download{
            self.xg_download_mapped(id,Some(sub),pitch,tiled,&plan,false)?
        }else{
            self.xg_upload_mapped(id,Some(sub),pitch,tiled,&plan)?;Vec::new()
        };
        println!("G05 PROJECTED_MIP_TRANSFER id={id} subresource={sub} bytes={} download={download}",tiled.len());
        Ok(result)
    }
    pub(crate) fn retail_microtile_upload(&mut self,id:u64,tiled:&[u8])->Result<()>{
        let plan=self.microtile_plan(id)?;
        self.tiled_upload(id,tiled,plan)
    }
    pub(crate) fn retail_xg_upload(&mut self,id:u64,tiled:&[u8])->Result<()> {
        let plan=self.retail_xg_plan(id)?;
        self.tiled_upload(id,tiled,plan)
    }
    fn tiled_upload(&mut self,id:u64,tiled:&[u8],plan:crate::xg::CopyPlan)->Result<()> {
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        let pitch=u64::from(img.width)*img.texel;let volume=img.dimension==Volume;
        self.xg_upload_mapped(id,None,pitch,tiled,&plan)?;
        if plan.layout==258{println!("V07 MICROTILE_UPLOAD bytes={} linear_bytes={}",plan.source_bytes,plan.linear_bytes);return Ok(());}
        println!("V07 RETAIL_XG_UPLOAD bytes={}",plan.source_bytes);if volume{println!("V07 XG_VOLUME_UPLOAD bytes={} linear_bytes={}",plan.source_bytes,plan.linear_bytes);}else if plan.source_bytes>4096&&plan.source_bytes!=plan.linear_bytes{println!("V07 ARRAY_UPLOAD bytes={} linear_bytes={}",plan.source_bytes,plan.linear_bytes);}Ok(())
    }
    pub(crate) fn retail_microtile_read(&mut self,id:u64,original:&[u8])->Result<Vec<u8>>{
        let plan=self.microtile_plan(id)?;
        if original.len()!=plan.source_bytes as usize{return Err(Error::Invalid);}
        self.tiled_read(id,original,plan)
    }
    pub(crate) fn retail_xg_read(&mut self,id:u64,original:&[u8])->Result<Vec<u8>> {
        let plan=self.retail_xg_plan(id)?;
        self.tiled_read(id,original,plan)
    }
    fn tiled_read(&mut self,id:u64,original:&[u8],plan:crate::xg::CopyPlan)->Result<Vec<u8>>{
        let zero_padding=match (plan.source_bytes,plan.linear_bytes,original.len()){
            (bytes,_,n) if plan.layout==258&&n==bytes as usize=>false,
            (32768,32768,0)=>true,
            (bytes,linear,n) if bytes>=4096&&bytes<=64*32768&&linear<=bytes&&n==bytes as usize=>false,
            _=>return Err(Error::Invalid),
        };
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        let pitch=u64::from(img.width)*img.texel;let volume=img.dimension==Volume;
        let tiled=self.xg_download_mapped(id,None,pitch,original,&plan,zero_padding)?;
        if plan.layout==258{println!("V07 MICROTILE_READBACK bytes={} linear_bytes={}",plan.source_bytes,plan.linear_bytes);return Ok(tiled);}
        println!("V07 RETAIL_XG_READBACK bytes={}",plan.source_bytes);if volume{println!("V07 XG_VOLUME_READBACK bytes={} linear_bytes={}",plan.source_bytes,plan.linear_bytes);}else if plan.source_bytes>4096&&plan.source_bytes!=plan.linear_bytes{println!("V07 ARRAY_READBACK bytes={} linear_bytes={}",plan.source_bytes,plan.linear_bytes);}Ok(tiled)
    }
    /// One native command buffer for the complete ordered guest submission.
    /// Validate resource ranges and image initialization across the whole
    /// stream before writing root data or recording any Vulkan command.
    pub(crate) fn inline_layout(&self,data:&[u8])->Result<[u32;32]>{
        if self.arena_capacity.is_none()||std::env::var("WORMHOLE_NATIVE_INLINE_ROOTS").as_deref()!=Ok("1"){return Err(Error::Invalid);}
        let signature=crate::containers::root_signature(data).map_err(|_|Error::Invalid)?;
        let layout=crate::rootsig::inline_compute_layout_profile(&signature,std::env::var("WORMHOLE_NATIVE_BUFFER_TABLES").as_deref()==Ok("1")).map_err(|_|Error::Invalid)?;
        let mut result=[0u32;32];result[0]=layout.parameters.len() as u32;result[1]=layout.user_sgprs;
        for (i,&(kind,start,count)) in layout.parameters.iter().enumerate(){result[i+2]=(kind<<16)|(start<<8)|count;}
        Ok(result)
    }
    pub(crate) fn retail_constant_profile(&self,data:&[u8])->Result<[u32;64]>{
        let signature=crate::containers::root_signature(data).map_err(|_|Error::Invalid)?;
        crate::rootsig::retail_constant_profile(&signature).map_err(|_|Error::Invalid)
    }
    pub(crate) fn retail_root_profile(&self,data:&[u8])->Result<[u32;32]>{
        let signature=crate::containers::root_signature(data).map_err(|why|{
            eprintln!("V07 ROOT_REJECT bytes={} reason={}",data.len(),why);Error::Invalid
        })?;
        let cost=crate::rootsig::retained_root_cost(&signature).map_err(|why|{
            eprintln!("V07 ROOT_REJECT version={} flags=0x{:x} params={} reason={}",signature.version,signature.flags,signature.parameters.len(),why);Error::Invalid
        })?;
        if let Ok(layout)=self.inline_layout(data){
            eprintln!("V07 ROOT_PROFILE executable=inline version={} flags=0x{:x} params={} cost={}",signature.version,signature.flags,signature.parameters.len(),cost);
            return Ok(layout);
        }
        eprintln!("V07 ROOT_PROFILE executable=none version={} flags=0x{:x} params={} static_samplers={} cost={}",signature.version,signature.flags,signature.parameters.len(),signature.static_samplers.len(),cost);
        for (i,p) in signature.parameters.iter().take(64).enumerate(){
            use crate::rootsig::Binding;
            match &p.binding{
                Binding::Table(r)=>{
                    eprintln!("V07 ROOT_PARAMETER index={} visibility={} table_ranges={}",i,p.visibility,r.len());
                    for v in r.iter().take(16){eprintln!("V07 ROOT_RANGE kind={} count={} register={} space={} flags=0x{:x} offset={}",v.kind,v.count,v.register,v.space,v.flags,v.offset);}
                },
                Binding::Constants{register,space,words}=>eprintln!("V07 ROOT_PARAMETER index={} visibility={} constants={} register={} space={}",i,p.visibility,words,register,space),
                Binding::Address{kind,register,space,flags}=>eprintln!("V07 ROOT_PARAMETER index={} visibility={} address_kind={} register={} space={} flags=0x{:x}",i,p.visibility,kind,register,space,flags),
            }
        }
        Ok([0;32])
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
                let align=if kind==2{256}else{4};let minimum=if kind==2{256}else{4};
                if a[2]%align!=0{return Err(Error::Invalid);}
                let pointer=self.resolve_arena_pointer(a[1],a[2],minimum,align)?;
                if pointer.base!=arena.backing.address||pointer.bytes!=minimum{return Err(Error::Invalid);}
                push[i*4..i*4+8].copy_from_slice(&u64::from(pointer.offset).to_le_bytes());
            }
        }
        for (i,a) in args.iter().enumerate(){if a[0]!=43||a[4..].iter().any(|&v|v!=0)||(!used[i]&&a[1..4]!=[0;3]){return Err(Error::Invalid);}}
        Ok((arena.backing.address,push))
    }
    fn plan_timestamp(&self,row:&[u64;7],writes:&mut std::collections::BTreeSet<(u64,u32)>,resolved:&mut usize)->Result<TimestampCommand>{
        let heap=self.query_pools.get(&row[1]).filter(|p|p.timestamp).ok_or(Error::Invalid)?;
        let first=u32::try_from(row[2]).map_err(|_|Error::Invalid)?;
        if first>=heap.count{return Err(Error::Invalid);}
        match row[0]{
            83=>{
                if row[3..]!=[0;4]{return Err(Error::Invalid);}
                writes.insert((row[1],first));
                Ok(TimestampCommand::Write{pool:heap.handle,index:first})
            },
            84=>{
                let count=u32::try_from(row[3]).map_err(|_|Error::Invalid)?;
                let end=first.checked_add(count).filter(|&n|n<=heap.count).ok_or(Error::Invalid)?;
                if count==0||row[5]%8!=0||row[6]!=0{return Err(Error::Invalid);}
                *resolved=resolved.checked_add(count as usize).ok_or(Error::Limit)?;
                if *resolved>65536{return Err(Error::Limit);}
                if (first..end).any(|i|!heap.written[i as usize]&&!writes.contains(&(row[1],i))){return Err(Error::Invalid);}
                let (buffer,offset)=self.transfer_range(row[4],row[5],u64::from(count)*8)?;
                if offset%8!=0{return Err(Error::Invalid);}
                Ok(TimestampCommand::Resolve{pool:heap.handle,first,count,buffer,offset})
            },
            _=>Err(Error::Invalid)
        }
    }
    // Ordered single-DWORD transfer to a registered native buffer. Wire
    // row 87 = [tag, resource, offset, value, 0, 0, 0].
    // This is a native primitive, not an Xbox ABI or CPU pointer.
    fn plan_dword_write(&self,row:&[u64;7])->Result<(vk::Buffer,u64,u32)>{
        if row[0]!=87||row[2]%4!=0||row[4..]!=[0;3]{return Err(Error::Invalid);}
        let value=u32::try_from(row[3]).map_err(|_|Error::Invalid)?;
        let (buffer,offset)=self.transfer_range(row[1],row[2],4)?;
        if offset%4!=0{return Err(Error::Invalid);}
        Ok((buffer,offset,value))
    }
    /// Read-only admission for the complete timestamp/copy sequence before
    /// any segment publishes backing bytes. No GPU work, timeline advance,
    /// or query-written state is produced. Caller serializes later execution.
    pub(crate) fn preflight_timestamp_copies(&self,items:&[[u64;7]])->Result<()>{
        if items.is_empty()||items.len()>6464{return Err(Error::Invalid);}
        let mut writes=std::collections::BTreeSet::new();
        let mut resolved=0usize;let mut copies=0usize;
        for row in items{
            match row[0]{
                83|84=>{self.plan_timestamp(row,&mut writes,&mut resolved)?;},
                87=>{self.plan_dword_write(row)?;},
                60 if row[1..]==[0;6]=>{},
                16 if row[6]==0=>{
                    copies+=1;if copies>4096{return Err(Error::Limit);}
                    let _=self.plan_copy(row[1..6].try_into().map_err(|_|Error::Invalid)?)?;
                },
                _=>return Err(Error::Invalid)
            }
        }
        Ok(())
    }
    fn prepare_ordered_managed(&mut self,items:&[[u64;7]])->Result<()>{
        if items.is_empty()||items.len()>6464{return Err(Error::Invalid);}
        self.prepare_managed(items.iter().flat_map(|r|match r[0]{
            16=>[r[1],r[3]],21 if matches!(r[1],2|4|8|9|13|14|16|17)=>[r[3],0],
            84=>[r[4],0],87=>[r[1],0],_=>[0,0],
        }))
    }
    // Read real argument bytes after the preceding queue segment has
    // retired. Non-host-visible buffers use the existing checked native
    // copy path and a private staging allocation. No guest VA dereference.
    fn indirect_bytes(&mut self,id:u64,offset:u64,bytes:u32)->Result<Vec<u8>>{
        if bytes==0||offset%4!=0||bytes%4!=0||self.heaps.contains_key(&id){return Err(Error::Invalid);}
        self.prepare_managed([id])?;
        self.transfer_range(id,offset,u64::from(bytes))?;
        if self.direct_host_buffer(id){
            self.drain()?;
            return self.read_coherent(id,offset,bytes as usize);
        }
        self.with_xg_staging(bytes,|s,staging|{
            s.copy(id,offset,staging,0,u64::from(bytes))?;
            s.read(staging,0,bytes as usize)
        })
    }
    pub(crate) fn retail_indirect_dispatch(&mut self,batch:u64,args:u64,offset:u64,count:u64,count_offset:u64,
        max_count:u32,stride:u32)->Result<()>{
        if max_count==0||max_count>64||!(12..=4096).contains(&stride)||stride%4!=0||
           offset%4!=0||count_offset%4!=0||(count==0&&count_offset!=0){return Err(Error::Invalid);}
        let limit=self.image_batches.get(&batch).ok_or(Error::Invalid)?.group_limit;
        let bytes=indirect_draw_extent(max_count,stride,12)?;
        self.prepare_managed([args,count])?;
        self.transfer_range(args,offset,u64::from(bytes))?;
        if count!=0{self.transfer_range(count,count_offset,4)?;}
        // Sparse image descriptors retain the existing residency-managed
        // fallback. For uninitialized/invalid resource bindings, preserve
        // the zero-count behavior of the original path.
        let typed=self.image_batches.get(&batch).ok_or(Error::Invalid)?.clone();
        if self.bda&&self.ordered_sparse_views(&[[79,batch,1,1,1,0,0]])?.is_empty()&&
           self.validate_typed_batch(batch,&typed,&ImageWrites::default(),false).is_ok()&&
           std::env::var("WORMHOLE_NATIVE_GPU_INDIRECT").as_deref()!=Ok("0"){
            return self.gpu_indirect_dispatch(typed,args,offset,count,count_offset,max_count,stride);
        }
        let actual=if count==0{max_count}else{
            let data=self.indirect_bytes(count,count_offset,4)?;
            u32::from_le_bytes(data.try_into().map_err(|_|Error::Backend)?).min(max_count)
        };
        if actual==0{
            println!("V07 INDIRECT_COMPUTE_COMPLETED requested={max_count} count=0 executed=0");
            return Ok(());
        }
        let data=self.indirect_bytes(args,offset,indirect_draw_extent(actual,stride,12)?)?;
        let rows=decode_indirect_dispatch(batch,&data,actual,stride,limit)?;
        // Validate every record before issuing any dispatch. Zero-sized
        // groups are specified no-ops, not invented one-group commands.
        if !rows.is_empty(){self.ordered_batch(&rows)?;}
        println!("V07 INDIRECT_COMPUTE_COMPLETED requested={max_count} count={actual} executed={}",rows.len());
        Ok(())
    }
    // Gather only the actual command words. The sanitizer executes before
    // any guest shader, and produces zero-work dispatches on invalid input.
    // The CPU observes only a four-byte completion status.
    fn gpu_indirect_dispatch(&mut self,batch:std::sync::Arc<ImageBatch>,args:u64,offset:u64,
        count:u64,count_offset:u64,max_count:u32,stride:u32)->Result<()>{
        use crate::indirect_compute as indirect;
        self.drain()?;
        if self.indirect_sanitizer.is_none(){
            self.indirect_sanitizer=Some(indirect::Sanitizer::new(&self.device,batch.group_limit)?);
        }
        self.with_xg_staging(indirect::BYTES as u32,|s,scratch|{
            s.prepare_managed([args,count])?;
            let mut rows=Vec::new();
            for i in 0..max_count{
                let at=offset.checked_add(u64::from(i)*u64::from(stride)).ok_or(Error::Invalid)?;
                rows.push([args,at,scratch,indirect::INPUT+12*u64::from(i),12]);
            }
            if count!=0{rows.push([count,count_offset,scratch,0,4]);}
            let native=s.plan_copies(&rows)?;
            // Coherent dedicated scratch is zero-initialized; unused input
            // records are safe to load even when the GPU count is zero.
            let mut header=[0u8;8];
            header[..4].copy_from_slice(&max_count.to_le_bytes());
            header[4..].copy_from_slice(&max_count.to_le_bytes());
            s.write_coherent(scratch,0,&header)?;
            if !s.direct_host_buffer(scratch){return Err(Error::Backend);}
            let buffer=s.range(scratch,0,indirect::BYTES)?.handle;
            let sanitizer=s.indirect_sanitizer.as_ref().ok_or(Error::Backend)?;
            unsafe{sanitizer.bind_buffer(buffer);}
            let (pipeline,layout,set)=sanitizer.handles();
            let policy=s.copy_policy;
            s.submit(|d,cb|{
                Self::record_copies(d,cb,&native,policy);
                unsafe{
                    let transfer=[vk::MemoryBarrier2::default()
                        .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                        .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                        .dst_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                        .dst_access_mask(vk::AccessFlags2::SHADER_READ|vk::AccessFlags2::SHADER_WRITE)];
                    d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&transfer));
                    d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,pipeline);
                    d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::COMPUTE,layout,0,&[set],&[]);
                    d.cmd_dispatch(cb,1,1,1);
                    let ready=[vk::MemoryBarrier2::default()
                        .src_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                        .src_access_mask(vk::AccessFlags2::SHADER_WRITE)
                        .dst_stage_mask(vk::PipelineStageFlags2::DRAW_INDIRECT)
                        .dst_access_mask(vk::AccessFlags2::INDIRECT_COMMAND_READ)];
                    d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&ready));
                    d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,batch.native);
                    batch.batch.bind(cb);
                    let ordered=[vk::MemoryBarrier2::default()
                        .src_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                        .src_access_mask(vk::AccessFlags2::SHADER_WRITE|vk::AccessFlags2::SHADER_READ)
                        .dst_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                        .dst_access_mask(vk::AccessFlags2::SHADER_READ|vk::AccessFlags2::SHADER_WRITE)];
                    for i in 0..max_count{
                        if i!=0{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&ordered));}
                        d.cmd_dispatch_indirect(cb,buffer,indirect::OUTPUT+12*u64::from(i));
                    }
                }
            })?;
            let status=s.read_coherent(scratch,8,4)?;
            let executed=match u32::from_le_bytes(status.try_into().map_err(|_|Error::Backend)?){
                0=>false,1=>return Err(Error::Invalid),2=>true,_=>return Err(Error::Backend),
            };
            if executed{
                for w in batch.batch.snapshot().writes(){
                    if let crate::retail_descriptor::View::Image{resource,writable:true,..}=w.view{
                        s.images.get_mut(&resource.id).ok_or(Error::Backend)?.retail_drawn=false;
                    }
                }
            }
            println!("V07 GPU_INDIRECT_COMPUTE_COMPLETED max_count={max_count} status_bytes=4 native_dispatch=1");
            Ok(())
        })
    }
    // Bounded ordered fallback. The arguments remain live until submission,
    // including the optional GPU-written count. Validate the entire numeric
    // argument stream before invoking the normal graphics resource checks.
    pub(crate) fn retail_indirect_draw(&mut self,request:&crate::vertex_input::DrawRequest,
        depth:Option<(u64,u32)>,extra:&[u64],dynamic:crate::graphics_state::DrawState,table:&[[u64;5]],
        args:u64,offset:u64,count:u64,count_offset:u64,max_count:u32,stride:u32)->Result<()>{
        let record_bytes=if request.index.is_some(){20}else{16};
        let extent=indirect_draw_extent(max_count,stride,record_bytes)?;
        if offset%4!=0||count_offset%4!=0||(count==0&&count_offset!=0)||
            self.heaps.contains_key(&args)||(count!=0&&self.heaps.contains_key(&count)){return Err(Error::Invalid);}
        self.prepare_managed([args,count])?;
        self.transfer_range(args,offset,u64::from(extent))?;
        if count!=0{self.transfer_range(count,count_offset,4)?;}
        let actual=if count==0{max_count}else{
            let bytes=self.indirect_bytes(count,count_offset,4)?;
            u32::from_le_bytes(bytes.try_into().map_err(|_|Error::Backend)?).min(max_count)
        };
        if actual==0{return Ok(());}
        let data=self.indirect_bytes(args,offset,indirect_draw_extent(actual,stride,record_bytes)?)?;
        let draws=decode_indirect_draws(request,&data,actual,stride)?;
        for draw in &draws{self.retail_draw_tables(draw,depth,extra,Some(dynamic),table)?;}
        println!("V07 INDIRECT_GRAPHICS_COMPLETED indexed={} requested={max_count} count={actual} executed={}",request.index.is_some(),draws.len());
        Ok(())
    }
    pub(crate) fn ordered_batch(&mut self,items:&[[u64;7]])->Result<()>{
        self.prepare_ordered_managed(items)?;
        self.ordered_batch_sparse_safe(items).map(|_|())
    }
    fn ordered_sparse_views(&self,items:&[[u64;7]])->Result<Vec<(u64,sparse_images::SparseViewRange,bool)>>{
        let mut views=BTreeSet::new();
        for row in items.iter().filter(|r|r[0]==79){
            let batch=self.image_batches.get(&row[1]).ok_or(Error::Invalid)?;
            for w in batch.batch.snapshot().writes(){
                if let Some((id,range))=self.sparse_descriptor_range(w.view)?{
                    // Filtering was verified during immutable table capture.
                    views.insert((id,range,false));
                    if views.len()>64{return Err(Error::Limit);}
                }
            }
        }
        Ok(views.into_iter().collect())
    }
    fn ordered_batch_sparse_safe(&mut self,items:&[[u64;7]])->Result<u64>{
        let views=self.ordered_sparse_views(items)?;
        if views.is_empty(){return self.ordered_batch_inner(items,false);}
        self.with_sparse_sampled_views(&views,|s,_|s.ordered_batch_inner(items,false))
    }
    fn image_physical_access(&self,id:u64,write:bool,out:&mut Vec<crate::hazards::Access>)->Result<bool>{
        // Optimal tiling does not expose a portable byte offset for each
        // mip/plane. Use the complete bound allocation/placed extent.
        if out.len()>=8192{return Ok(false);}
        let image=self.images.get(&id).ok_or(Error::Invalid)?;
        let (offset,bytes)=image.physical_extent();
        out.try_reserve(1).map_err(|_|Error::Limit)?;
        out.push(crate::hazards::Access::new(image.memory.as_raw(),offset,bytes,write).ok_or(Error::Backend)?);
        Ok(true)
    }
    fn image_transfer_accesses(&self,row:[u64;6],out:&mut Vec<crate::hazards::Access>)->Result<bool>{
        let [op,id,a,b,c,e]=row;
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        match op{
            1=>self.image_physical_access(id,true,out),
            5|7|10|15|18=>{
                Ok(self.image_physical_access(a,false,out)?&&self.image_physical_access(id,true,out)?)
            },
            2|4|8|9|13|14|16|17=>{
                let upload=matches!(op,4|9|14|17);
                let bytes=match op{
                    8|9=>c.checked_mul(img.texel).ok_or(Error::Invalid)?,
                    16|17=>{let rect=CopyRect::unpack(e);img.copy_shape(rect.w,rect.h,c&0xffff_ffff)?.0},
                    13|14=>{
                        let (_,slice,height)=img.plane_slice(e)?;
                        img.copy_shape(slice.width,height,c)?.0
                    },
                    _=>c.checked_mul(u64::from(img.height)*u64::from(img.depth)-1).and_then(|v|v.checked_add(u64::from(img.width)*img.texel)).ok_or(Error::Invalid)?,
                };
                Ok(self.image_physical_access(id,upload,out)?&&self.physical_accesses(a,b,bytes,!upload,out)?)
            },
            _=>Err(Error::Invalid),
        }
    }
    fn ordered_accesses(&self,items:&[[u64;7]])->Result<Option<Vec<crate::hazards::Access>>>{
        use crate::retail_descriptor::View;
        if items.iter().any(|r|r[0]==38){return Ok(None);}
        let mut out=Vec::new();
        for row in items{
            let complete=match row[0]{
                16=>self.physical_accesses(row[1],row[2],row[5],false,&mut out)?&&self.physical_accesses(row[3],row[4],row[5],true,&mut out)?,
                21=>self.image_transfer_accesses(row[1..].try_into().unwrap(),&mut out)?,
                79=>{
                    let batch=self.image_batches.get(&row[1]).ok_or(Error::Invalid)?;
                    if !batch.logical_addressing{return Ok(None);}
                    for w in batch.batch.snapshot().writes(){
                        let ok=match w.view{
                            View::Sampler{..}=>true,
                            View::Uniform{resource,offset,bytes,..}=>{
                                if resource.id==row[1]&&self.inline_constant_buffers.contains_key(&resource.id){
                                    // Immutable private backing cannot alias any guest operation.
                                    true
                                }else{self.physical_accesses(resource.id,offset,bytes,false,&mut out)?}
                            },
                            View::Image{resource,writable,..}=>self.image_physical_access(resource.id,writable,&mut out)?,
                        };
                        if !ok{return Ok(None);}
                    }
                    true
                },
                _=>return Err(Error::Invalid),
            };
            if !complete{return Ok(None);}
        }
        Ok(Some(out))
    }
    // Two contiguous groups, one copy run and one immutable logical
    // descriptor-compute run. Keep explicit barriers, image transitions,
    // device pointers, sparse/tile aliases and interleaved runs serialized.
    // The returned index is in the fully preflighted OrderedGroup list.
    fn mixed_lane_split(&self,items:&[[u64;7]])->Result<Option<usize>>{
        if self.copy_lane.is_none()||items.len()<2||!items.iter().all(|r|matches!(r[0],16|79)){
            return Ok(None);
        }
        let first=items[0][0];
        let Some(split)=items.iter().position(|r|r[0]!=first)else{return Ok(None);};
        if items[split..].iter().any(|r|r[0]==first){return Ok(None);}
        if items.iter().filter(|r|r[0]==16).any(|r|[r[1],r[3]].iter().any(|id|
            self.sparse.contains_key(id)||self.tile_views.contains_key(id))){return Ok(None);}
        let (Some(mut a),Some(mut b))=(self.ordered_accesses(&items[..split])?,self.ordered_accesses(&items[split..])?)else{return Ok(None);};
        a.sort_unstable_by_key(|r|(r.backing,r.start,r.end));
        b.sort_unstable_by_key(|r|(r.backing,r.start,r.end));
        if crate::hazards::overlap(&a,&b){return Ok(None);}
        Ok(Some(if first==16{1}else{split}))
    }
    pub(crate) fn ordered_compute_async(&mut self,items:&[[u64;7]])->Result<u64>{
        // Same ABI and ordered queue, now with immutable descriptor dispatch
        // and image transfers. Draw pools, inline table mutation, query
        // publication and presentation are intentionally not admitted.
        if items.is_empty()||items.len()>6464||!items.iter().all(|r|match r[0]{
            16|38|79=>true,
            21=>matches!(r[1],1|2|4|5|7|8|9|10|13|14|15),
            _=>false,
        }){return Err(Error::Invalid);}
        self.prepare_ordered_managed(items)?;
        let views=self.ordered_sparse_views(items)?;
        if !views.is_empty(){
            // Safe compatibility fallback: the public ticket is already
            // completed. Do not feed sparse aliases into dense hazard tracking
            // or release residency before a primary/copy-lane join.
            let ticket=self.with_sparse_sampled_views(&views,|s,_|s.ordered_batch_inner(items,false))?;
            println!("CORE SPARSE_DESCRIPTOR_SYNC_FALLBACK ticket={ticket} views={}",views.len());
            return Ok(ticket);
        }
        self.pending_access.reserve().map_err(|_|Error::Limit)?;
        let accesses=self.ordered_accesses(items)?;
        let ticket=self.ordered_batch_inner(items,true)?;
        self.record_async_access(ticket,accesses);
        for row in items.iter().filter(|r|r[0]==79){
            self.image_batches.get(&row[1]).ok_or(Error::Backend)?.last_use.store(ticket,std::sync::atomic::Ordering::Relaxed);
        }
        Ok(ticket)
    }
    fn record_ordered_groups(d:&Device,cb:vk::CommandBuffer,native:&[OrderedGroup],policy:CopyPolicy){
            for (i,group) in native.iter().enumerate(){
                if i!=0 || matches!(group,OrderedGroup::GlobalBarrier|OrderedGroup::Typed(..)){
                    let barriers=[vk::MemoryBarrier2::default()
                        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                        .src_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)
                        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                        .dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
                    unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));}
                }
                match group{
                    OrderedGroup::Typed(b,g)=>unsafe{b.batch.dispatch(cb,b.native,*g).expect("preflighted pipeline and group dimensions");},
                    OrderedGroup::GlobalBarrier=>{},
                    OrderedGroup::WriteDword(buffer,offset,value)=>unsafe{d.cmd_fill_buffer(cb,*buffer,*offset,4,*value);},
                    OrderedGroup::Timestamp(TimestampCommand::Write{pool,index})=>unsafe{
                        d.cmd_reset_query_pool(cb,*pool,*index,1);
                        d.cmd_write_timestamp2(cb,vk::PipelineStageFlags2::ALL_COMMANDS,*pool,*index);
                    },
                    OrderedGroup::Timestamp(TimestampCommand::Resolve{pool,first,count,buffer,offset})=>unsafe{
                        d.cmd_copy_query_pool_results(cb,*pool,*first,*count,*buffer,*offset,8,
                            vk::QueryResultFlags::TYPE_64|vk::QueryResultFlags::WAIT);
                    },
                    OrderedGroup::Copy(p)=>Self::record_copies(d,cb,p,policy),
                    OrderedGroup::Image(p)=>Self::record_images(d,cb,p),
                    OrderedGroup::Compute(p)=>Self::record_compute(d,cb,p),
                }
            }
    }
    // Shared resource validation for direct and GPU-generated dispatches.
    fn validate_typed_batch(&self,batch_id:u64,batch:&ImageBatch,initialized:&ImageWrites,asynchronous:bool)->Result<()>{
        for w in batch.batch.snapshot().writes(){
            if matches!(w.view,crate::retail_descriptor::View::Sampler{..}){continue;}
            if let crate::retail_descriptor::View::Uniform{resource,offset,bytes,..}=w.view{
                if resource.id==batch_id{
                    let b=self.inline_constant_buffers.get(&resource.id).ok_or(Error::Invalid)?;
                    if offset!=0||bytes!=4||b.size!=4||resource.generation!=1{return Err(Error::Backend);}
                    continue;
                }
                let placed=self.placed.get(&resource.id).ok_or(Error::Invalid)?;
                if offset.checked_add(bytes).is_none_or(|end|end>placed.size)||std::sync::Arc::strong_count(&placed.pin)<2{return Err(Error::Backend);}
                continue;
            }
            if let Some((id,range))=self.sparse_descriptor_range(w.view)?{
                if asynchronous||!self.sparse_descriptor_protected(id,range)?{return Err(Error::Invalid);}
                continue;
            }
            let crate::retail_descriptor::View::Image{resource,first_mip,mips,first_layer,layers,..}=w.view else{return Err(Error::Invalid)};
            let image=self.images.get(&resource.id).ok_or(Error::Invalid)?;
            if image.dimension.is_line(){
                for layer in first_layer..first_layer+layers{for mip in first_mip..first_mip+mips{
                    let sub=layer*image.dimension.mips()+mip;
                    if !initialized.coverage(image,resource.id,sub).is_some_and(|r|r.covers(0,(image.width>>mip).into())){return Err(Error::Invalid);}
                }}
            }else if !image.initialized&&!initialized.whole.contains(&resource.id){return Err(Error::Invalid);}
        }
        Ok(())
    }
    fn ordered_batch_inner(&mut self,items:&[[u64;7]],asynchronous:bool)->Result<u64>{
        if items.is_empty()||items.len()>6464{return Err(Error::Invalid);}
        let draws=items.iter().filter(|r|r[0]==21&&matches!(r[1],6|12)).count();
        if draws!=0{if asynchronous{return Err(Error::Invalid);}self.prepare_retail_draw_batch()?;}
        enum Plan{
            Typed(std::sync::Arc<ImageBatch>,[u32;3]),
            Timestamp(TimestampCommand),
            WriteDword(vk::Buffer,u64,u32),
            GlobalBarrier,
            Copy(Vec<NativeCopy>),
            Compute(Vec<[u64;3]>,Vec<RootData>,usize),
            Image(Vec<ImageCommand>),
        }
        let mut plans=Vec::new();
        plans.try_reserve_exact(items.len()).map_err(|_|Error::Limit)?;
        let mut table_uploads=BTreeMap::new();
        let mut initialized=ImageWrites::default();
        let mut timestamp_writes=std::collections::BTreeSet::<(u64,u32)>::new();
        let mut resolved_queries=0usize;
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
                79=>{
                    if computes+group.len()>64{return Err(Error::Invalid);}
                    for row in group{
                        let batch=self.image_batches.get(&row[1]).ok_or(Error::Invalid)?;
                        if row[5..]!=[0;2]{return Err(Error::Invalid);}
                        let mut groups=[0u32;3];
                        for i in 0..3{
                            groups[i]=row[2+i].try_into().map_err(|_|Error::Invalid)?;
                            if groups[i]==0||groups[i]>batch.group_limit[i]{return Err(Error::Invalid);}
                        }
                        self.validate_typed_batch(row[1],batch,&initialized,asynchronous)?;
                        plans.push(Plan::Typed(batch.clone(),groups));
                    }
                    computes+=group.len();
                },
                87=>{
                    if asynchronous{return Err(Error::Invalid);}
                    for row in group{
                        let (buffer,offset,value)=self.plan_dword_write(row)?;
                        plans.push(Plan::WriteDword(buffer,offset,value));
                    }
                },
                83|84=>{
                    if asynchronous{return Err(Error::Invalid);}
                    for row in group{
                        plans.push(Plan::Timestamp(self.plan_timestamp(row,&mut timestamp_writes,&mut resolved_queries)?));
                    }
                },
                60=>{
                    if group.iter().any(|r|r[1..]!=[0;6]){return Err(Error::Invalid);}
                    // Adjacent global cache operations have no intervening work.
                    plans.push(Plan::GlobalBarrier);
                },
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
                    images+=group.iter().filter(|r|r[1]!=11).count();if images>256{return Err(Error::Invalid);}
                    let values:Vec<[u64;6]>=group.iter().map(|r|r[1..].try_into().unwrap()).collect();
                    plans.push(Plan::Image(self.plan_images(&values,&mut initialized)?));
                },
                _=>return Err(Error::Invalid),
            }
            start=end;
        }
        let (expected,bank)=if asynchronous{
            self.reserve_submission_bank()?
        }else{self.drain()?;(0,0)};
        let native=plans.into_iter().map(|plan|match plan{
            Plan::Typed(batch,groups)=>Ok(OrderedGroup::Typed(batch,groups)),
            Plan::GlobalBarrier=>Ok(OrderedGroup::GlobalBarrier),
            Plan::Timestamp(cmd)=>Ok(OrderedGroup::Timestamp(cmd)),
            Plan::WriteDword(buffer,offset,value)=>Ok(OrderedGroup::WriteDword(buffer,offset,value)),
            Plan::Copy(p)=>Ok(OrderedGroup::Copy(p)),
            Plan::Image(p)=>Ok(OrderedGroup::Image(p)),
            Plan::Compute(p,a,base)=>Ok(OrderedGroup::Compute(self.prepare_compute(&p,a,bank+base)?)),
        }).collect::<Result<Vec<_>>>()?;
        let table_buffer=if table_uploads.is_empty(){None}else{Some(self.arena.as_ref().ok_or(Error::Backend)?.backing.handle)};
        let policy=self.copy_policy;
        let split=if asynchronous&&table_buffer.is_none(){self.mixed_lane_split(items)?}else{None};
        let ticket=if let Some(split)=split{
            let ticket=self.enqueue_joined(
                |d,cb|Self::record_ordered_groups(d,cb,&native[..split],policy),
                |d,cb|Self::record_ordered_groups(d,cb,&native[split..],policy))?;
            println!("CORE MIXED_LANE_JOIN ticket={ticket} first={split} second={}",native.len()-split);
            ticket
        }else{
            self.enqueue(|d,cb|{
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
            Self::record_ordered_groups(d,cb,&native,policy);
        })?
        };
        if asynchronous{
            if ticket!=expected{return Err(Error::Backend);}
            let unretired=ticket-self.progress.completed.ok_or(Error::Backend)?;
            println!("V07 COMPUTE_ASYNC ticket={ticket} bank={bank} unretired={unretired} dispatches={computes}");
        }else{self.drain()?;}
        for &(id,index) in &timestamp_writes{
            self.query_pools.get_mut(&id).ok_or(Error::Backend)?.written[index as usize]=true;
        }
        if !timestamp_writes.is_empty()||resolved_queries!=0{
            println!("V07 ORDERED_TIMESTAMP_COMPLETED written={} resolved={resolved_queries}",timestamp_writes.len());
        }
        let mut typed_dispatches=0;
        for row in items{
            match row[0]{
                21=>self.update_retail_provenance(std::iter::once(row[1..].try_into().unwrap()))?,
                79=>{
                    let batch=self.image_batches.get(&row[1]).ok_or(Error::Backend)?;
                    for w in batch.batch.snapshot().writes(){
                        if let crate::retail_descriptor::View::Image{resource,writable:true,..}=w.view{
                            self.images.get_mut(&resource.id).ok_or(Error::Backend)?.retail_drawn=false;
                        }
                    }
                    typed_dispatches+=1;
                },
                _=>{}
            }
        }
        if typed_dispatches!=0{
            if asynchronous{println!("CORE IMAGE_TABLE_DISPATCH_ISSUED count={typed_dispatches} ticket={ticket}");}
            else{println!("V07 IMAGE_TABLE_DISPATCH_COMPLETED count={typed_dispatches}");}
        }
        initialized.commit(&mut self.images)?;
        if !table_uploads.is_empty(){
            println!("V06 TABLE_BATCH_UPLOAD snapshots={} bytes={} extra_submissions=0",table_uploads.len(),table_uploads.len()*32);
        }
        let resolves=items.iter().filter(|r|r[0]==21&&r[1]==7).count();
        if resolves!=0{
            if asynchronous{println!("CORE MSAA_RESOLVE_ISSUED count={resolves} ticket={ticket}");}
            else{println!("V07 MSAA_RESOLVE_COMPLETED count={resolves}");}
        }
        if draws!=0{println!("V07 RETAIL_DRAW_COMPLETED count={draws}");}
        println!("V06 MIXED_NATIVE groups={} dispatches={computes} copies={copies} image_ops={images} submissions=1",native.len());
        Ok(ticket)
    }
    pub(crate) fn present(&mut self,id:u64,token:u64)->Result<()>{
        let image=self.images.get(&id).filter(|i|i.dimension==Plane&&i.depth==1&&i.samples==1&&i.initialized&&i.format==vk::Format::R8G8B8A8_UNORM).ok_or(Error::Invalid)?;
        let (source,width,height,retail_drawn)=(image.handle,image.width,image.height,image.retail_drawn);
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
            if presented?{if retail_drawn{println!("V07 RETAIL_DRAW_PRESENTED image={id}");}return Ok(());}
            }
            eprintln!("MVP WSI out of date after bounded retry");Err(Error::Backend)
        })();
        self.presenter=Some(presenter);result
    }

    pub(crate) fn retail_image_key(
        &self,id:u64,access:u32
    )->Result<crate::descriptor::Key>{
        let image=self.images.get(&id).ok_or(Error::Invalid)?;

        let required=match access{
            1=>vk::ImageUsageFlags::SAMPLED,
            2=>vk::ImageUsageFlags::STORAGE,
            _=>return Err(Error::Invalid),
        };

        if image.dimension!=Plane||image.depth!=1||image.samples!=1||image.format!=vk::Format::R8G8B8A8_UNORM||
            !image.usage.contains(required)||
            image.view==vk::ImageView::null(){
            return Err(Error::Invalid);
        }

        crate::descriptor::retail_rgba8_key(
            id,image.width,image.height
        ).map_err(|_|Error::Invalid)
    }

    // Extended view contract: validate the actual resource usage, numeric
    // format, aspect, dimensionality and swizzle. The registry owns genuine
    // Vulkan views until the image is destroyed; no descriptor is executed yet.
    pub(crate) fn retail_native_view(&mut self,id:u64,access:u32,dxgi:u32,mapping:u32,kind:u32,range:Option<(u32,u32)>,mip:(u32,u32))->Result<crate::descriptor::Key>{
        use crate::descriptor::{retail_color_encoding,retail_native_view_range_key,retail_view_selectors};
        if self.sparse_images.contains_key(&id){return self.register_sparse_sampled_view(id,access,dxgi,mapping,kind,range,mip);}
        let image=self.images.get(&id).ok_or(Error::Invalid)?;
        let required=match access{1=>vk::ImageUsageFlags::SAMPLED,2=>vk::ImageUsageFlags::STORAGE,_=>return Err(Error::Invalid)};
        let (base,count)=range.unwrap_or((0,image.depth));
        if count==0||base.checked_add(count).is_none_or(|end|end>image.depth)||
            !image.usage.contains(required)||
            mip.1==0||mip.0.checked_add(mip.1).is_none_or(|end|end>image.dimension.mips())||(access==2&&mip.1!=1)||
            !matches!((kind,image.dimension,image.samples),(8|12,Line{..},1)|(9|11|13|16,Plane|MipPlane{..},1)|(10,Volume,1)|(14|15,Plane,2|4|8))||
            (matches!(kind,8|9|14)&&(image.depth!=1||base!=0||count!=1))||
            (kind==10&&(base!=0||count!=image.depth))||
            (matches!(kind,11|16)&&(base%6!=0||count%6!=0||(kind==11&&count!=6)||image.width!=image.height||access!=1))||
            (kind==16&&!self.cube_array)||
            (access==2&&(image.samples!=1||mapping!=5768)){return Err(Error::Invalid);}
        let aspects=Self::depth_aspects(image.format);
        let (aspect,code,channels)=if aspects==vk::ImageAspectFlags::COLOR{
            let (format,_)=self.image_format(dxgi,vk::FormatFeatureFlags::empty())?;
            if format!=image.format{return Err(Error::Invalid);}
            let (code,n)=retail_color_encoding(dxgi).ok_or(Error::Invalid)?;
            // Logical Vulkan channels are RGBA, including BGR storage formats.
            let ch=match n{1=>[4,0,0,1],2=>[4,5,0,1],3=>[4,5,6,1],4=>[4,5,6,7],_=>return Err(Error::Invalid)};
            (aspects,code,ch)
        }else{
            if access!=1{return Err(Error::Invalid);}
            match (image.format,dxgi){
                (vk::Format::D32_SFLOAT_S8_UINT,21)|(vk::Format::D32_SFLOAT,41)=>(vk::ImageAspectFlags::DEPTH,22,[4,0,0,1]),
                (vk::Format::D16_UNORM,56)=>(vk::ImageAspectFlags::DEPTH,7,[4,0,0,1]),
                (vk::Format::D24_UNORM_S8_UINT,46)=>(vk::ImageAspectFlags::DEPTH,141,[4,0,0,1]),
                (vk::Format::D32_SFLOAT_S8_UINT,22)|(vk::Format::D24_UNORM_S8_UINT,47)=>(vk::ImageAspectFlags::STENCIL,5,[0,4,0,1]),
                _=>return Err(Error::Invalid),
            }
        };
        // Native A8 stores alpha in the Vulkan A component, but GFX10's
        // single physical 8_UNORM component is X. Keep both mappings
        // distinct, including caller-selected constants and alpha replication.
        if dxgi==65&&access!=1{return Err(Error::Invalid);}
        let sw=retail_view_selectors(mapping,if dxgi==65{[0,0,0,7]}else{channels}).map_err(|_|Error::Invalid)?;
        // BGR metadata uses physical channel ordering, while VkImageView
        // component mapping uses logical RGBA. Keep these separate.
        let mut encoded=if dxgi==65{retail_view_selectors(mapping,[0,0,0,4]).map_err(|_|Error::Invalid)?}else{sw};
        if matches!(dxgi,86|87|91){for c in &mut encoded{*c=match *c{4=>6,6=>4,x=>x};}}
        let mut key=retail_native_view_range_key(id,image.width,image.height,image.depth,image.samples,kind,code,encoded,base,count).map_err(|_|Error::Invalid)?;
        if image.dimension.is_line()||image.dimension.is_mip_plane(){key[6]=mip.0 | ((mip.1-1)<<16);}
        if image.retail_views.contains_key(&(key,access)){return Ok(key);}
        if image.retail_views.len()>=256{return Err(Error::Limit);}
        let component=|n:u32|match n{0=>vk::ComponentSwizzle::ZERO,1 if aspects!=vk::ImageAspectFlags::COLOR=>vk::ComponentSwizzle::A,1=>vk::ComponentSwizzle::ONE,4=>vk::ComponentSwizzle::R,5=>vk::ComponentSwizzle::G,6=>vk::ComponentSwizzle::B,7=>vk::ComponentSwizzle::A,_=>unreachable!()};
        let mapping=if access==2{vk::ComponentMapping::default()}else{vk::ComponentMapping{r:component(sw[0]),g:component(sw[1]),b:component(sw[2]),a:component(sw[3])}};
        let ty=match kind{8=>vk::ImageViewType::TYPE_1D,12=>vk::ImageViewType::TYPE_1D_ARRAY,10=>vk::ImageViewType::TYPE_3D,11=>vk::ImageViewType::CUBE,16=>vk::ImageViewType::CUBE_ARRAY,13|15=>vk::ImageViewType::TYPE_2D_ARRAY,_=>vk::ImageViewType::TYPE_2D};
        let packed_uav=image.packed_storage&&access==2;
        let view_format=if packed_uav{vk::Format::R16_UINT}else{image.format};
        let mut usage=vk::ImageViewUsageCreateInfo::default().usage(required);
        let view=unsafe{self.device.create_image_view(&vk::ImageViewCreateInfo::default().image(image.handle).view_type(ty)
            .format(view_format).components(mapping).subresource_range(Self::image_range().base_mip_level(mip.0).level_count(mip.1).base_array_layer(if image.dimension==Volume{0}else{base}).layer_count(if image.dimension==Volume{1}else{count}).aspect_mask(aspect)).push_next(&mut usage),None)?};
        // Packed UAV metadata is real, but typed shader execution needs
        // explicit pack/unpack lowering. Do not expose it as a normalized UAV.
        let native_sampled_mips=image.dimension.is_mip_plane()&&image.typed_backing.is_none()&&
            image.linear_backing.is_none()&&access==1;
        let descriptor=if !packed_uav && (!image.dimension.is_mip_plane()||native_sampled_mips) && image.samples==1 && aspects==vk::ImageAspectFlags::COLOR && matches!(kind,8|9|12|13) {
            use crate::retail_descriptor::{View,Resource,Dimension};
            Some(View::Image{resource:Resource{id,generation:id},dimension:if image.dimension.is_line(){Dimension::D1}else{Dimension::D2},
                writable:access==2,arrayed:matches!(kind,12|13),format:image.format.as_raw() as u32,
                first_mip:mip.0,mips:mip.1,total_mips:image.dimension.mips(),first_layer:base,layers:count,total_layers:image.depth})
        }else{None};
        self.images.get_mut(&id).expect("live image").retail_views.insert((key,access),std::sync::Arc::new(RegisteredView{handle:view,descriptor}));
        if dxgi==65{println!("V07 A8_SRV_REGISTER physical={encoded:?} vulkan={sw:?}");}
        println!("V07 NATIVE_VIEW_REGISTER format={dxgi} kind={kind} access={access} samples={} id={id}",self.images[&id].samples);
        println!("V07 NATIVE_LAYER_VIEW format={dxgi} kind={kind} access={access} base={base} count={count}");
        Ok(key)
    }

    fn resolve_graphics_sampled_view(&self,key:&crate::descriptor::Key)->Option<crate::retail_vk_descriptor::Resolved<RegisteredView>> {
        if self.sparse_images.contains_key(&u64::from(key[0])){return self.resolve_sparse_sampled_view(key);}
        let image=self.images.get(&u64::from(key[0]))?;
        if image.dimension.is_mip_plane(){
            if image.microtile||image.typed_backing.is_some()||image.linear_backing.is_some(){return None;}
            let pin=image.retail_views.get(&(*key,1))?;
            return Some(crate::retail_vk_descriptor::Resolved{view:pin.descriptor?,
                native:crate::retail_vk_descriptor::NativeView::Image(pin.handle),pin:pin.clone()});
        }
        self.resolve_descriptor_view(key,1)
    }
    fn resolve_descriptor_view(&self,key:&crate::descriptor::Key,access:u32)->Option<crate::retail_vk_descriptor::Resolved<RegisteredView>> {
        let image=self.images.get(&u64::from(key[0]))?;
        // Addressed tiled images are not coherent with guest CPU memory
        // during shader execution. Descriptor registration is not admission.
        if image.microtile||image.dimension.is_mip_plane(){return None;}
        let pin=image.retail_views.get(&(*key,access))?;
        Some(crate::retail_vk_descriptor::Resolved{view:pin.descriptor?,native:crate::retail_vk_descriptor::NativeView::Image(pin.handle),pin:pin.clone()})
    }
    pub(crate) fn resolve_retail_image(
        &self,key:&crate::descriptor::Key,access:u32
    )->Result<u64>{
        let id=u64::from(key[0]);
        if self.images.get(&id).is_some_and(|img|img.microtile||img.dimension.is_mip_plane()||(img.packed_storage&&access==2)){return Err(Error::Invalid);}
        if let Some(view)=self.resolve_descriptor_view(key,access){return Ok(view.view.resource().id);}
        if self.images.get(&id).is_some_and(|img|img.retail_views.contains_key(&(*key,access))){return Ok(id);}
        if self.retail_image_key(id,access)?!=*key{
            return Err(Error::Invalid);
        }

        Ok(id)
    }

    pub(crate) fn image_destroy(&mut self,id:u64)->Result<()>{
        if self.depth_storage_pairs.values().any(|r|r.image==id){return Err(Error::Invalid);}
        if self.pending_graphics_heap.as_ref().is_some_and(|draw|draw.colors.contains(&id)||draw.depth==Some(id)){return Err(Error::Invalid);}
        let img=self.images.get(&id).ok_or(Error::Invalid)?;
        if img.retail_views.values().any(|view|std::sync::Arc::strong_count(view)>1){return Err(Error::Invalid);}
        if let Some((pool,offset,size))=img.placement{
            let h=self.image_heaps.get(&pool).ok_or(Error::Backend)?;
            if h.ranges.get(&offset).copied()!=Some((offset+size,id)){return Err(Error::Backend);}
        }
        let (offset,bytes)=img.physical_extent();
        let access=crate::hazards::Access::new(img.memory.as_raw(),offset,bytes,true).ok_or(Error::Backend)?;
        let last=self.pending_access.conflict(access);
        if let Some(ticket)=last{
            // Shared and independent placed images keep their heap range
            // until the last GPU access retires, just like committed images
            // keep their physical allocation. Destruction revokes the ID
            // immediately; a later overlapping placement waits precisely.
            self.retired_images.try_reserve(1).map_err(|_|Error::Limit)?;
            let img=self.images.remove(&id).ok_or(Error::Backend)?;
            let at=self.retired_images.partition_point(|(n,_)|*n<=ticket);
            self.retired_images.insert(at,(ticket,img));
            self.core_stats.retire_requests=self.core_stats.retire_requests.saturating_add(1);
            println!("CORE IMAGE_DEFERRED_RETIRE id={id} ticket={ticket}");
            return Ok(());
        }
        let img=self.images.remove(&id).ok_or(Error::Backend)?;
        self.free_image(img)
    }
    fn free_image(&mut self,img:Image)->Result<()>{
        unsafe{for view in img.retail_views.values(){self.device.destroy_image_view(view.handle,None);}self.device.destroy_image_view(img.view,None);self.device.destroy_image(img.handle,None);}
        if let Some((pool,offset,_))=img.placement{
            let h=self.image_heaps.get_mut(&pool).ok_or(Error::Backend)?;
            h.ranges.remove(&offset);
            if img.allocated!=0{
                unsafe{self.device.free_memory(img.memory,None);}
                self.allocated-=img.allocated;self.heap_usage[img.heap]-=img.allocated;
            }
            self.release_image_heap_if_unused(pool)
        }else{
            unsafe{self.device.free_memory(img.memory,None);}
            self.logical-=img.logical;self.allocated-=img.allocated;self.heap_usage[img.heap]-=img.allocated;Ok(())
        }
    }
    pub(crate) fn raytrace_prebuild(&self,count:u32,stride:u64)->Result<crate::raytrace::Sizes>{
        self.raytrace.as_ref().ok_or(Error::Invalid)?.sizes(count,stride)
    }
    // Immutable properties of the physical queue family used by every logical queue.
    // No queue drain, timestamp submission or CPU clock substitution is required.
    pub(crate) fn queue_timestamp_frequency(&self)->Result<Option<u64>>{
        let families=unsafe{self.instance.get_physical_device_queue_family_properties(self.physical)};
        let family=families.get(self.family as usize).ok_or(Error::Backend)?;
        let props=unsafe{self.instance.get_physical_device_properties(self.physical)};
        let period=props.limits.timestamp_period;
        let frequency=timestamp_frequency_hz(period,family.timestamp_valid_bits);
        if let Some(hz)=frequency{
            println!("V07 QUEUE_TIMESTAMP_FREQUENCY family={} valid_bits={} period_ns={} hz={hz}",
                self.family,family.timestamp_valid_bits,period);
        }
        Ok(frequency)
    }
    // Query pools are device-owned objects; allocation does not imply a
    // query has been recorded, completed or made available for readback.
    pub(crate) fn query_heap_create(&mut self,kind:u32,count:u32,node:u32)->Result<u64>{
        if node>1||count==0||count>65536{return Err(Error::Invalid);}
        let total=self.query_count.checked_add(count).ok_or(Error::Limit)?;
        if total>1048576||self.query_pools.len()>=256{return Err(Error::Limit);}
        let families=unsafe{self.instance.get_physical_device_queue_family_properties(self.physical)};
        let family=families.get(self.family as usize).ok_or(Error::Backend)?;
        let ty=match kind{
            0 if family.queue_flags.contains(vk::QueueFlags::GRAPHICS)=>vk::QueryType::OCCLUSION,
            1|5 if family.timestamp_valid_bits!=0=>vk::QueryType::TIMESTAMP,
            _=>return Err(Error::Invalid),
        };
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let mut written=Vec::new();
        written.try_reserve_exact(count as usize).map_err(|_|Error::Limit)?;
        written.resize(count as usize,false);
        let pool=unsafe{self.device.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(ty).query_count(count),None)?};
        self.query_pools.insert(id,QueryPool{handle:pool,count,timestamp:ty==vk::QueryType::TIMESTAMP,written});self.query_count=total;self.next=next;
        println!("V07 QUERY_POOL_CREATE id={id} type={kind} count={count} timestamp_bits={}",family.timestamp_valid_bits);
        Ok(id)
    }
    pub(crate) fn query_heap_destroy(&mut self,id:u64)->Result<()>{
        if !self.query_pools.contains_key(&id){return Err(Error::Invalid);}
        self.drain()?;
        let pool=self.query_pools.remove(&id).ok_or(Error::Backend)?;
        unsafe{self.device.destroy_query_pool(pool.handle,None);}
        self.query_count-=pool.count;println!("V07 QUERY_POOL_DESTROY id={id}");Ok(())
    }
    pub(crate) fn raytrace_guest_prebuild(&self,count:u32,stride:u64,flags:u32,opaque:bool)->Result<crate::raytrace::Sizes>{
        self.raytrace.as_ref().ok_or(Error::Invalid)?.sizes_for(count,stride,flags,opaque)
    }
    fn raytrace_range(&self,id:u64,size:u64)->Result<crate::raytrace::Range>{
        if self.blas.contains_key(&id){return Err(Error::Invalid);}
        let b=self.range(id,0,size)?;
        if b.arena_slot.is_some()||b.offset!=0||b.address==0{return Err(Error::Invalid);}
        Ok(crate::raytrace::Range{buffer:b.handle,address:b.address,bytes:b.size})
    }
    pub(crate) fn raytrace_build(&mut self,vertex:u64,result:u64,scratch:u64,count:u32,stride:u64)->Result<u64>{
        if vertex==result||vertex==scratch||result==scratch||self.blas.len()>=128{return Err(Error::Invalid);}
        let engine=self.raytrace.as_ref().ok_or(Error::Invalid)?.clone();
        let sizes=engine.sizes(count,stride)?;
        let v=self.raytrace_range(vertex,crate::raytrace::vertex_bytes(count,stride)?)?;
        let r=self.raytrace_range(result,sizes.result)?;
        let s=self.raytrace_range(scratch,sizes.scratch)?;
        // Preflight every range before creating a Vulkan object or submitting.
        let build=engine.prepare(&self.device,v,r,s,count,stride,sizes)?;
        if let Err(e)=self.submit(|d,cb|build.record(d,cb)){
            // A submitted command may still reference the temporary query/AS.
            unsafe{let _=self.device.device_wait_idle();}
            return Err(e);
        }
        let (blas,compacted)=build.finish(&self.device)?;
        self.blas.insert(result,blas);
        println!("V07 NATIVE_BLAS_BUILD result_bytes={} scratch_bytes={} compacted_bytes={compacted} primitives={count}",sizes.result,sizes.scratch);
        Ok(compacted)
    }
    pub(crate) fn raytrace_destroy(&mut self,id:u64)->Result<()>{
        self.drain()?;
        drop(self.blas.remove(&id).ok_or(Error::Invalid)?);
        Ok(())
    }
    pub(crate) fn raytrace_control(&mut self)->Result<()>{
        if self.raytrace.is_none()||self.arena_capacity.is_some(){return Err(Error::Invalid);}
        let sizes=self.raytrace_prebuild(1,12)?;
        if !matches!(self.raytrace_prebuild(0,12),Err(Error::Invalid))||
           !matches!(self.raytrace_prebuild(1,8),Err(Error::Invalid)){return Err(Error::Backend);}
        let v=self.create(36)?;
        let r=self.allocate(sizes.result,true)?;
        let s=self.allocate(sizes.scratch,true)?;
        let data:Vec<u8>=[0f32,0.,0.,1.,0.,0.,0.,1.,0.].into_iter().flat_map(f32::to_le_bytes).collect();
        self.write(v,0,&data)?;
        if !matches!(self.raytrace_build(v,r,r,1,12),Err(Error::Invalid))||
           !matches!(self.raytrace_build(v,r,s,2,12),Err(Error::Invalid)){return Err(Error::Backend);}
        let compacted=self.raytrace_build(v,r,s,1,12)?;
        if compacted==0||!matches!(self.destroy(r),Err(Error::Invalid)){return Err(Error::Backend);}
        self.raytrace_destroy(r)?;
        self.destroy(r)?;self.destroy(s)?;self.destroy(v)?;
        Ok(())
    }
    /// Direct owned transfer buffers can invalidate the public handle
    /// immediately while retaining memory until the last issued ticket.
    /// GPU-addressable, aliased or other objects retain their old wait path.
    pub(crate) fn retire_buffer(&mut self,id:u64)->Result<()>{
        if self.heaps.contains_key(&id)||self.blas.contains_key(&id){return Err(Error::Invalid);}
        if self.progress.pending.is_some()&&!self.bda&&self.direct_host_buffer(id){
            let b=self.live.get(&id).ok_or(Error::Backend)?;
            let access=crate::hazards::Access::new(b.memory.as_raw(),0,b.size,true).ok_or(Error::Backend)?;
            if let Some(ticket)=self.pending_access.conflict(access){
                self.retired_buffers.try_reserve(1).map_err(|_|Error::Limit)?;
                let b=self.live.remove(&id).ok_or(Error::Backend)?;
                self.residency_refs.remove(&id);self.managed.remove(&id);
                // Resource-specific last-use tickets need not follow destroy order.
                let at=self.retired_buffers.partition_point(|(n,_)|*n<=ticket);
                self.retired_buffers.insert(at,(ticket,b));
                self.core_stats.retire_requests=self.core_stats.retire_requests.saturating_add(1);
                println!("CORE BUFFER_DEFERRED_RETIRE id={id} ticket={ticket}");
                return Ok(());
            }
            // An unrelated transfer cannot retain this allocation.
            return self.destroy(id);
        }
        if !self.live.contains_key(&id)&&!self.evicted.contains_key(&id){return Err(Error::Invalid);}
        self.drain()?;
        self.destroy(id)
    }
    pub(crate) fn destroy(&mut self,id:u64)->Result<()>{
        if self.sparse_staging==Some(id){return Err(Error::Invalid);}
        if self.depth_storage_pairs.values().any(|r|r.backing==id){return Err(Error::Invalid);}
        if self.pending_graphics_heap.as_ref().is_some_and(|draw|draw.backing==id){return Err(Error::Invalid);}
        if self.blas.contains_key(&id){return Err(Error::Invalid);}
        if self.heaps.contains_key(&id){return Err(Error::Invalid);}
        if let Some(bytes)=self.evicted.remove(&id){self.logical-=bytes.len() as u64;self.evicted_bytes-=bytes.len() as u64;self.residency_refs.remove(&id);self.managed.remove(&id);return Ok(());}
        let slot=self.live.get(&id).ok_or(Error::Invalid)?.arena_slot;
        if self.direct_host_buffer(id){
            let b=self.live.get(&id).ok_or(Error::Invalid)?;
            let access=crate::hazards::Access::new(b.memory.as_raw(),0,b.size,true).ok_or(Error::Backend)?;
            if let Some(ticket)=self.pending_access.conflict(access){self.wait_through(ticket)?;}
        }
        if let Some(slot)=slot{
            self.drain()?;
            let done=self.completed_timeline()?;
            let arena=self.arena.as_mut().ok_or(Error::Backend)?;
            arena.ranges.release_completed(slot,done).map_err(|_|Error::Backend)?;
        }
        let b=self.live.remove(&id).ok_or(Error::Invalid)?;
        self.residency_refs.remove(&id);self.managed.remove(&id);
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
            if let Some(lane)=self.copy_lane.take(){
                self.device.destroy_semaphore(lane.primary_done,None);
                self.device.destroy_semaphore(lane.secondary_done,None);
            }
            // Native AS handles must die before their backing buffers.
            self.blas.clear();
            for (_,pool) in std::mem::take(&mut self.query_pools){self.device.destroy_query_pool(pool.handle,None);}
            self.device.destroy_command_pool(self.pool,None);
            self.draw_samplers.clear();self.retail_handles.clear();self.retail_rasters.clear();self.retail_library.take();self.image_batches.clear();self.indirect_sanitizer.take();self.pending_graphics_heap.take();self.prepared_graphics_variants.clear();self.graphics_physical_tables.clear();self.retail_compute_handles.clear();self.retail_compute.take();self.compute_handles.clear();self.compute.clear();self.graphics_handles.clear();self.pipelines.clear();self.idle_compute.clear();self.idle_graphics.clear();
            for i in self.images.values().chain(self.retired_images.iter().map(|(_,i)|i)){for view in i.retail_views.values(){self.device.destroy_image_view(view.handle,None);}self.device.destroy_image_view(i.view,None);self.device.destroy_image(i.handle,None);if i.allocated!=0{self.device.free_memory(i.memory,None);}}
            for h in self.image_heaps.values(){if h.memory!=vk::DeviceMemory::null(){self.device.free_memory(h.memory,None);}}
            for b in self.inline_constant_buffers.values(){b.free_owned(&self.device);}
            for b in self.live.values().filter(|b|b.arena_slot.is_none()){b.free_owned(&self.device);}
            for (_,b) in &self.retired_buffers{b.free_owned(&self.device);}
            for b in self.sparse.values(){
                self.device.destroy_buffer(b.handle,None);
                for page in b.pages.values(){if let SparsePage::Owned(memory)=page{self.device.free_memory(*memory,None);}}
            }
            for img in self.sparse_images.values(){
                for &view in img.sampled_views.values(){self.device.destroy_image_view(view,None);}
                self.device.destroy_image(img.handle,None);
                for page in img.pages.values(){if !page.pooled&&page.explicit.is_none(){self.device.free_memory(page.memory,None);}}
                for tail in img.tails.values(){if tail.explicit.is_none(){self.device.free_memory(tail.memory,None);}}
            }
            for (_,backing) in &self.retired_sparse{backing.free_dedicated(&self.device);}
            for p in self.sparse_image_pools.values(){self.device.free_memory(p.memory,None);}
            for p in self.explicit_sparse_heaps.values(){self.device.free_memory(p.memory,None);}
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

#[cfg(test)]
mod retail_small_image_tests {
    use super::*;
    #[test] fn exact_small_extent_and_profile(){
        let req=|size,alignment|vk::MemoryRequirements{size,alignment,memory_type_bits:1};
        assert_eq!(Store::small_image_extent(req(256,256)).unwrap(),(4096,4096));
        assert_eq!(Store::small_image_extent(req(4097,4096)).unwrap(),(8192,4096));
        assert!(Store::small_image_extent(req(4096,65536)).is_err());
        assert!(Store::small_image_extent(req(0,4096)).is_err());
        assert!(Store::small_image_extent(req(4096,0)).is_err());
        assert!(Store::small_image_extent(req(u64::MAX,4096)).is_err());
        assert!(Store::small_image_profile(1,1,28,0,4096).is_ok());
        for f in crate::retail_format::FORMATS{assert!(Store::small_image_profile(1,1,f.dxgi,0,4096).is_ok());}
        for (w,h,f,flags,a) in [(16385,1,28,0,4096),(1,1,27,0,4096),(1,1,28,4,4096),(1,1,28,0,65536)]{
            assert!(Store::small_image_profile(w,h,f,flags,a).is_err());
        }
        assert!(Store::small_image_profile(256,128,61,0,4096).is_ok());
        assert!(Store::small_image_profile(65,1,28,0,4096).is_ok());
        assert!(Store::small_image_profile(256,128,28,0,4096).is_err());
        assert_eq!(Store::image_extent(req(256,256)).unwrap(),(65536,65536));
    }
}

#[cfg(test)]
mod retail_msaa_tests{
    use super::*;
    #[test]fn retail_depth_format_contract(){
        for (typeless,typed,bytes) in [(19,20,8),(39,40,4),(44,45,4),(53,55,2)]{
            let (f,n)=Store::depth_format(typeless).unwrap();
            assert_eq!(Store::depth_format(typed),Some((f,bytes)));assert_eq!(n,bytes);
            assert!(Store::depth_aspects(f).contains(vk::ImageAspectFlags::DEPTH));
            assert_eq!(Store::depth_aspects(f).contains(vk::ImageAspectFlags::STENCIL),matches!(typeless,19|44));
        }
        assert!(Store::depth_format(28).is_none());
    }
    #[test]fn retail_msaa_alignment_and_samples(){
        let req=vk::MemoryRequirements{size:1024,alignment:1024,memory_type_bits:1};
        assert_eq!(Store::msaa_extent(req,16,0,false).unwrap(),(4194304,4194304));
        assert_eq!(Store::msaa_extent(req,16,65536,false).unwrap(),(65536,65536));
        assert!(Store::msaa_extent(req,16,4096,false).is_err());
        assert!(Store::msaa_extent(req,16,65536,true).is_err());
        assert!(Store::msaa_extent(req,2048,0,false).is_err());
        assert!(Store::msaa_extent(vk::MemoryRequirements{alignment:131072,..req},16,65536,false).is_err());
        assert_eq!(Store::image_sample_flags(4).unwrap(),vk::SampleCountFlags::TYPE_4);
        assert!(Store::image_sample_flags(3).is_err());
    }
}

#[cfg(test)]
mod retail_microtile_controls {
    use super::Error;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn generic_projected_mip_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            let mut cases=0;let mut subresources=0;let mut pixels=0u64;
            for (format,w,h,layers,mips,flags) in [(42,33u32,19u32,2,6,4),(67,33,19,2,6,0),(26,2560,1440,1,6,4)]{
                let desc=crate::xg::TypedLayout{width:w,height:h,layers,mips,format,layout:258,flags:0x00300000|flags,alignment:0};
                let id=s.typed_xg_create(desc,None)?;
                let (total,_)=desc.requirements().unwrap();
                let mut spans=Vec::new();
                for sub in 0..layers*mips{
                    let m=sub%mips;let mw=(w>>m).max(1);let mh=(h>>m).max(1);
                    let tiles=w.div_ceil((1<<m)*8);
                    let padded_rows=h.div_ceil((1<<m)*8);
                    let (offset,size)=s.typed_xg_span(id,sub)?;
                    assert_eq!(size,u64::from(tiles)*u64::from(padded_rows)*256);
                    let mut tiled=vec![0x51;size as usize];let mut expected=vec![0xa7;size as usize];
                    // Independent swizzle-2 oracle, not the accelerated plan.
                    for y in 0..mh{for x in 0..mw{
                        let at=(((y/8)*tiles+x/8)*256+((x&3)<<2)+((x&4)<<4)+((y&3)<<4)+((y&4)<<5)) as usize;
                        let word=0x9a810000u32^(y*mw+x)^(sub<<16);
                        tiled[at..at+4].copy_from_slice(&word.to_le_bytes());
                        expected[at..at+4].copy_from_slice(&word.to_le_bytes());
                    }}
                    assert!(s.typed_xg_transfer(id,sub,&tiled,true).is_err());
                    assert!(s.typed_xg_transfer(id,sub,&tiled[..tiled.len()-1],false).is_err());
                    s.typed_xg_transfer(id,sub,&tiled,false)?;
                    assert_eq!(s.typed_xg_transfer(id,sub,&vec![0xa7;size as usize],true)?,expected);
                    spans.push((offset,offset+size));pixels+=u64::from(mw)*u64::from(mh);subresources+=1;
                }
                spans.sort_unstable();assert_eq!(spans.first().unwrap().0,0);
                assert_eq!(spans.last().unwrap().1,total);
                assert!(spans.windows(2).all(|p|p[0].1==p[1].0));
                assert!(s.typed_xg_span(id,layers*mips).is_err());
                s.image_destroy(id)?;assert!(s.typed_xg_span(id,0).is_err());cases+=1;
            }
            assert_eq!(cases,3);assert_eq!(subresources,30);
            println!("G05 PROJECTED_MIP_CONTROL PASS cases={cases} subresources={subresources} pixels={pixels}");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn generic_mip_plane_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            let mut cases=0;let mut subresources=0;let mut pixels=0u64;
            for (format,texel,flags) in [(28,4,0),(42,4,4),(61,1,0),(26,4,0),(67,4,0)]{
                for layout in [256,257,258,261]{
                    if flags!=0&&layout==261{continue;}
                    let desc=crate::xg::TypedLayout{width:33,height:19,layers:2,mips:6,format,layout,flags:0x00300000|flags,alignment:0};
                    let src=s.typed_xg_create(desc,None)?;
                    let dst=s.typed_xg_create(desc,None)?;
                    let input=s.create(16384)?;let output=s.create(16384)?;
                    let srv=s.retail_native_view(src,1,format,5768,13,Some((0,2)),(0,6))?;
                    let part=s.retail_native_view(src,1,format,5768,13,Some((1,1)),(2,2))?;
                    assert_ne!(srv,part);assert!(s.resolve_descriptor_view(&srv,1).is_none());
                    assert!(s.retail_native_view(src,1,format,5768,13,Some((0,2)),(5,2)).is_err());
                    if flags!=0{assert!(s.retail_native_view(src,2,format,5768,13,Some((0,2)),(2,1)).is_ok());}
                    // Read before initialization and mixed valid/invalid batch
                    // must not commit any initialization state.
                    assert!(s.image_batch(&[[13,src,output,0,256,0]]).is_err());
                    assert!(s.image_batch(&[[14,src,input,0,256,0],[14,src,input,0,256,12]]).is_err());
                    assert!(s.image_batch(&[[13,src,output,0,256,0]]).is_err());
                    let mut expected=Vec::new();
                    for sub in 0..12u64{
                        let m=sub%6;let w=(33u32>>m).max(1);let h=(19u32>>m).max(1);
                        let row=(w*texel) as usize;let pitch=256usize;let size=pitch*h as usize;
                        let mut data=vec![0x51;size];
                        for y in 0..h as usize{for x in 0..row{data[y*pitch+x]=((x+37*y+13*sub as usize)%251) as u8;}}
                        s.write(input,0,&data)?;
                        s.image_batch(&[[14,src,input,0,pitch as u64,sub]])?;
                        expected.push((w,h,row,data));pixels+=u64::from(w)*u64::from(h);subresources+=1;
                    }
                    s.image_batch(&[[5,dst,src,0,0,0]])?;
                    // Explicit subresource copy uses the same validated plan.
                    s.image_batch(&[[15,dst,src,7,7,0]])?;
                    for (sub,(_,h,row,data)) in expected.into_iter().enumerate(){
                        let size=256*h as usize;
                        s.write(output,0,&vec![0xa7;size])?;
                        s.image_batch(&[[13,dst,output,0,256,sub as u64]])?;
                        let got=s.read(output,0,size)?;
                        for y in 0..h as usize{
                            assert_eq!(&got[y*256..y*256+row],&data[y*256..y*256+row]);
                            assert!(got[y*256+row..(y+1)*256].iter().all(|&b|b==0xa7));
                        }
                    }
                    s.destroy(input)?;s.destroy(output)?;
                    s.image_destroy(src)?;s.image_destroy(dst)?;cases+=1;
                }
            }
            assert_eq!(cases,19);assert_eq!(subresources,228);
            println!("G03 MIP_PLANE_CONTROL PASS cases={cases} subresources={subresources} pixels={pixels}");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn retail_packed_5551_vulkan() {
        let mut context=crate::host::Context::session(2).unwrap();
        context.buffer_op(|s|{
            let (w,h)=(2560u32,1440u32);
            let (bytes,alignment)=s.image_requirements_with_usage(w,h,86,Some(5))?;
            assert!(bytes>=u64::from(w)*u64::from(h)*2&&alignment>=65536&&bytes%alignment==0);
            let image=s.image_create_with_usage(w,h,86,5,None)?;
            assert!(s.images[&image].packed_storage);
            let srv=s.retail_native_view(image,1,86,5768,9,None,(0,1))?;
            let uav=s.retail_native_view(image,2,86,5768,9,None,(0,1))?;
            assert_eq!((srv[1]>>20)&511,134);
            assert_eq!(srv[3]&4095,6|(5<<3)|(4<<6)|(7<<9));
            assert!(s.resolve_descriptor_view(&srv,1).is_some());
            assert!(s.resolve_descriptor_view(&uav,2).is_none());
            assert!(s.resolve_retail_image(&uav,2).is_err());
            let staging=s.create(u64::from(w)*u64::from(h)*2)?;
            for (rgba,word) in [([1.0f32,0.0,0.0,1.0],0xfc00u16),([0.0,0.0,1.0,0.0],0x001fu16)] {
                let [r,g,b,a]=rgba.map(|v|u64::from(v.to_bits()));
                s.image_batch(&[[1,image,r,g,b,a],[2,image,staging,0,u64::from(w)*2,0]])?;
                let data=s.read(staging,0,(w*h*2) as usize)?;
                assert!(data.chunks_exact(2).all(|p|p==word.to_le_bytes()));
            }
            s.destroy(staging)?;
            s.image_destroy(image)?;
            assert!(s.resolve_descriptor_view(&srv,1).is_none());
            let pool=s.image_heap_create(bytes)?;
            let placed=s.image_create_with_usage(w,h,86,5,Some((pool,0)))?;
            assert!(s.image_create_with_usage(w,h,86,5,Some((pool,0))).is_err());
            s.image_destroy(placed)?;
            let reused=s.image_create_with_usage(w,h,86,5,Some((pool,0)))?;
            assert_ne!(placed,reused);
            s.image_destroy(reused)?;
            s.image_heap_destroy(pool)?;
            println!("V07 PACKED_5551_PLACEMENT PASS overlap_rejected=1 reuse=1 stale_view_rejected=1");
            println!("V07 PACKED_5551_CONTROL PASS width=2560 height=1440 pixels=7372800 encoding=134");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn retail_packed_hdr_transfer_vulkan() {
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            let format=67;
            assert!(s.image_create_with_usage(3,2,format,4,None).is_err());
            assert!(s.image_create_with_usage(3,2,format,1,None).is_err());
            let image=s.image_create_with_usage(3,2,format,0,None)?;
            let key=s.retail_native_view(image,1,format,5768,9,None,(0,1))?;
            assert_eq!((key[1]>>20)&511,132);
            assert_eq!(key[3]&4095,4|(5<<3)|(6<<6)|(1<<9));
            assert!(s.retail_native_view(image,2,format,5768,9,None,(0,1)).is_err());
            // Use independently chosen packed RGB bit patterns, including
            // different exponent and mantissa combinations.
            let words=[0u32,0x84020100,0x9a123456,0x12345678,0xffffffff,0x78563412];
            let linear=words.iter().flat_map(|v|v.to_le_bytes()).collect::<Vec<_>>();
            let plan=crate::xg::CopyPlan::retail(3,2,format).unwrap();
            let mut input=vec![0x51;4096];let mut expected=vec![0xa7;4096];
            plan.retile(&linear,&mut input).unwrap();
            plan.retile(&linear,&mut expected).unwrap();
            s.retail_xg_upload(image,&input)?;
            assert_eq!(s.retail_xg_read(image,&vec![0xa7;4096])?,expected);
            s.image_destroy(image)?;
            println!("V07 PACKED_HDR_TRANSFER_CONTROL PASS format=67 encoding=132 pixels=6");
            assert!(s.retail_typed_microtile_create(1280,720,67,0x00300004).is_err());
            let image=s.retail_typed_microtile_create(1280,720,67,0x00300000)?;
            let plan=crate::xg::CopyPlan::typed_microtile(1280,720,67,0x00300000).unwrap();
            let linear=(0..plan.linear_bytes).map(|i|(i.wrapping_mul(37)%251) as u8).collect::<Vec<_>>();
            let mut input=vec![0x51;plan.source_bytes as usize];
            let mut expected=vec![0xa7;plan.source_bytes as usize];
            plan.retile(&linear,&mut input).unwrap();
            plan.retile(&linear,&mut expected).unwrap();
            let key=s.retail_native_view(image,1,67,5768,9,None,(0,1))?;
            assert_eq!((key[1]>>20)&511,132);
            assert!(s.retail_native_view(image,2,67,5768,9,None,(0,1)).is_err());
            s.retail_microtile_upload(image,&input)?;
            assert_eq!(s.retail_microtile_read(image,&vec![0xa7;input.len()])?,expected);
            assert!(s.retail_xg_plan(image).is_err());
            s.image_destroy(image)?;
            println!("V07 PACKED_HDR_MICROTILE_TRANSFER PASS width=1280 height=720 bytes=3686400");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn mapped_xg_staging_pressure_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            let id=s.retail_microtile_create(9,9)?;
            let plan=crate::xg::CopyPlan::microtile(9,9).unwrap();
            let linear=(0..plan.linear_bytes).map(|i|(i%251) as u8).collect::<Vec<_>>();
            let mut input=vec![0x51;plan.source_bytes as usize];
            let padding=vec![0xa7;input.len()];
            let mut expected=padding.clone();
            plan.retile(&linear,&mut input).unwrap();
            plan.retile(&linear,&mut expected).unwrap();
            let before=(s.logical,s.allocated,s.live.len());
            assert!(s.retail_microtile_upload(id,&input[..input.len()-1]).is_err());
            assert_eq!((s.logical,s.allocated,s.live.len()),before);
            let cap=s.allocation_limit;
            s.allocation_limit=s.allocated;
            assert!(matches!(s.retail_microtile_upload(id,&input),Err(Error::Limit)));
            assert!(!s.images[&id].initialized);
            assert_eq!((s.logical,s.allocated,s.live.len()),before);
            s.allocation_limit=cap;
            s.retail_microtile_upload(id,&input)?;
            assert_eq!((s.logical,s.allocated,s.live.len()),before);
            s.allocation_limit=s.allocated;
            assert!(matches!(s.retail_microtile_read(id,&padding),Err(Error::Limit)));
            assert_eq!((s.logical,s.allocated,s.live.len()),before);
            s.allocation_limit=cap;
            assert_eq!(s.retail_microtile_read(id,&padding)?,expected);
            assert_eq!((s.logical,s.allocated,s.live.len()),before);
            s.image_destroy(id)?;
            assert_eq!((s.logical,s.allocated),(0,0));
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
        println!("CORE MAPPED_XG_STAGING PASS upload=1 readback=1 padding=1 pressure_rejections=2 cleanup=1");
    }
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn retail_microtile_transfer_vulkan() {
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            assert!(s.retail_microtile_create(4096,4096).is_err());
            for (w,h) in [(9u32,9u32),(1280,720)] {
                let plan=crate::xg::CopyPlan::microtile(w,h).unwrap();
                let id=s.retail_microtile_create(w,h)?;
                let linear=(0..plan.linear_bytes).map(|i|(i.wrapping_mul(37)%251) as u8).collect::<Vec<_>>();
                let mut input=vec![0x51;plan.source_bytes as usize];
                let mut expected=vec![0xa7;plan.source_bytes as usize];
                plan.retile(&linear,&mut input).unwrap();
                plan.retile(&linear,&mut expected).unwrap();
                assert!(s.retail_microtile_upload(id,&input[..input.len()-256]).is_err());
                s.retail_microtile_upload(id,&input)?;
                let staging=s.create(u64::from(plan.linear_bytes))?;
                s.image_batch(&[[2,id,staging,0,u64::from(w)*4,0]])?;
                assert_eq!(s.read(staging,0,linear.len())?,linear);
                assert_eq!(s.retail_microtile_read(id,&vec![0xa7;input.len()])?,expected);
                assert!(s.retail_xg_plan(id).is_err());
                s.destroy(staging)?;
                s.image_destroy(id)?;
                assert!(s.retail_microtile_upload(id,&input).is_err());
                println!("V07 MICROTILE_TRANSFER_CONTROL PASS width={w} height={h} bytes={}",plan.source_bytes);
            }
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
}
#[cfg(test)]
mod retail_line_controls {
    use super::*;
    #[test]
    fn retail_line_dimension_and_placement() {
        assert_eq!(Line{mips:3}.image_type(),vk::ImageType::TYPE_1D);
        assert_eq!(Line{mips:3}.view_type(2),vk::ImageViewType::TYPE_1D_ARRAY);
        assert!(Store::line_alignment(256,1,29,4096).is_ok());
        assert!(Store::line_alignment(256,1,29,512).is_err());
        assert!(Store::line_alignment(u32::MAX,u32::MAX,2,4096).is_err());
        assert!(Store::line_alignment(16384,2,29,4096).is_err());
        assert!(Store::line_alignment(128,1,65,4096).is_ok());
        assert!(Store::line_alignment(128,1,65,0).is_ok());
    }
    #[test]
    #[ignore="requires a Vulkan 1.3 adapter and validation layer"]
    fn retail_line_transfer_vulkan() {
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            let buf=s.create(16384)?;
            let mut storage=0;
            for f in crate::retail_format::FORMATS {
                let single=s.line_create(17,1,1,1,f.dxgi,0,0,None)?;
                let view=s.retail_native_view(single,1,f.dxgi,5768,8,None,(0,1))?;
                assert_eq!(view[3]>>28,8);
                let bytes=(0..17*f.bytes).map(|i|(i*31+f.dxgi) as u8).collect::<Vec<_>>();
                s.write(buf,0,&bytes)?;s.image_batch(&[[9,single,buf,0,17,0],[8,single,buf,4096,17,0]])?;
                assert_eq!(s.read(buf,4096,bytes.len())?,bytes);
                s.image_destroy(single)?;
                match s.line_requirements(37,1,2,3,f.dxgi,4,0) {
                    Ok(_)=>{
                        assert_ne!(f.dxgi,29);
                        let uav=s.line_create(37,1,2,3,f.dxgi,4,0,None)?;
                        let key=s.retail_native_view(uav,2,f.dxgi,5768,12,Some((1,1)),(2,1))?;
                        assert_eq!((key[3]>>28,key[4],key[6]),(12,65537,2));
                        s.image_destroy(uav)?;storage+=1;
                    },
                    Err(Error::Invalid)=>println!("V07 LINE_STORAGE_UNSUPPORTED format={}",f.dxgi),
                    Err(other)=>return Err(other),
                }
                let (size,align)=s.line_requirements(37,1,2,3,f.dxgi,0,0)?;
                let heap=s.image_heap_create(size+align)?;
                let src=s.line_create(37,1,2,3,f.dxgi,0,0,None)?;
                assert!(s.line_create(37,1,2,3,f.dxgi,0,0,Some((heap,1))).is_err());
                let dst=s.line_create(37,1,2,3,f.dxgi,0,0,Some((heap,align)))?;
                // Audit both a committed mip chain and an alias into a charged heap.
                s.audit_memory=true;
                s.audit_memory_accounting()?;
                let key=s.retail_native_view(dst,1,f.dxgi,5768,12,Some((1,1)),(1,2))?;
                assert_eq!(key[4],65537);assert_eq!(key[6],65537);
                assert!(s.retail_native_view(dst,1,f.dxgi,5768,13,None,(0,1)).is_err());
                assert!(s.retail_native_view(dst,1,if f.dxgi==29{28}else{29},5768,12,None,(0,1)).is_err());
                assert!(s.retail_native_view(dst,1,f.dxgi,5768,12,Some((1,u32::MAX)),(0,1)).is_err());
                assert!(s.retail_native_view(dst,1,f.dxgi,5768,12,None,(1,u32::MAX)).is_err());
                assert!(s.retail_xg_plan(dst).is_err());
                assert!(s.image_batch(&[[8,dst,buf,0,37,0]]).is_err());
                assert!(s.image_batch(&[[9,src,buf,u64::MAX,37,0]]).is_err());
                assert!(s.image_batch(&[[9,src,buf,0,37,6]]).is_err());
                assert!(s.image_batch(&[[9,src,buf,0,37,0],[9,src,buf,0,37,6]]).is_err());
                assert!(s.image_batch(&[[8,src,buf,0,37,0]]).is_err());
                let mut expected=vec![0xa7;6144];
                s.write(buf,8192,&expected)?;
                let mut ops=Vec::new();
                for sub in 0..6 {
                    let width=37u64>>(sub%3);
                    let offset=sub as usize*1024;
                    let data=&mut expected[offset..offset+width as usize*f.bytes as usize];
                    for (j,b) in data.iter_mut().enumerate(){*b=(j+27*sub as usize+f.dxgi as usize) as u8;}
                    s.write(buf,offset as u64,data)?;
                    ops.push([9,src,buf,offset as u64,width,sub]);
                }
                ops.push([5,dst,src,0,0,0]);
                for sub in 0..6 {ops.push([8,dst,buf,8192+1024*sub,37>>(sub%3),sub]);}
                s.image_batch(&ops)?;
                assert_eq!(s.read(buf,8192,expected.len())?,expected,"DXGI {}",f.dxgi);
                s.image_destroy(src)?;s.image_heap_destroy(heap)?;s.image_destroy(dst)?;
                assert!(s.resolve_retail_image(&key,1).is_err());
            }
            assert!(storage>0);println!("V07 LINE_STORAGE_CONTROL supported={storage} tested=37");
            // Do not assume every adapter exposes maintenance5 alpha lines.
            match s.line_requirements(128,1,1,1,65,0,4096){
                Ok((size,align))=>{
                    assert!(size>=128&&align==4096);
                    for requested in [0,4096]{
                        let id=s.line_create(128,1,1,1,65,0,requested,None)?;
                        let key=s.retail_native_view(id,1,65,5768,8,None,(0,1))?;
                        assert_eq!(key[3]>>28,8);
                        let data=(0..128).map(|i|(i*17) as u8).collect::<Vec<_>>();
                        s.write(buf,0,&data)?;
                        s.image_batch(&[[9,id,buf,0,128,0],[8,id,buf,4096,128,0]])?;
                        assert_eq!(s.read(buf,4096,128)?,data);
                        s.image_destroy(id)?;
                    }
                    assert!(s.line_requirements(128,1,1,1,65,4,0).is_err());
                    println!("V07 ALPHA_LINE_CONTROL PASS exact_bytes=256 alignments=2");
                },
                Err(Error::Invalid)=>println!("V07 ALPHA_LINE_CONTROL UNSUPPORTED physical_format_or_alignment"),
                Err(other)=>return Err(other),
            }
            // Independent linear layout control: three 256-byte mip rows, smallest
            // first, repeated for each slice. Native optimal placement is separate.
            for requested in [0,4096] {
                let d=crate::xg::LinearDesc{dimension:2,width:256,height:1,layers:1,mips:1,format:29,flags:0x300000,requested};
                assert_eq!(s.linear_requirements(d)?,(1024,requested.max(256)));
                let id=s.linear_create(d)?;
                let pattern:Vec<_>=(0..1024).map(|i|((i*37+i/11+requested as usize/256)%251) as u8).collect();
                s.xg_line_transfer(id,&pattern,false)?;
                assert_eq!(s.xg_line_transfer(id,&[0xa7;1024],true)?,pattern);
                s.image_destroy(id)?;
                assert!(s.xg_line_transfer(id,&pattern,true).is_err());
                for bad in [crate::xg::LinearDesc{flags:0x300004,..d},crate::xg::LinearDesc{flags:0x80000000,..d},
                    crate::xg::LinearDesc{height:2,..d},crate::xg::LinearDesc{requested:512,..d},
                    crate::xg::LinearDesc{width:1,mips:3,..d},crate::xg::LinearDesc{width:u32::MAX,..d}] {
                    assert!(s.linear_requirements(bad).is_err());
                    assert!(s.linear_create(bad).is_err());
                }
            }
            // Alpha-only linear images use the exact same pinned XG backing
            // geometry as R8 but retain their native alpha format and selectors.
            for requested in [0,4096]{
                let desc=crate::xg::LinearDesc{dimension:2,width:128,height:1,layers:1,mips:1,format:65,flags:0x300000,requested};
                match s.linear_requirements(desc){
                    Ok((bytes,alignment))=>{
                        assert_eq!((bytes,alignment),(256,requested.max(256)));
                        let id=s.linear_create(desc)?;
                        let mut input=vec![0x51;bytes as usize];
                        let mut expected=vec![0xa7;bytes as usize];
                        for i in 0..128{input[i]=(i*17) as u8;expected[i]=input[i];}
                        s.xg_line_transfer(id,&input,false)?;
                        assert_eq!(s.xg_line_transfer(id,&vec![0xa7;bytes as usize],true)?,expected);
                        s.image_destroy(id)?;
                        assert!(s.linear_requirements(crate::xg::LinearDesc{flags:0x300004,..desc}).is_err());
                        println!("V07 ALPHA_LINEAR_XG PASS requested={requested} exact_bytes=128 padding=128");
                    },
                    Err(Error::Invalid)=>println!("V07 ALPHA_LINEAR_XG UNSUPPORTED physical_format"),
                    Err(e)=>return Err(e),
                }
            }
            // Two padded R16_UINT rows exercise 2D pitch independently of the 1D adapter.
            let d=crate::xg::LinearDesc{dimension:3,width:13,height:2,layers:1,mips:1,format:57,flags:0x300000,requested:4096};
            let plane=s.linear_create(d)?;
            let mut input=vec![0x51;512];let mut expected=vec![0xa7;512];
            for y in 0..2 {for x in 0..26 {input[256*y+x]=(53*y+7*x) as u8;expected[256*y+x]=input[256*y+x];}}
            s.xg_line_transfer(plane,&input,false)?;
            assert_eq!(s.xg_line_transfer(plane,&[0xa7;512],true)?,expected);
            s.image_destroy(plane)?;
            let line=s.linear_create(crate::xg::LinearDesc{dimension:2,width:37,height:1,layers:3,mips:3,format:29,flags:0,requested:0})?;
            let mut original=vec![0x51;2304];let mut expected=vec![0xa7;2304];
            for layer in 0..3 {for mip in 0..3 {
                let base=768*layer+(2-mip)*256;
                for x in 0..(37>>mip) {for b in 0..4 {
                    let byte=(layer*47+mip*23+x*4+b) as u8;
                    original[base+4*x+b]=byte;expected[base+4*x+b]=byte;
                }}
            }}
            s.xg_line_transfer(line,&original,false)?;
            assert_eq!(s.xg_line_transfer(line,&vec![0xa7;2304],true)?,expected);
            assert!(s.xg_line_transfer(line,&original[..2048],false).is_err());
            s.image_destroy(line)?;
            let (_,align)=s.line_requirements(256,1,1,1,29,0,4096)?;
            assert_eq!(align,4096);
            let image=s.line_create(256,1,1,1,29,0,4096,None)?;
            let view=s.retail_native_view(image,1,29,5768,8,None,(0,1))?;assert_eq!(view[3]>>28,8);
            let pixels=(0..1024).map(|i|(i*31) as u8).collect::<Vec<_>>();
            s.write(buf,0,&pixels)?;
            s.image_batch(&[[9,image,buf,512,128,128<<32]])?;
            assert!(s.image_batch(&[[8,image,buf,4096,256,0]]).is_err());
            s.image_batch(&[[9,image,buf,0,128,0],[8,image,buf,4096,256,0]])?;
            let copy=s.line_create(17,1,1,1,29,0,0,None)?;
            s.image_batch(&[[10,copy,image,1<<32,13<<32,16],[8,copy,buf,2048,16,1<<32]])?;
            assert_eq!(s.read(buf,2048,64)?,pixels[52..116]);
            assert!(s.image_batch(&[[8,copy,buf,2048,17,0]]).is_err());
            s.image_destroy(copy)?;
            assert_eq!(s.read(buf,4096,1024)?,pixels);
            assert!(s.line_requirements(256,2,1,1,29,0,0).is_err());
            assert!(s.line_create(256,1,1,1,29,4,0,None).is_err());
            s.image_destroy(image)?;s.destroy(buf)
        }).unwrap();
        context.close().unwrap();
    }
}

#[cfg(test)]
mod retail_dispatch_control {
    use super::*;
    use crate::{retail_descriptor as rd,retail_vk_descriptor as vd};
    #[test]
    #[ignore="requires Vulkan 1.3, the validation layer and glslc"]
    fn retail_native_line_dispatch_vulkan(){retail_line_dispatch_impl(0);}
    #[test]
    #[ignore="requires Vulkan 1.3, BDA, validation layer and glslc"]
    fn retail_gpu_indirect_dispatch_vulkan(){retail_line_dispatch_impl(32);}
    fn retail_line_dispatch_impl(mask:u32){
        use std::{io::Write,process::{Command,Stdio}};
        // Public synthetic shader and explicit physical table slots for this control.
        let mut compiler=Command::new("glslc").args(["-fshader-stage=compute","-o","-","-"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        compiler.stdin.take().unwrap().write_all(br#"#version 450
#extension GL_EXT_samplerless_texture_functions : require
layout(local_size_x=1) in;
layout(set=0,binding=0) uniform utexture1D src;
layout(set=1,binding=1024,r32ui) uniform writeonly uimage1D dst;
void main(){
    int x=int(gl_GlobalInvocationID.x);
    imageStore(dst,x,uvec4(3u*texelFetch(src,x,0).r+7u));
}
"#).unwrap();
        let out=compiler.wait_with_output().unwrap();assert!(out.status.success());
        let words=ash::util::read_spv(&mut std::io::Cursor::new(out.stdout)).unwrap();
        let mut context=crate::host::Context::session(mask).unwrap();
        context.buffer_op(|s|{
            let src=s.line_create(32,1,1,1,42,0,0,None)?;
            let dst=s.line_create(32,1,1,1,42,4,0,None)?;
            let staging=s.create(512)?;
            let input=(0..32u32).map(|i|i*19+5).collect::<Vec<_>>();
            s.write(staging,0,&input.iter().flat_map(|i|i.to_le_bytes()).collect::<Vec<_>>())?;
            s.image_batch(&[[9,src,staging,0,32,0],[9,dst,staging,0,32,0]])?;
            let read=s.retail_native_view(src,1,42,5768,8,None,(0,1))?;
            let write=s.retail_native_view(dst,2,42,5768,8,None,(0,1))?;
            let source=|byte_offset|rd::Source::Table{root_parameter:0,byte_offset};
            let requirements=|dimension|vec![
                rd::Requirement{binding:rd::Binding{set:0,register:0,kind:rd::Kind::SampledImage},source:source(0),
                    shape:rd::Shape::Image{dimension,arrayed:false,storage_format:None}},
                rd::Requirement{binding:rd::Binding{set:1,register:0,kind:rd::Kind::StorageImage},source:source(32),
                    shape:rd::Shape::Image{dimension,arrayed:false,storage_format:Some(vk::Format::R32_UINT.as_raw() as u32)}},
            ];
            let limits=unsafe{s.instance.get_physical_device_properties(s.physical)}.limits;
            let make_layout=|dim|unsafe{vd::Layout::new(&s.device,rd::Plan::new(requirements(dim)).unwrap(),&limits).unwrap()};
            let resolve=|slot|if slot==source(0){s.resolve_descriptor_view(&read,1)}else if slot==source(32){s.resolve_descriptor_view(&write,2)}else{None};
            assert!(unsafe{make_layout(rd::Dimension::D2).allocate(1,resolve)}.is_err());
            let layout=make_layout(rd::Dimension::D1);
            let batch=unsafe{layout.allocate::<dyn Send+Sync>(1,|slot|{
                let r=resolve(slot)?;
                Some(vd::Resolved{view:r.view,native:r.native,pin:r.pin})
            })}.unwrap();
            assert!(s.image_destroy(dst).is_err());
            let module=unsafe{s.device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words),None)?};
            let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
            let info=[vk::ComputePipelineCreateInfo::default().layout(layout.pipeline_layout()).stage(stage)];
            let pipeline=unsafe{s.device.create_compute_pipelines(vk::PipelineCache::null(),&info,None)}.unwrap()[0];
            unsafe{s.device.destroy_shader_module(module,None);}
            let id=s.next;s.next=id.checked_add(1).ok_or(Error::Limit)?;
            s.image_batches.insert(id,std::sync::Arc::new(ImageBatch{
                batch,native:pipeline,pipeline:0,group_limit:limits.max_compute_work_group_count,logical_addressing:true,last_use:std::sync::atomic::AtomicU64::new(0),
            }));
            let ticket=s.ordered_compute_async(&[[79,id,32,1,1,0,0],[21,8,dst,staging,256,32,0]])?;
            s.write_coherent(staging,128,&[0x4c;128])?;
            assert_eq!(s.progress.pending,Some(ticket));
            assert_eq!(s.read_coherent(staging,128,128)?,vec![0x4c;128]);
            let expected=input.iter().flat_map(|i|(3*i+7).to_le_bytes()).collect::<Vec<_>>();
            assert_eq!(s.read_coherent(staging,256,128)?,expected);
            assert_eq!(s.progress.completed,Some(ticket));
            if s.copy_lane.is_some(){
                let extra=s.create(128)?;
                let prior=s.core_stats.parallel_batches;
                // Two independent groups in both orderings. The image
                // readback remains ordered after the joined ticket.
                for records in [[[16,staging,128,extra,0,128,0],[79,id,32,1,1,0,0]],
                                [[79,id,32,1,1,0,0],[16,staging,128,extra,0,128,0]]]{
                    let t=s.ordered_compute_async(&records)?;
                    s.wait_ticket(t)?;
                    assert_eq!(s.read(extra,0,128)?,vec![0x4c;128]);
                    s.image_batch(&[[8,dst,staging,256,32,0]])?;
                    assert_eq!(s.read(staging,256,128)?,expected);
                }
                assert_eq!(s.core_stats.parallel_batches,prior+2);
                // Mixed image transitions deliberately stay on the
                // serial path, even if a copy lane is available.
                let t=s.ordered_compute_async(&[[79,id,32,1,1,0,0],[21,8,dst,staging,256,32,0]])?;
                s.wait_ticket(t)?;
                assert_eq!(s.core_stats.parallel_batches,prior+2);
                s.destroy(extra)?;
                println!("CORE MIXED_LANE PASS joined=2 serialized=1 bytes=256 pixels=64");
            }
            // GPU-produced arguments and a GPU-produced count use a
            // native buffer, not a CPU-side fabricated dispatch record.
            let args=s.create(48)?;let count=s.create(8)?;
            let wire=[32u32,1,1,0xdeadbeef,0,1,1,0x12345678,u32::MAX,1,1,0];
            s.write(staging,128,&wire.into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>())?;
            s.write(staging,192,&2u32.to_le_bytes())?;
            s.copy_many(&[[staging,128,args,4,44],[staging,192,count,4,4]])?;
            s.write(staging,0,&vec![0;128])?;
            s.image_batch(&[[9,dst,staging,0,32,0]])?;
            s.retail_indirect_dispatch(id,args,4,count,4,3,16)?;
            s.image_batch(&[[8,dst,staging,256,32,0]])?;
            assert_eq!(s.read(staging,256,128)?,expected);
            // Invalid later record must prevent every dispatch in this call.
            s.write(staging,0,&vec![0;128])?;
            s.image_batch(&[[9,dst,staging,0,32,0]])?;
            s.write(count,4,&3u32.to_le_bytes())?;
            assert!(s.retail_indirect_dispatch(id,args,4,count,4,3,16).is_err());
            s.image_batch(&[[8,dst,staging,256,32,0]])?;
            assert_eq!(s.read(staging,256,128)?,vec![0;128]);
            s.write(count,4,&0u32.to_le_bytes())?;
            s.retail_indirect_dispatch(id,args,4,count,4,3,16)?;
            s.write(count,4,&1u32.to_le_bytes())?;
            s.retail_indirect_dispatch(id,args,4,count,4,3,16)?;
            s.image_batch(&[[8,dst,staging,256,32,0]])?;
            assert_eq!(s.read(staging,256,128)?,expected);
            // No count buffer: the maximum is authoritative. With a
            // count buffer, a value beyond maximum must be clamped.
            s.write(staging,0,&vec![0;128])?;
            s.image_batch(&[[9,dst,staging,0,32,0]])?;
            s.retail_indirect_dispatch(id,args,4,0,0,1,16)?;
            s.image_batch(&[[8,dst,staging,256,32,0]])?;
            assert_eq!(s.read(staging,256,128)?,expected);
            s.write(staging,0,&vec![0;128])?;
            s.image_batch(&[[9,dst,staging,0,32,0]])?;
            s.write(count,4,&u32::MAX.to_le_bytes())?;
            s.retail_indirect_dispatch(id,args,4,count,4,2,16)?;
            s.image_batch(&[[8,dst,staging,256,32,0]])?;
            assert_eq!(s.read(staging,256,128)?,expected);
            if mask!=0{
                assert!(s.indirect_sanitizer.is_some(),"GPU sanitizer was not executed");
                println!("V07 GPU_INDIRECT_CONTROL PASS native=1 count_clamp=1 no_count=1 invalid_atomic=1 status_bytes=4");
            }
            s.destroy(args)?;s.destroy(count)?;
            println!("V07 INDIRECT_COMPUTE_CONTROL PASS gpu_arguments=1 count=1 zero=1 invalid_atomic=1 readback=1");
            s.release_image_table(id)?;
            unsafe{s.device.destroy_pipeline(pipeline,None);}
            println!("CORE DESCRIPTOR_ASYNC PASS dispatches=1 pixels=32 independent_bytes=128");
            let expected=input.into_iter().flat_map(|i|(3*i+7).to_le_bytes()).collect::<Vec<_>>();
            assert_eq!(s.read(staging,256,128)?,expected);
            s.image_destroy(src)?;s.image_destroy(dst)?;s.destroy(staging)
        }).unwrap();
        context.close().unwrap();
    }
}

#[cfg(test)]
mod timestamp_execution_controls{
    use super::*;
    #[test]
    #[ignore="requires Vulkan 1.3 and the validation layer"]
    fn native_timestamp_record_resolve_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            let hz=s.queue_timestamp_frequency()?.ok_or(Error::Invalid)?;
            let id=s.query_heap_create(1,2,0)?;
            let pool=s.query_pools.get(&id).ok_or(Error::Backend)?.handle;
            let buf=s.create(4096)?;
            let handle=s.range(buf,0,4096)?.handle;
            for pattern in [0x12345678,0x76543210]{
                s.write(buf,0,&[0xa7;32])?;
                s.submit(|d,cb|unsafe{
                    d.cmd_reset_query_pool(cb,pool,0,2);
                    d.cmd_write_timestamp2(cb,vk::PipelineStageFlags2::TOP_OF_PIPE,pool,0);
                    d.cmd_fill_buffer(cb,handle,32,4064,pattern);
                    d.cmd_write_timestamp2(cb,vk::PipelineStageFlags2::ALL_COMMANDS,pool,1);
                    d.cmd_copy_query_pool_results(cb,pool,0,2,handle,0,16,
                        vk::QueryResultFlags::TYPE_64|vk::QueryResultFlags::WITH_AVAILABILITY|vk::QueryResultFlags::WAIT);
                })?;
                let mut host=[[0u64;2];2];
                unsafe{s.device.get_query_pool_results(pool,0,&mut host,
                    vk::QueryResultFlags::TYPE_64|vk::QueryResultFlags::WITH_AVAILABILITY)?;}
                let raw=s.read(buf,0,32)?;
                for i in 0..2{
                    let value=u64::from_le_bytes(raw[i*16..i*16+8].try_into().unwrap());
                    let available=u64::from_le_bytes(raw[i*16+8..i*16+16].try_into().unwrap());
                    assert!(available!=0&&host[i][1]!=0);
                    assert_eq!(value,host[i][0]);
                }
                assert_eq!(s.read(buf,32,4)?,pattern.to_le_bytes());
            }
            s.destroy(buf)?;s.query_heap_destroy(id)?;
            assert!(s.query_heap_destroy(id).is_err());
            assert_eq!(s.query_count,0);
            println!("V07 NATIVE_TIMESTAMP_RECORD_RESOLVE PASS hz={hz} queries=2 repetitions=2");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
}

#[cfg(test)]
mod core_retirement_tests{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn core_deferred_buffer_retirement_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        let (src,dst)=context.buffer_op(|s|{
            let src=s.create(64)?;let dst=s.create(64)?;
            s.write(src,0,&[0x5a;64])?;
            Ok((src,dst))
        }).unwrap();
        let ticket=context.copy_async_op(&[[src,0,dst,0,64]]).unwrap();
        context.retire_buffer(src).unwrap();
        context.metadata_op(|s|{
            assert_eq!(s.retired_buffers.len(),1);
            assert_eq!(s.logical,128);
            assert!(s.range(src,0,4).is_err());
            s.audit_memory_accounting()
        }).unwrap();
        assert!(context.retire_buffer(src).is_err());
        context.wait_ticket(ticket).unwrap();
        context.buffer_op(|s|{
            assert!(s.retired_buffers.is_empty());
            assert_eq!(s.logical,64);
            assert_eq!(s.read(dst,0,64)?,vec![0x5a;64]);
            s.destroy(dst)
        }).unwrap();
        context.close().unwrap();
        println!("CORE DEFERRED_BUFFER_RETIRE PASS bytes=64 stale_rejected=1 accounting=1");
    }
}

#[cfg(test)]
mod core_hazard_tests{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn core_range_hazards_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        let (src,dst,other)=context.buffer_op(|s|{
            let src=s.create(128)?;let dst=s.create(128)?;let other=s.create(64)?;
            s.write(src,0,&[0x5a;128])?;
            Ok((src,dst,other))
        }).unwrap();
        let ticket=context.copy_async_op(&[[src,0,dst,0,64]]).unwrap();
        context.coherent_buffer_op(|s|{
            s.write_coherent(other,0,&[0x33;64])?;
            s.write_coherent(dst,64,&[0x44;64])?;
            assert_eq!(s.read_coherent(src,0,64)?,vec![0x5a;64]);
            // These operations must not drain or logically retire the copy.
            assert_eq!(s.progress.pending,Some(ticket));
            assert_eq!(s.read_coherent(dst,0,64)?,vec![0x5a;64]);
            assert_eq!(s.progress.pending,None);
            assert_eq!(s.read_coherent(dst,64,64)?,vec![0x44;64]);
            Ok(())
        }).unwrap();
        let ticket=context.copy_async_op(&[[src,0,dst,0,64]]).unwrap();
        context.coherent_buffer_op(|s|{
            s.write_coherent(src,0,&[0x66;64])?;
            assert_eq!(s.progress.completed,Some(ticket));
            assert_eq!(s.read_coherent(dst,0,64)?,vec![0x5a;64]);
            Ok(())
        }).unwrap();
        context.buffer_op(|s|{s.destroy(src)?;s.destroy(dst)?;s.destroy(other)}).unwrap();
        context.close().unwrap();
        println!("CORE RANGE_HAZARDS PASS independent=3 dependent=2 bytes=128");
    }
}

#[cfg(test)]
mod core_physical_access_tests{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn core_physical_access_vulkan(){
        let mut context=crate::host::Context::session(32).unwrap();
        let (src,dst,heap,a,b)=context.buffer_op(|s|{
            let src=s.create(128)?;let dst=s.create(128)?;
            s.write(src,0,&[0x5a;128])?;
            let heap=s.heap_create(2*PLACEMENT_ALIGN)?;
            let a=s.placed_create(heap,0,64)?;
            let b=s.placed_create(heap,PLACEMENT_ALIGN,64)?;
            let mut spans=Vec::new();
            assert!(s.physical_accesses(a,0,64,true,&mut spans)?);
            assert!(s.physical_accesses(b,0,64,false,&mut spans)?);
            assert_eq!(spans[0].backing,spans[1].backing);
            assert_eq!(spans[1].start-spans[0].start,PLACEMENT_ALIGN);
            assert!(spans[0].end<=spans[1].start);
            Ok((src,dst,heap,a,b))
        }).unwrap();
        let ticket=context.copy_async_op(&[[src,0,a,0,64],[src,64,b,0,64],[a,0,dst,0,64]]).unwrap();
        context.coherent_buffer_op(|s|{
            s.write_coherent(dst,64,&[0x44;64])?;
            assert_eq!(s.progress.pending,Some(ticket));
            assert_eq!(s.read_coherent(dst,0,64)?,vec![0x5a;64]);
            assert_eq!(s.read_coherent(dst,64,64)?,vec![0x44;64]);
            assert_eq!(s.progress.completed,Some(ticket));
            Ok(())
        }).unwrap();
        context.buffer_op(|s|{s.placed_destroy(a)?;s.placed_destroy(b)?;s.heap_destroy(heap)?;s.destroy(src)?;s.destroy(dst)}).unwrap();
        context.close().unwrap();
        println!("CORE PHYSICAL_ACCESS PASS placed=2 addressable=1 independent=1 bytes=128");
    }
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn core_resource_retirement_order_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        let (a,b,c,d,unused)=context.buffer_op(|s|{
            let a=s.create(64)?;let b=s.create(64)?;
            let c=s.create(64)?;let d=s.create(64)?;let unused=s.create(64)?;
            s.write(a,0,&[0x11;64])?;s.write(c,0,&[0x22;64])?;
            Ok((a,b,c,d,unused))
        }).unwrap();
        let first=context.copy_async_op(&[[a,0,b,0,64]]).unwrap();
        let second=context.copy_async_op(&[[c,0,d,0,64]]).unwrap();
        context.retire_buffer(c).unwrap();context.retire_buffer(a).unwrap();context.retire_buffer(unused).unwrap();
        context.metadata_op(|s|{
            assert_eq!(s.progress.pending,Some(second));
            assert_eq!(s.retired_buffers.iter().map(|(n,_)|*n).collect::<Vec<_>>(),vec![first,second]);
            assert_eq!(s.logical,256);
            s.audit_memory_accounting()
        }).unwrap();
        context.wait_ticket(second).unwrap();
        context.buffer_op(|s|{
            assert!(s.retired_buffers.is_empty());assert_eq!(s.logical,128);
            assert_eq!(s.read(b,0,64)?,vec![0x11;64]);assert_eq!(s.read(d,0,64)?,vec![0x22;64]);
            s.destroy(b)?;s.destroy(d)
        }).unwrap();
        context.close().unwrap();
        println!("CORE RESOURCE_RETIRE_ORDER PASS tickets=2 immediate=1 bytes=128");
    }
}

#[cfg(test)]
mod core_image_transfer_tests{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn core_async_image_transfers_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        let (a,b,staging)=context.buffer_op(|s|{
            let a=s.image_create(8,8,28)?;let b=s.image_create(8,8,28)?;
            let staging=s.create(1024)?;
            let pixels=(0..256).map(|i|(i%251) as u8).collect::<Vec<_>>();
            s.write(staging,0,&pixels)?;
            Ok((a,b,staging))
        }).unwrap();
        // Full validation before submission, including image state changes.
        assert!(context.compute_async_op(&[[21,4,a,staging,0,32,0],[21,5,b,a,0,0,0],[21,2,b,staging,1000,32,0]]).is_err());
        context.metadata_op(|s|{
            assert!(!s.images[&a].initialized&&!s.images[&b].initialized);
            assert!(!s.has_pending_submission());Ok(())
        }).unwrap();
        let first=context.compute_async_op(&[[21,4,a,staging,0,32,0]]).unwrap();
        let second=context.compute_async_op(&[[21,5,b,a,0,0,0],[21,2,b,staging,512,32,0]]).unwrap();
        assert_eq!(second,first+1);
        context.coherent_buffer_op(|s|{
            s.write_coherent(staging,256,&[0x55;256])?;
            assert_eq!(s.progress.pending,Some(second));
            let expected=(0..256).map(|i|(i%251) as u8).collect::<Vec<_>>();
            assert_eq!(s.read_coherent(staging,512,256)?,expected);
            assert_eq!(s.read_coherent(staging,256,256)?,vec![0x55;256]);
            assert_eq!(s.progress.completed,Some(second));Ok(())
        }).unwrap();
        context.buffer_op(|s|{s.image_destroy(a)?;s.image_destroy(b)?;s.destroy(staging)}).unwrap();
        context.close().unwrap();
        println!("CORE ASYNC_IMAGES PASS submissions=2 copies=3 bytes=256 independent=256 invalid=1");
    }
}

#[cfg(test)]
mod core_reclamation_tests{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn core_async_reclamation_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        let (image,src,dst)=context.buffer_op(|s|{
            let image=s.image_create(8,8,28)?;
            let src=s.create(512)?;let dst=s.create(512)?;
            s.write(src,0,&[0x5a;512])?;
            Ok((image,src,dst))
        }).unwrap();
        let first=context.compute_async_op(&[[21,4,image,src,0,32,0],[21,2,image,dst,0,32,0]]).unwrap();
        let second=context.copy_async_op(&[[src,256,dst,256,256]]).unwrap();
        context.coherent_buffer_op(|s|{
            let prior=s.logical;
            s.image_destroy(image)?;
            assert!(!s.images.contains_key(&image));
            assert_eq!(s.retired_images.front().map(|(n,_)|*n),Some(first));
            assert_eq!(s.logical,prior);
            assert!(s.image_destroy(image).is_err());
            // Nonblocking creation must not retire an unrelated submission.
            let extra=s.create_coherent(64)?;
            assert_eq!(s.progress.pending,Some(second));
            s.retire_buffer(extra)?;
            assert_eq!(s.progress.pending,Some(second));
            let old_limit=s.logical_limit;
            s.logical_limit=s.logical;
            let replacement=s.create_coherent(64)?;
            assert!(s.retired_images.is_empty());
            assert!(s.progress.completed.unwrap()>=first);
            let stats=s.core_stats();
            assert_eq!(stats[0],1);assert_eq!(stats[10],0);
            assert_eq!(stats[12],2);assert_eq!(stats[20],1);assert_eq!(stats[21],1);assert_eq!(stats[22],1);
            s.logical_limit=old_limit;
            s.retire_buffer(replacement)?;
            assert_eq!(s.read_coherent(dst,0,512)?,vec![0x5a;512]);
            Ok(())
        }).unwrap();
        context.wait_ticket(second).unwrap();
        context.buffer_op(|s|{s.destroy(src)?;s.destroy(dst)?;assert_eq!(s.logical,0);s.audit_memory_accounting()}).unwrap();
        context.close().unwrap();
        println!("CORE ASYNC_RECLAIM PASS image_retirement=1 pressure_reclaim=1 independent_allocation=1 bytes=512");
    }
}

#[cfg(test)]
mod core_copy_lane_tests{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn core_parallel_copy_join_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        let size=256*1024u64;
        let (src,dst)=context.buffer_op(|s|{
            assert!(s.copy_lane.is_some());
            let src=s.create(4*size)?;let dst=s.create(4*size)?;
            for i in 0..4{s.write(src,i*size,&vec![0x31+i as u8;size as usize])?;}
            Ok((src,dst))
        }).unwrap();
        let copies:Vec<_>=(0..4).map(|i|[src,i*size,dst,i*size,size]).collect();
        let first=context.copy_async_op(&copies).unwrap();
        let second=context.copy_async_op(&copies).unwrap();
        assert_eq!(second,first+1);
        context.coherent_buffer_op(|s|{
            assert_eq!(s.core_stats.parallel_batches,2);
            assert_eq!(s.progress.pending,Some(second));
            for i in 0..4{assert_eq!(s.read_coherent(dst,i*size,size as usize)?,vec![0x31+i as u8;size as usize]);}
            assert_eq!(s.progress.completed,Some(second));
            Ok(())
        }).unwrap();
        // Copy 0 writes the bytes used by copy 2; the split must be denied.
        let dependent=[[src,0,dst,0,size],[src,size,dst,size,size],
            [dst,0,src,2*size,size],[src,3*size,dst,3*size,size]];
        let last=context.copy_async_op(&dependent).unwrap();
        context.wait_ticket(last).unwrap();
        context.buffer_op(|s|{
            assert_eq!(s.core_stats.parallel_batches,2);
            assert_eq!(s.read(src,2*size,size as usize)?,vec![0x31;size as usize]);
            s.destroy(src)?;s.destroy(dst)
        }).unwrap();
        context.close().unwrap();
        println!("CORE COPY_JOIN PASS split_batches=2 dependent_fallback=1 verified_bytes=1310720");
    }
}

#[cfg(test)]
mod core_managed_residency_tests{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn core_managed_residency_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        context.coherent_buffer_op(|s|{
            let n=65536u64;
            let a=s.create_coherent(n)?;let b=s.create_coherent(n)?;
            s.write_coherent(a,0,&vec![0x31;n as usize])?;
            s.write_coherent(b,0,&vec![0x42;n as usize])?;
            s.manage_buffer(a,true)?;s.manage_buffer(b,true)?;
            let original_limit=s.allocation_limit;
            s.allocation_limit=s.allocated;
            let old_snapshot_limit=s.snapshot_limit;
            s.snapshot_limit=0;
            assert!(matches!(s.create_coherent(n),Err(Error::Limit)));
            assert_eq!(s.evicted_bytes,0);
            assert_eq!(s.read_coherent(a,0,n as usize)?,vec![0x31;n as usize]);
            assert_eq!(s.read_coherent(b,0,n as usize)?,vec![0x42;n as usize]);
            // Reading both in age order leaves a as the oldest candidate.
            s.snapshot_limit=old_snapshot_limit;
            #[cfg(target_os="linux")]
            {
                let old=s.host_reserve;
                s.host_reserve=Some(u64::MAX);
                assert!(matches!(s.create_coherent(n),Err(Error::Limit)));
                assert_eq!(s.evicted_bytes,0);
                s.host_reserve=old;
            }
            let c=s.create_coherent(n)?;
            assert!(s.evicted.contains_key(&a));assert!(s.live.contains_key(&b));
            s.write_coherent(a,8,&[0x76;4])?;
            assert_eq!(s.read_coherent(a,8,4)?,vec![0x76;4]);
            assert!(s.evicted.contains_key(&a));
            let ticket=s.copy_many_async(&[[a,0,c,0,n]])?;
            assert!(s.live.contains_key(&a));assert!(s.evicted.contains_key(&b));
            // In-flight operands are not eviction candidates, even when
            // the actual GPU may already have completed unobserved work.
            assert!(matches!(s.create_coherent(n),Err(Error::Limit)));
            assert_eq!(s.progress.pending,Some(ticket));
            let mut expected=vec![0x31;n as usize];expected[8..12].fill(0x76);
            assert_eq!(s.read_coherent(c,0,n as usize)?,expected);
            assert_eq!(s.read_coherent(b,0,n as usize)?,vec![0x42;n as usize]);
            assert_eq!(s.managed_stats()[4..],[2,1]);
            s.allocation_limit=original_limit;
            s.manage_buffer(b,false)?;
            assert_eq!(s.read_coherent(b,0,n as usize)?,vec![0x42;n as usize]);
            s.retire_buffer(a)?;s.retire_buffer(b)?;s.retire_buffer(c)?;
            assert_eq!(s.logical,0);assert_eq!(s.allocated,0);
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
        println!("CORE MANAGED_RESIDENCY PASS evictions=2 restores=2 pending_protected=1 bytes=65536");
    }
}

#[cfg(test)]
mod deferred_image_heap_controls{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn deferred_image_heap_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            s.deferred_image_heaps=true;
            let (bytes,align)=s.image_requirements_with_usage(16,16,28,None)?;
            assert_eq!(align,PLACEMENT_ALIGN);
            let before=(s.logical,s.allocated);
            let unused=s.image_heap_create(bytes)?;
            assert_eq!(s.allocated,before.1);
            s.audit_memory_accounting()?;
            s.image_heap_destroy(unused)?;
            assert_eq!((s.logical,s.allocated),before);
            let heap=s.image_heap_create(bytes)?;
            assert!(s.image_heaps[&heap].memory==vk::DeviceMemory::null());
            assert!(matches!(s.image_placed_create(heap,align,16,16,28),Err(Error::Invalid)));
            let limit=s.allocation_limit;
            s.allocation_limit=s.allocated;
            assert!(matches!(s.image_placed_create(heap,0,16,16,28),Err(Error::Limit)));
            assert_eq!(s.allocated,before.1);
            assert!(s.image_heaps[&heap].ranges.is_empty());
            assert!(s.image_heaps[&heap].memory==vk::DeviceMemory::null());
            s.audit_memory_accounting()?;
            s.allocation_limit=limit;
            let image=s.image_placed_create(heap,0,16,16,28)?;
            assert_eq!(s.allocated,before.1+bytes);
            s.audit_memory_accounting()?;
            s.image_destroy(image)?;
            assert_eq!(s.allocated,before.1+bytes);
            let image=s.image_placed_create(heap,0,16,16,28)?;
            s.image_heap_destroy(heap)?;
            assert_eq!(s.allocated,before.1+bytes);
            s.image_destroy(image)?;
            assert_eq!((s.logical,s.allocated),before);
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
        println!("CORE DEFERRED_IMAGE_HEAP PASS unused=1 rollback=1 retained=1 cleanup=1");
    }

    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn shared_image_heap_async_reuse_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        let (heap,first,second,staging,extent)=context.buffer_op(|s|{
            let (extent,_)=s.image_requirements_with_usage(16,16,28,None)?;
            let heap=s.image_heap_create(extent*3)?;
            let first=s.image_placed_create(heap,0,16,16,28)?;
            let second=s.image_placed_create(heap,extent,16,16,28)?;
            let staging=s.create(4096)?;
            s.write(staging,0,&[0x35;1024])?;
            s.write(staging,1024,&[0x79;1024])?;
            s.image_batch(&[[4,first,staging,0,64,0],[4,second,staging,1024,64,0]])?;
            Ok((heap,first,second,staging,extent))
        }).unwrap();
        let ticket=context.compute_async_op(&[[21,2,first,staging,2048,64,0]]).unwrap();
        let (replacement,third)=context.coherent_buffer_op(|s|{
            let physical=s.allocated;
            s.image_destroy(first)?;
            assert!(!s.images.contains_key(&first));
            assert_eq!(s.progress.pending,Some(ticket));
            assert_eq!(s.retired_images.front().map(|(n,_)|*n),Some(ticket));
            assert_eq!(s.image_heaps[&heap].ranges.len(),2);
            let third=s.image_placed_create(heap,extent*2,16,16,28)?;
            assert_eq!(s.progress.pending,Some(ticket));
            assert!(matches!(s.image_placed_create(heap,extent,16,16,28),Err(Error::Invalid)));
            assert_eq!(s.progress.pending,Some(ticket));
            let replacement=s.image_placed_create(heap,0,16,16,28)?;
            assert_ne!(replacement,first);
            assert!(s.retired_images.is_empty());
            assert!(s.progress.completed.is_some_and(|n|n>=ticket));
            assert_eq!(s.allocated,physical);
            assert_eq!(s.read(staging,2048,1024)?,vec![0x35;1024]);
            s.audit_memory_accounting()?;
            Ok((replacement,third))
        }).unwrap();
        context.buffer_op(|s|{
            s.image_batch(&[[2,second,staging,3072,64,0]])?;
            assert_eq!(s.read(staging,3072,1024)?,vec![0x79;1024]);
            s.image_destroy(replacement)?;s.image_destroy(third)?;
            Ok(())
        }).unwrap();
        let ticket=context.compute_async_op(&[[21,2,second,staging,3072,64,0]]).unwrap();
        context.coherent_buffer_op(|s|{
            s.image_heap_destroy(heap)?;
            s.image_destroy(second)?;
            assert!(s.image_heaps.contains_key(&heap));
            assert_eq!(s.retired_images.front().map(|(n,_)|*n),Some(ticket));
            s.audit_memory_accounting()
        }).unwrap();
        context.wait_ticket(ticket).unwrap();
        context.buffer_op(|s|{
            assert!(!s.image_heaps.contains_key(&heap));
            assert_eq!(s.read(staging,3072,1024)?,vec![0x79;1024]);
            s.destroy(staging)?;
            assert_eq!((s.logical,s.allocated),(0,0));
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
        println!("CORE SHARED_IMAGE_ASYNC_REUSE PASS unrelated_placement=1 live_overlap=1 retired_reuse=1 close_retained=1 bytes=2048");
    }

    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn independent_image_heap_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        let (heap,first,second,staging,cap,first_bytes,second_bytes)=context.buffer_op(|s|{
            s.independent_image_heaps=true;
            let (bytes,align)=s.image_requirements_with_usage(16,16,28,None)?;
            let heap=s.image_heap_create(bytes*8)?;
            let staging=s.create(4096)?;
            let initial=s.allocated;
            let cap=s.allocation_limit;
            s.allocation_limit=initial+bytes*2;
            let first=s.image_placed_create(heap,0,16,16,28)?;
            let second=s.image_placed_create(heap,bytes*3,16,16,28)?;
            let first_bytes=s.images[&first].allocated;
            let second_bytes=s.images[&second].allocated;
            assert!(first_bytes>0&&second_bytes>0&&first_bytes+second_bytes<=bytes*2);
            assert_ne!(s.images[&first].memory,s.images[&second].memory);
            assert_eq!(s.images[&second].physical_extent(),(0,second_bytes));
            assert_eq!(s.allocated,initial+first_bytes+second_bytes);
            assert!(s.image_heaps[&heap].memory==vk::DeviceMemory::null());
            assert!(matches!(s.image_placed_create(heap,0,16,16,28),Err(Error::Invalid)));
            assert!(matches!(s.image_placed_create(heap,bytes*8,16,16,28),Err(Error::Invalid)));
            assert_eq!(align,PLACEMENT_ALIGN);
            s.allocation_limit=s.allocated;
            assert!(matches!(s.image_placed_create(heap,bytes*5,16,16,28),Err(Error::Limit)));
            assert_eq!(s.image_heaps[&heap].ranges.len(),2);
            s.write(staging,0,&[0x35;1024])?;
            s.write(staging,1024,&[0x79;1024])?;
            s.image_batch(&[[4,first,staging,0,64,0],[4,second,staging,1024,64,0]])?;
            s.audit_memory_accounting()?;
            Ok((heap,first,second,staging,cap,first_bytes,second_bytes))
        }).unwrap();
        let ticket=context.compute_async_op(&[[21,2,first,staging,2048,64,0]]).unwrap();
        context.coherent_buffer_op(|s|{
            let physical=s.allocated;
            s.image_destroy(first)?;
            assert!(!s.images.contains_key(&first));
            assert_eq!(s.retired_images.front().map(|(n,_)|*n),Some(ticket));
            assert_eq!(s.allocated,physical);
            assert_eq!(s.image_heaps[&heap].ranges.len(),2);
            s.audit_memory_accounting()?;
            Ok(())
        }).unwrap();
        context.wait_ticket(ticket).unwrap();
        context.buffer_op(|s|{
            assert_eq!(s.read(staging,2048,1024)?,vec![0x35;1024]);
            assert_eq!(s.image_heaps[&heap].ranges.len(),1);
            let remaining=s.allocated;
            assert_eq!(remaining,s.live[&staging].allocated+second_bytes);
            let replacement=s.image_placed_create(heap,0,16,16,28)?;
            assert_ne!(replacement,first);
            assert_eq!(s.allocated,remaining+first_bytes);
            s.image_batch(&[[2,second,staging,3072,64,0]])?;
            assert_eq!(s.read(staging,3072,1024)?,vec![0x79;1024]);
            s.image_heap_destroy(heap)?;
            s.image_destroy(replacement)?;s.image_destroy(second)?;
            s.destroy(staging)?;
            s.allocation_limit=cap;
            assert_eq!((s.logical,s.allocated),(0,0));
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
        println!("CORE INDEPENDENT_IMAGE_HEAP PASS partial=1 overlap=1 rollback=1 async_retire=1 bytes=2048");
    }

    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn pressure_image_heap_reclaim_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            s.deferred_image_heaps=true;
            let (bytes,_)=s.image_requirements_with_usage(16,16,28,None)?;
            let baseline=(s.logical,s.allocated);
            let staging=s.create(2048)?;
            let live_heap=s.image_heap_create(bytes)?;
            let idle_heap=s.image_heap_create(bytes)?;
            let next_heap=s.image_heap_create(bytes)?;
            let live=s.image_placed_create(live_heap,0,16,16,28)?;
            let idle=s.image_placed_create(idle_heap,0,16,16,28)?;
            s.write(staging,0,&[0x5a;1024])?;
            s.image_batch(&[[4,live,staging,0,64,0]])?;
            s.image_destroy(idle)?;
            let limit=s.allocation_limit;
            let physical=s.allocated;
            s.allocation_limit=physical;
            let next=s.image_placed_create(next_heap,0,16,16,28)?;
            assert_eq!(s.allocated,physical);
            assert!(s.image_heaps[&idle_heap].memory==vk::DeviceMemory::null());
            assert!(s.image_heaps[&live_heap].memory!=vk::DeviceMemory::null());
            assert!(matches!(s.image_placed_create(idle_heap,0,16,16,28),Err(Error::Limit)));
            s.audit_memory_accounting()?;
            s.image_destroy(next)?;
            let restored=s.image_placed_create(idle_heap,0,16,16,28)?;
            assert_ne!(idle,restored);
            assert!(s.image_heaps[&next_heap].memory==vk::DeviceMemory::null());
            assert_eq!(s.allocated,physical);
            s.image_batch(&[[2,live,staging,1024,64,0]])?;
            assert_eq!(s.read(staging,1024,1024)?,vec![0x5a;1024]);
            s.write(staging,0,&[0xa6;1024])?;
            s.image_batch(&[[4,restored,staging,0,64,0],[2,restored,staging,1024,64,0]])?;
            assert_eq!(s.read(staging,1024,1024)?,vec![0xa6;1024]);
            s.allocation_limit=limit;
            s.image_destroy(restored)?;s.image_destroy(live)?;
            for heap in [live_heap,idle_heap,next_heap]{s.image_heap_destroy(heap)?;}
            s.destroy(staging)?;
            assert_eq!((s.logical,s.allocated),baseline);
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
        println!("CORE IMAGE_HEAP_PRESSURE PASS trims=2 live_protected=1 rematerialized=1 bytes=2048");
    }
}

#[cfg(test)]
mod integer_attachment_controls{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn general_integer_attachment_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            let mut supported=0;let mut unsupported=0;let mut pixels=0u64;
            for dxgi in [3,4,12,14,17,18,30,32,36,38,42,43,50,52,57,59,62,64]{
                let (signed,bits)=crate::retail_format::integer_color(dxgi).unwrap();
                let f=crate::retail_format::info(dxgi).unwrap();
                let (w,h) = if dxgi==42{(640u32,1440u32)}else{(17,9)};
                let (bytes,align)=match s.image_requirements_with_usage(w,h,dxgi,Some(5)){
                    Ok(v)=>v,Err(Error::Invalid) if !matches!(dxgi,42|43)=>{unsupported+=1;continue;},Err(e)=>return Err(e)
                };
                let n=u64::from(w)*u64::from(h)*u64::from(f.typed.bytes);
                assert!(bytes>=n&&align==65536&&bytes%align==0);
                let image=s.image_create_with_usage(w,h,dxgi,5,None)?;
                let srv=s.retail_native_view(image,1,dxgi,5768,9,None,(0,1))?;
                let uav=s.retail_native_view(image,2,dxgi,5768,9,None,(0,1))?;
                assert!(s.resolve_descriptor_view(&srv,1).is_some());
                assert!(s.resolve_descriptor_view(&uav,2).is_some());
                // The buffer allocator requires four-byte size alignment;
                // image transfer length still follows the exact texel extent.
                let staging_bytes=n.checked_add(3).ok_or(Error::Limit)?&!3;
                let staging=s.create(staging_bytes)?;
                s.write(staging,0,&vec![0xa5;staging_bytes as usize])?;
                let invalid=u64::from(0.5f32.to_bits());
                assert!(s.image_batch(&[[1,image,invalid,invalid,invalid,invalid]]).is_err());
                assert!(!s.images[&image].initialized);
                let value=if signed{-7i32}else{7};
                let wire=u64::from((value as f32).to_bits());
                s.image_batch(&[[1,image,wire,wire,wire,wire],[2,image,staging,0,u64::from(w)*u64::from(f.typed.bytes),0]])?;
                let component=value.to_le_bytes();
                let expected=&component[..(bits/8) as usize];
                let data=s.read(staging,0,n as usize)?;
                assert!(data.chunks_exact(expected.len()).all(|v|v==expected),"integer readback dxgi={dxgi}");
                if staging_bytes>n{
                    assert_eq!(s.read(staging,n,(staging_bytes-n) as usize)?,vec![0xa5;(staging_bytes-n) as usize],"staging tail dxgi={dxgi}");
                }
                println!("V07 INTEGER_ATTACHMENT_CASE PASS format={dxgi} pixels={} staging_bytes={staging_bytes}",u64::from(w)*u64::from(h));
                s.destroy(staging)?;s.image_destroy(image)?;
                supported+=1;pixels+=u64::from(w)*u64::from(h);
            }
            assert_eq!(supported+unsupported,18);
            println!("V07 INTEGER_ATTACHMENT_MATRIX PASS supported={supported} unsupported={unsupported} pixels={pixels} exact_r32=1");
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
    }
}

#[cfg(test)]
mod aligned_reservation_controls{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn aligned_mip_reservation_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            let desc=crate::xg::TypedLayout{width:160,height:90,layers:1,mips:5,format:54,layout:258,flags:0x00300004,alignment:4096};
            assert_eq!(desc.requirements().unwrap(),(45056,4096));
            let image=s.typed_xg_create(desc,None)?;
            let mut end=0;
            for m in 0..5{
                let (off,size)=s.typed_xg_span(image,m)?;
                end=end.max(off+size);
                let (_,plan)=desc.projected_plan(m,0).unwrap();
                let input=vec![0x51;plan.linear_bytes as usize];
                let mut tiled=vec![0xa7;size as usize];
                plan.retile(&input,&mut tiled).unwrap();
                s.typed_xg_transfer(image,m,&tiled,false)?;
                assert_eq!(s.typed_xg_transfer(image,m,&vec![0xa7;size as usize],true)?,tiled);
            }
            assert_eq!(end,41984);
            assert!(s.typed_xg_create(crate::xg::TypedLayout{width:1024,..desc},None).is_err());
            s.image_destroy(image)?;
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
        println!("P0 ALIGNED_MIP_RESERVATION PASS mips=5 payload=41984 reservation=45056");
    }
}

#[cfg(test)]
mod native_mip_controls{
    use super::*;
    #[test]
    fn indirect_graphics_records(){
        use crate::vertex_input::{DrawRequest,IndexView};
        let mut template=DrawRequest{image:1,pipeline:2,count:1,instances:1,first:0,base_vertex:0,first_instance:0,
            index:None,vertices:vec![],roots:vec![]};
        let wire=|words:&[u32]|words.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
        let data=wire(&[3,2,7,9,0xdeadbeef,0,1,0,0]);
        let draws=decode_indirect_draws(&template,&data,2,20).unwrap();
        assert_eq!(draws.len(),1);
        assert_eq!((draws[0].count,draws[0].instances,draws[0].first,draws[0].first_instance),(3,2,7,9));
        assert!(decode_indirect_draws(&template,&data[..35],2,20).is_err());
        assert!(decode_indirect_draws(&template,&wire(&[2,1,u32::MAX,0]),1,16).is_err());
        assert!(decode_indirect_draws(&template,&wire(&[1048577,1,0,0]),1,16).is_err());
        template.index=Some(IndexView{resource:3,offset:0,bytes:64,dxgi:42});
        let draws=decode_indirect_draws(&template,&wire(&[6,1,4,(-3i32) as u32,11]),1,20).unwrap();
        assert_eq!((draws[0].first,draws[0].base_vertex,draws[0].first_instance),(4,-3,11));
        assert_eq!(draws[0].index,template.index);
        assert!(indirect_draw_extent(65,20,20).is_err());
        assert!(indirect_draw_extent(1,16,20).is_err());
        assert!(indirect_draw_extent(1,21,20).is_err());
        assert_eq!(indirect_draw_extent(2,32,20).unwrap(),52);
    }
    #[test]
    fn indirect_dispatch_records(){
        let mut data=Vec::new();
        for row in [[4u32,2,1,0xdeadbeef],[0,2,1,0x12345678],[8,1,1,0]]{
            data.extend(row.into_iter().flat_map(u32::to_le_bytes));
        }
        assert_eq!(decode_indirect_dispatch(7,&data[..44],3,16,[8,8,8]).unwrap(),vec![[79,7,4,2,1,0,0],[79,7,8,1,1,0,0]]);
        assert!(decode_indirect_dispatch(7,&data[..44],3,16,[7,8,8]).is_err());
        assert!(decode_indirect_dispatch(7,&data[..43],3,16,[8,8,8]).is_err());
        assert!(decode_indirect_dispatch(7,&data[..44],3,8,[8,8,8]).is_err());
    }
    #[test]
    fn rectangular_coverage_union(){
        let mut c=RectCoverage::default();
        c.insert(CopyRect{x:0,y:0,w:4,h:3}).unwrap();
        c.insert(CopyRect{x:4,y:0,w:4,h:2}).unwrap();
        assert!(!c.covers(CopyRect::full(8,3)));
        c.insert(CopyRect{x:4,y:2,w:4,h:1}).unwrap();
        assert!(c.covers(CopyRect::full(8,3)));
        assert!(!c.covers(CopyRect::full(9,3)));
        assert!(CopyRect::unpack(0x0003_0004_0002_0001).fits(5,5));
        assert!(!CopyRect::unpack(0x0003_0004_0002_0001).fits(4,5));
    }
    #[test]
    #[ignore="requires Vulkan transfer-capable device"]
    fn native_rectangular_copies_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let desc=crate::xg::TypedLayout{width:8,height:8,layers:2,mips:2,format:28,layout:0,flags:0x00300000,alignment:0};
            let a=s.native_mip_create(desc,None)?;let b=s.native_mip_create(desc,None)?;
            let staging=s.create(4096)?;let readback=s.create(4096)?;
            let rect=|x:u64,y:u64,w:u64,h:u64|x|(y<<16)|(w<<32)|(h<<48);
            let pitch=(2u64<<32)|256; // layer 1, mip 0
            s.write(staging,0,&vec![0x31;2048])?;
            s.write(readback,0,&vec![0xa7;4096])?;
            let upload=[17,a,staging,0,pitch,rect(0,0,4,8)];
            let gap=[16,a,readback,0,pitch,rect(0,0,8,8)];
            assert!(s.image_batch(&[upload,gap]).is_err());
            assert!(s.images[&a].defined_regions.is_empty());
            s.image_batch(&[upload])?;
            assert!(s.image_batch(&[gap]).is_err());
            assert!(s.image_batch(&[[13,a,readback,0,256,2]]).is_err());
            s.image_batch(&[[16,a,readback,0,pitch,rect(0,0,4,8)]])?;
            for row in s.read(readback,0,2048)?.chunks_exact(256){
                assert_eq!(&row[..16],&[0x31;16]);assert!(row[16..].iter().all(|v|*v==0xa7));
            }
            s.write(staging,0,&vec![0x72;2048])?;
            s.image_batch(&[[17,a,staging,0,pitch,rect(4,0,4,8)]])?;
            assert!(s.images[&a].defined_lines.contains_key(&2));
            assert!(s.images[&a].defined_regions.is_empty());
            // Copy source halves in reverse order into the selected mip/layer.
            let indices=(2u64<<32)|2;
            let extent=(8u64<<32)|4;
            s.ordered_batch(&[[21,18,b,a,indices,rect(4,0,0,0),extent],
                [21,18,b,a,indices,rect(0,0,4,0),extent]])?;
            s.image_batch(&[[13,b,readback,0,256,2]])?;
            for row in s.read(readback,0,2048)?.chunks_exact(256){
                assert_eq!(&row[..16],&[0x72;16]);assert_eq!(&row[16..32],&[0x31;16]);
                assert!(row[32..].iter().all(|v|*v==0xa7));
            }
            assert!(s.image_batch(&[[16,b,readback,0,256,rect(0,0,1,1)]]).is_err());
            assert!(s.image_batch(&[[18,b,a,indices,rect(7,0,0,0),extent]]).is_err());
            s.image_destroy(a)?;s.image_destroy(b)?;s.destroy(staging)?;s.destroy(readback)?;
            s.audit_memory_accounting()
        }).unwrap();ctx.close().unwrap();
        println!("V07 RECTANGULAR_COPIES PASS partial=1 promotion=1 ordered=1 mip_layer=1 padding=1 rollback=1");
    }
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn native_alpha_linear_2d_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let mut cases=0;
            for (width,height) in [(257,13),(2048,2048)]{
                let desc=crate::xg::LinearDesc{dimension:3,width,height,layers:1,mips:1,format:65,flags:0x300000,requested:0};
                let layout=desc.plan().map_err(|_|Error::Invalid)?;
                assert_eq!(layout.pitch,u64::from(width).next_multiple_of(256));
                let (size,align)=match s.linear_requirements(desc){
                    Ok(pair)=>pair,
                    Err(Error::Invalid) if !s.maintenance5=>{
                        println!("V07 ALPHA_LINEAR_2D UNSUPPORTED maintenance5=0");return Ok(());
                    },
                    Err(e)=>return Err(e),
                };
                assert_eq!((size,align),(layout.pitch*u64::from(height),256));
                assert!(s.linear_requirements(crate::xg::LinearDesc{flags:0x300004,..desc}).is_err());
                let image=s.linear_create(desc)?;
                let pitch=layout.pitch as usize;
                let mut input=vec![0x51;size as usize];let mut expected=vec![0xa7;size as usize];
                for y in 0..height as usize{for x in 0..width as usize{
                    let v=((x*17+y*31)%251) as u8;input[y*pitch+x]=v;expected[y*pitch+x]=v;
                }}
                s.xg_line_transfer(image,&input,false)?;
                assert_eq!(s.xg_line_transfer(image,&vec![0xa7;size as usize],true)?,expected);
                let _view=s.retail_native_view(image,1,65,5768,9,None,(0,1))?;
                s.image_destroy(image)?;
                assert!(s.xg_line_transfer(image,&input,true).is_err());
                println!("V07 ALPHA_LINEAR_2D_CASE width={width} height={height} bytes={size} alignment={align}");
                cases+=1;
            }
            s.audit_memory_accounting()?;
            assert_eq!(cases,2);
            println!("V07 ALPHA_LINEAR_2D PASS cases=2");
            Ok(())
        }).unwrap();ctx.close().unwrap();
    }
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn native_bc_roundtrip_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let mut cases=0;
            for format in [71,72,74,75,77,78,80,81,83,84,95,96,98,99]{
                let f=crate::retail_format::block_info(format).unwrap();
                let desc=crate::xg::TypedLayout{width:33,height:19,layers:2,mips:6,format,layout:0,flags:0x00300000,alignment:0};
                let (size,align)=s.native_mip_requirements(desc)?;
                assert!(align>=65536&&size%align==0);
                assert!(s.native_mip_requirements(crate::xg::TypedLayout{flags:4,..desc}).is_err());
                let pool=s.image_heap_create(size)?;
                let a=s.native_mip_create(desc,None)?;
                let b=s.native_mip_create(desc,Some((pool,0)))?;
                let staging=s.create(4096)?;let read=s.create(4096)?;
                for sub in 0..12u64{
                    let w=(33u32>>(sub%6)).max(1);let h=(19u32>>(sub%6)).max(1);
                    let rows=h.div_ceil(4) as usize;let row=(w.div_ceil(4)*f.typed.bytes) as usize;
                    s.write(staging,0,&vec![sub as u8+1;rows*256])?;
                    s.image_batch(&[[14,a,staging,0,256,sub]])?;
                    assert!(s.image_batch(&[[13,b,read,0,256,sub]]).is_err());
                    s.image_batch(&[[15,b,a,sub,sub,0]])?;
                    s.write(read,0,&vec![0xa7;rows*256])?;
                    s.image_batch(&[[13,b,read,0,256,sub]])?;
                    let bytes=s.read(read,0,rows*256)?;
                    for r in bytes.chunks_exact(256){
                        assert!(r[..row].iter().all(|&x|x==sub as u8+1));
                        assert!(r[row..].iter().all(|&x|x==0xa7));
                    }
                }
                let _view=s.retail_native_view(b,1,format,5768,13,Some((0,2)),(0,6))?;
                s.image_destroy(a)?;s.image_destroy(b)?;s.image_heap_destroy(pool)?;
                s.destroy(staging)?;s.destroy(read)?;cases+=1;
            }
            // Exact launch-433 dimensions: default must be accepted. Small
            // placement is conditional on the real device's requirements.
            let d=crate::xg::TypedLayout{width:256,height:256,layers:1,mips:2,format:99,layout:0,flags:0x00300000,alignment:0};
            let (size,align)=s.native_mip_requirements(d)?;
            assert!(size>=81920&&align>=65536);
            println!("V07 NATIVE_BC_EXACT format=99 requested=0 size={size} alignment={align} accepted=1");
            match s.native_mip_requirements(crate::xg::TypedLayout{alignment:4096,..d}){
                Ok((size,align))=>{
                    assert!(size>=81920&&align==4096);
                    let a=s.native_mip_create(crate::xg::TypedLayout{alignment:4096,..d},None)?;
                    s.image_destroy(a)?;
                    println!("V07 NATIVE_BC_EXACT format=99 requested=4096 size={size} alignment={align} accepted=1");
                },
                Err(Error::Invalid)=>println!("V07 NATIVE_BC_EXACT format=99 requested=4096 accepted=0"),
                Err(e)=>return Err(e),
            }
            s.audit_memory_accounting()?;
            assert_eq!(cases,14);
            Ok(())
        }).unwrap();ctx.close().unwrap();
        println!("V07 NATIVE_BC_ROUNDTRIP PASS formats=14");
    }
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn native_mip_placement_vulkan(){
        let mut context=crate::host::Context::session(0).unwrap();
        context.buffer_op(|s|{
            let mut cases=0;let mut subresources=0;
            for (format,texel,flags) in [(28,4,0),(42,4,4),(54,2,4),(61,1,0)]{
                let desc=crate::xg::TypedLayout{width:33,height:19,layers:2,mips:6,format,layout:0,flags:0x00300000|flags,alignment:0};
                let (size,align)=s.native_mip_requirements(desc)?;
                assert!(align>=65536&&size%align==0);
                assert!(s.native_mip_requirements(crate::xg::TypedLayout{layout:258,..desc}).is_err());
                assert!(s.native_mip_requirements(crate::xg::TypedLayout{flags:0x80000000,..desc}).is_err());
                let pool=s.image_heap_create(size*2)?;
                let a=s.native_mip_create(desc,Some((pool,0)))?;
                assert!(s.native_mip_create(desc,Some((pool,0))).is_err());
                assert!(s.native_mip_create(desc,Some((pool,1))).is_err());
                let b=s.native_mip_create(desc,Some((pool,size)))?;
                let src=s.native_mip_create(desc,None)?;
                assert!(s.typed_xg_span(src,0).is_err());
                let view=s.retail_native_view(src,1,format,5768,13,Some((0,2)),(0,6))?;
                assert!(s.resolve_descriptor_view(&view,1).is_none());
                let upload=s.create(16384)?;let readback=s.create(16384)?;
                assert!(s.image_batch(&[[13,src,readback,0,256,0]]).is_err());
                for sub in 0..12u64{
                    let h=(19u32>>(sub%6)).max(1);
                    let n=(256*h) as usize;
                    s.write(upload,0,&vec![sub as u8+1;n])?;
                    s.image_batch(&[[14,src,upload,0,256,sub]])?;
                    subresources+=1;
                }
                s.image_batch(&[[5,a,src,0,0,0],[5,b,a,0,0,0]])?;
                for sub in 0..12u64{
                    let w=(33u32>>(sub%6)).max(1);let h=(19u32>>(sub%6)).max(1);let n=(256*h) as usize;
                    s.write(readback,0,&vec![0xa7;n])?;
                    s.image_batch(&[[13,b,readback,0,256,sub]])?;
                    let bytes=s.read(readback,0,n)?;
                    for row in bytes.chunks_exact(256){
                        assert!(row[..(w*texel) as usize].iter().all(|&x|x==sub as u8+1));
                        assert!(row[(w*texel) as usize..].iter().all(|&x|x==0xa7));
                    }
                }
                s.image_destroy(a)?;s.image_destroy(b)?;s.image_destroy(src)?;
                let reuse=s.native_mip_create(desc,Some((pool,0)))?;
                s.image_destroy(reuse)?;s.image_heap_destroy(pool)?;
                s.destroy(upload)?;s.destroy(readback)?;cases+=1;
            }
            assert_eq!(subresources,48);
            s.audit_memory_accounting()?;
            println!("P0 NATIVE_MIP_PLACEMENT PASS cases={cases} subresources={subresources}");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
}

#[cfg(test)]
mod inline_constant_dispatch_controls{
    use super::*;
    #[test]
    #[ignore="requires Vulkan 1.3, validation and glslc"]
    fn retail_inline_constant_dispatch_vulkan(){
        use std::{io::Write,process::{Command,Stdio}};
        let mut compiler=Command::new("glslc").args(["-fshader-stage=compute","-o","-","-"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        compiler.stdin.take().unwrap().write_all(br#"#version 450
layout(local_size_x=1) in;
layout(set=0,binding=2055,std140) uniform Inline {float value;} params;
layout(set=1,binding=1029,rgba32f) uniform writeonly image2D dst;
void main(){imageStore(dst,ivec2(gl_GlobalInvocationID.xy),vec4(params.value));}
"#).unwrap();
        let out=compiler.wait_with_output().unwrap();assert!(out.status.success());
        let words=ash::util::read_spv(&mut std::io::Cursor::new(out.stdout)).unwrap();
        let (library,request)=crate::retail_compute::Library::inline_control(words).unwrap();
        let mut context=crate::host::Context::session(32).unwrap();
        context.buffer_op(|s|{
            s.retail_compute=Some(library);
            let pipe=s.retail_compute_create(&request)?;
            assert_eq!(s.typed_binding_masks(pipe)?,[0,1,0]);
            assert_eq!(s.typed_dispatch_profile(pipe)?,[0,1,0,1,0]);
            let a=s.image_create_with_usage(4,2,2,5,None)?;
            let b=s.image_create_with_usage(4,2,2,5,None)?;
            let staging=s.create(256)?;
            s.image_batch(&[[1,a,0,0,0,0],[1,b,0,0,0,0]])?;
            let akey=s.retail_native_view(a,2,2,5768,9,None,(0,1))?;
            let bkey=s.retail_native_view(b,2,2,5768,9,None,(0,1))?;
            let mut values=[0;64];values[0]=3.5f32.to_bits();
            assert!(s.capture_image_table(pipe,&[akey]).is_err());
            assert!(s.capture_image_table_constants(pipe,&[akey],0,&values).is_err());
            values[1]=1;assert!(s.capture_image_table_constants(pipe,&[akey],1,&values).is_err());values[1]=0;
            let prior=s.logical;
            let first=s.capture_image_table_constants(pipe,&[akey],1,&values)?;
            values[0]=(-2.25f32).to_bits();
            let second=s.capture_image_table_constants(pipe,&[bkey],1,&values)?;
            assert_eq!(s.logical,prior+8);assert_eq!(s.inline_constant_buffers.len(),2);
            s.audit_memory_accounting()?;
            assert!(s.compute_destroy(pipe).is_err());assert!(s.image_destroy(a).is_err());
            let ticket=s.ordered_compute_async(&[[79,first,4,2,1,0,0],[79,second,4,2,1,0,0]])?;
            s.release_image_table(first)?;
            assert!(s.progress.completed.unwrap_or(0)>=ticket);
            assert_eq!(s.inline_constant_buffers.len(),1);
            s.release_image_table(second)?;assert!(s.inline_constant_buffers.is_empty());
            assert_eq!(s.logical,prior);assert!(s.release_image_table(first).is_err());
            s.image_batch(&[[2,a,staging,0,64,0],[2,b,staging,128,64,0]])?;
            let bytes=s.read(staging,0,256)?;
            for (region,expected) in [(&bytes[..128],3.5f32),(&bytes[128..],-2.25f32)]{
                assert!(region.chunks_exact(4).all(|v|v==expected.to_le_bytes()));
            }
            s.compute_destroy(pipe)?;s.image_destroy(a)?;s.image_destroy(b)?;s.destroy(staging)?;
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
        println!("V07 INLINE_CONSTANT_DISPATCH_CONTROL PASS dispatches=2 pixels=16 missing_rejected=1 retirement=1 accounting=1");
    }
}

#[cfg(test)]
mod native_graphics_heap_controls{
    #[test]
    #[ignore="requires Vulkan 1.3, validation and glslc"]
    fn graphics_heap_native_vulkan(){
        let mut context=crate::host::Context::session(34).unwrap();
        context.buffer_op(|s|{
            crate::gpu::qualify_graphics_heap_native(&s.instance,s.physical,&s.device,s.family,s.queue)
                .map_err(|why|{eprintln!("graphics heap native control: {why}");super::Error::Backend})
        }).unwrap();
        context.close().unwrap();
    }
}

#[cfg(test)]
mod aperture_pointer_tests{
    use super::*;
    #[test]
    #[ignore="requires Vulkan, buffer device address and a configured GPU arena"]
    fn graphics_physical_table_vulkan(){
        use crate::containers::{GraphicsPhysicalBindings,GraphicsPhysicalResource};
        let mut context=crate::host::Context::session(34).unwrap();
        context.buffer_op(|s|{
            let buffer=s.committed_create(256)?;
            let image=s.image_create_with_usage(4,4,28,0,None)?;
            let key=s.retail_native_view(image,1,28,5768,9,None,(0,1))?;
            let readback=s.create(96)?;
            let plan=GraphicsPhysicalBindings{resources:vec![
                GraphicsPhysicalResource{class:0,space:1,register:2,byte_offset:0},
                GraphicsPhysicalResource{class:2,space:1,register:4,byte_offset:64}],inline:None};
            let a=GraphicsPhysicalRow{byte_offset:0,source:GraphicsPhysicalSource::Sampled(key)};
            let b=GraphicsPhysicalRow{byte_offset:64,source:GraphicsPhysicalSource::RawBuffer{resource:buffer,offset:16,bytes:64}};
            let raw=crate::descriptor::raw_buffer_vsharp(s.arena_offset(buffer,16,64)?,64).unwrap();
            let before=s.logical;
            assert!(s.capture_graphics_physical_table(&plan,&[a]).is_err());
            let mut bad_key=key;bad_key[7]^=1;
            assert!(s.capture_graphics_physical_table(&plan,&[GraphicsPhysicalRow{source:GraphicsPhysicalSource::Sampled(bad_key),..a},b]).is_err());
            assert_eq!(s.logical,before);
            let root=crate::rootsig::Signature{version:2,flags:0x801,static_samplers:vec![],parameters:vec![
                crate::rootsig::Parameter{visibility:0,binding:crate::rootsig::Binding::Table(vec![
                    crate::rootsig::Range{kind:0,count:1,register:2,space:1,flags:1,offset:7},
                    crate::rootsig::Range{kind:2,count:1,register:4,space:1,flags:1,offset:u32::MAX}])},
                crate::rootsig::Parameter{visibility:0,binding:crate::rootsig::Binding::Constants{register:500,space:0,words:2}}]};
            let slots=BTreeMap::from([((0,7),a.source),((0,8),b.source)]);
            assert!(s.capture_graphics_root_table(&root,5,0,&plan,&slots,false).is_err());
            assert!(s.capture_graphics_root_table(&root,5,1,&plan,&slots,true).is_err());
            assert!(s.capture_graphics_root_table(&root,5,0,&plan,&BTreeMap::from([((0,0),a.source),((0,1),b.source)]),true).is_err());
            let (id,offset)=s.capture_graphics_root_table(&root,5,0,&plan,&slots,true)?;
            assert_eq!(offset%32,0);assert_ne!(offset,0);
            assert_eq!(s.graphics_physical_tables.len(),1);
            assert!(s.placed_destroy(buffer).is_err());
            assert!(s.placed_destroy(id).is_err());
            assert!(s.image_destroy(image).is_err());
            s.copy(id,0,readback,0,96)?;
            let result=s.read(readback,0,96)?;
            let key_bytes:Vec<_>=key.iter().flat_map(|v|v.to_le_bytes()).collect();
            assert_eq!(&result[..32],key_bytes.as_slice());
            assert_eq!(&result[32..64],&[0;32]);
            assert_eq!(&result[64..],&raw);
            s.audit_memory_accounting()?;
            use crate::rootsig::{GraphicsArgumentPlan,GraphicsWordMapping,GraphicsWordSource};
            let signature=root.clone();
            let point=[146,0,(1<<26)|(1<<29),0];let repeat=[0,0,(1<<26)|(1<<29),0];
            assert!(s.capture_graphics_sampler_table(&[([0;4],false)]).is_err());
            let (sid,so)=s.capture_graphics_sampler_table(&[(point,false),(repeat,false)])?;
            s.copy(sid,0,readback,0,32)?;
            let expected:Vec<_>=point.into_iter().chain(repeat).flat_map(u32::to_le_bytes).collect();
            assert_eq!(s.read(readback,0,32)?,expected);
            assert_eq!(s.graphics_physical_tables.get(&sid).unwrap().data,expected);
            // Synthetic mapping: coordinates are a control, not inferred
            // original retail SGPR assignments.
            let map=[
                GraphicsWordMapping{destination:3,stages:32,source:GraphicsWordSource::PhysicalTablePointer{parameter:0}},
                GraphicsWordMapping{destination:5,stages:32,source:GraphicsWordSource::DirectSamplerPointer},
                GraphicsWordMapping{destination:7,stages:32,source:GraphicsWordSource::Constant{parameter:1,word:0}},
                GraphicsWordMapping{destination:8,stages:32,source:GraphicsWordSource::TableWord{parameter:0,descriptor:7,word:2}},
                GraphicsWordMapping{destination:9,stages:32,source:GraphicsWordSource::TableWord{parameter:0,descriptor:8,word:3}},
                GraphicsWordMapping{destination:32,stages:34,source:GraphicsWordSource::ArenaBaseWord{word:0}},
                GraphicsWordMapping{destination:33,stages:34,source:GraphicsWordSource::ArenaBaseWord{word:1}},
            ];
            let tails=(1u64<<32)|(1u64<<33);
            let fragment_reads=tails|(1<<3)|(1<<5)|(1<<7)|(1<<8)|(1<<9);
            let pack=GraphicsArgumentPlan::new(&signature,tails,fragment_reads,&map).unwrap();
            let resources=BTreeMap::from([((5,0),id)]);
            let mut foreign=signature.clone();foreign.flags^=1;
            let foreign_plan=GraphicsArgumentPlan::new(&foreign,tails,fragment_reads,&map).unwrap();
            let mut wrong_stage=map;wrong_stage[0].stages=34;
            let stage_plan=GraphicsArgumentPlan::new(&signature,tails|(1<<3),fragment_reads,&wrong_stage).unwrap();
            let sampler_heaps=BTreeMap::from([(5,sid)]);
            let constants=BTreeMap::from([((1,0),9)]);
            assert!(s.snapshot_graphics_arguments(&foreign,&foreign_plan,&resources,&sampler_heaps,&constants).is_err());
            assert!(s.snapshot_graphics_arguments(&signature,&stage_plan,&BTreeMap::from([((1,0),id),((5,0),id)]),&sampler_heaps,&constants).is_err());
            assert!(s.snapshot_graphics_arguments(&signature,&pack,&resources,&sampler_heaps,&BTreeMap::new()).is_err());
            assert!(s.snapshot_graphics_arguments(&signature,&pack,&resources,&BTreeMap::from([(5,id)]),&BTreeMap::from([((1,0),9)])).is_err());
            let snapshot=s.snapshot_graphics_arguments(&signature,&pack,&resources,&sampler_heaps,&BTreeMap::from([((1,0),9)]))?;
            assert_eq!(snapshot.payloads.vertex.push[3],0);
            assert_eq!(snapshot.payloads.fragment.push[3],offset);
            assert_eq!(snapshot.payloads.fragment.push[5],so);
            assert_eq!(snapshot.payloads.fragment.push[7],9);
            assert_eq!(snapshot.payloads.fragment.push[8],key[2]);
            assert_eq!(snapshot.payloads.fragment.push[9],u32::from_le_bytes(raw[12..16].try_into().unwrap()));
            let base=s.arena.as_ref().unwrap().backing.address;
            assert_eq!(snapshot.payloads.vertex.tail,[base as u32,(base>>32) as u32,0,0]);
            assert!(s.release_graphics_physical_table(id).is_err());
            assert!(s.release_graphics_physical_table(sid).is_err());
            drop(snapshot);
            s.release_graphics_physical_table(sid)?;
            println!("V07 GRAPHICS_ARGUMENT_SNAPSHOT PASS physical_tables=2 sampler_stride=16 native_tail=1 retained=1");
            s.release_graphics_physical_table(id)?;
            assert!(s.release_graphics_physical_table(id).is_err());
            assert_eq!(s.logical,before);
            let original=[0x1234_5678,(16<<16)|0x1234,4,0x1104dfac,0,0,0,0];
            let guest_address=crate::descriptor::PhysicalCbv::decode(original).unwrap().guest_address;
            let guest=GraphicsGuestBuffer{guest_base:guest_address-12,resource:buffer,resource_offset:4,bytes:252};
            let records=BTreeMap::from([((0,7),key),((0,8),original)]);
            let mut bad=original;bad[2]=17;
            assert!(s.capture_graphics_root_table(&root,5,0,&plan,
                &BTreeMap::from([((0,7),a.source),((0,8),GraphicsPhysicalSource::ConstantBuffer{resource:buffer,offset:16,record:bad})]),true).is_err());
            assert_eq!(s.logical,before);
            // All malformed registrations and source records fail before
            // creating a table or retaining an allocation.
            assert!(s.capture_graphics_root_records(&root,5,0,&plan,&records,&[],true).is_err());
            assert!(s.capture_graphics_root_records(&root,5,0,&plan,&records,&[guest],false).is_err());
            assert!(s.capture_graphics_root_records(&root,5,0,&plan,&records,&[guest,guest],true).is_err());
            assert!(s.capture_graphics_root_records(&root,5,0,&plan,&records,&[guest,
                GraphicsGuestBuffer{guest_base:guest.guest_base+4,..guest}],true).is_err());
            assert!(s.capture_graphics_root_records(&root,5,0,&plan,&records,
                &[GraphicsGuestBuffer{bytes:64,..guest}],true).is_err());
            assert!(s.capture_graphics_root_records(&root,5,0,&plan,&records,
                &[GraphicsGuestBuffer{resource_offset:8,..guest}],true).is_err());
            assert!(s.capture_graphics_root_records(&root,5,0,&plan,
                &BTreeMap::from([((0,7),bad_key),((0,8),original)]),&[guest],true).is_err());
            assert!(s.capture_graphics_root_records(&root,5,0,&plan,
                &BTreeMap::from([((0,7),key),((0,8),bad)]),&[guest],true).is_err());
            assert_eq!(s.logical,before);
            assert!(s.graphics_physical_tables.is_empty());
            let (cid,_)=s.capture_graphics_root_records(&root,5,0,&plan,&records,&[guest],true)?;
            s.copy(cid,0,readback,0,96)?;
            let relocated=crate::descriptor::PhysicalCbv::decode(original).unwrap().relocate(s.arena_offset(buffer,16,64)?).unwrap();
            assert_eq!(&s.read(readback,0,96)?[64..],&relocated);
            assert!(s.placed_destroy(buffer).is_err());
            s.release_graphics_physical_table(cid)?;
            assert_eq!(s.logical,before);
            println!("V07 PHYSICAL_CBV_RELOCATION PASS stride=16 records=4 bounds=1 pins=1");
            println!("V07 GRAPHICS_RECORD_SOURCE PASS raw_records=2 guest_ranges=1 negatives=8 offset=16");
            s.placed_destroy(buffer)?;s.image_destroy(image)?;s.destroy(readback)?;
            s.audit_memory_accounting()?;
            println!("V07 GRAPHICS_PHYSICAL_TABLE PASS bytes=96 image=1 relocated_buffer=1 holes=1 pins=1 accounting=1");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
    #[test]
    #[ignore="requires Vulkan, physical buffer addresses, glslc, spirv-as and configured arena"]
    fn graphics_proven_physical_read_vulkan(){
        use crate::containers::{GraphicsPhysicalBindings,GraphicsPhysicalResource};
        use crate::rootsig::{Binding,Parameter,Range,Signature,GraphicsArgumentPlan,GraphicsWordMapping,GraphicsWordSource};
        use std::{io::Write,process::{Command,Stdio}};
        fn module(program:&str,assembly:bool)->Vec<u32>{
            let mut command=if assembly{
                let mut c=Command::new("spirv-as");
                c.args(["--target-env","vulkan1.2","--preserve-numeric-ids","-o","-","-"]);c
            }else{
                let mut c=Command::new("glslc");
                c.args(["-fshader-stage=vertex","--target-env=vulkan1.2","-o","-","-"]);c
            };
            let mut child=command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            child.stdin.take().unwrap().write_all(program.as_bytes()).unwrap();
            let output=child.wait_with_output().unwrap();
            assert!(output.status.success());
            let words=ash::util::read_spv(&mut std::io::Cursor::new(output.stdout)).unwrap();
            crate::programs::validate_runtime_graphics_spirv(&words).unwrap();
            words
        }
        fn fragment(address:u64,dynamic:bool)->Vec<u32>{
            // Independently assembled validated SPIR-V, not a hand-built
            // structural fixture. The real GPU reads a retained buffer.
            let source=format!(r#"OpCapability Shader
OpCapability Int64
OpCapability PhysicalStorageBufferAddresses
OpExtension "SPV_KHR_physical_storage_buffer"
OpMemoryModel PhysicalStorageBuffer64 GLSL450
OpEntryPoint Fragment %20 "main" %21
OpExecutionMode %20 OriginUpperLeft
OpDecorate %21 Location 0
OpDecorate %6 Block
OpMemberDecorate %6 0 Offset 0
%1 = OpTypeVoid
%2 = OpTypeFunction %1
%3 = OpTypeInt 32 0
%4 = OpTypeInt 64 0
%5 = OpTypeFloat 32
%6 = OpTypeStruct %3
%7 = OpTypeVector %5 4
%8 = OpTypePointer Output %7
%100 = OpTypePointer PhysicalStorageBuffer %6
%101 = OpTypePointer PhysicalStorageBuffer %3
%9 = OpConstant %3 0
%10 = OpConstant %4 {address}
%11 = OpConstant %5 0
%12 = OpConstant %5 1
%21 = OpVariable %8 Output
%20 = OpFunction %1 None %2
%22 = OpLabel
%102 = OpConvertUToPtr %100 %10
%103 = OpAccessChain %101 %102 %9
%23 = OpLoad %3 %103 Aligned 4
%24 = OpBitcast %5 %23
%25 = OpCompositeConstruct %7 %11 %24 %11 %12
OpStore %21 %25
OpReturn
OpFunctionEnd
"#);
            let source=if dynamic{
                source.replace("OpEntryPoint Fragment %20 \"main\" %21","OpEntryPoint Fragment %20 \"main\" %21 %32")
                    .replace("OpDecorate %21 Location 0","OpDecorate %21 Location 0\nOpDecorate %32 BuiltIn FragCoord\nOpDecorate %30 ArrayStride 4")
                    .replace("%6 = OpTypeStruct %3","%30 = OpTypeRuntimeArray %3\n%6 = OpTypeStruct %30")
                    .replace("%8 = OpTypePointer Output %7","%8 = OpTypePointer Output %7\n%31 = OpTypePointer Input %7")
                    .replace("%21 = OpVariable %8 Output","%33 = OpConstant %3 3\n%21 = OpVariable %8 Output\n%32 = OpVariable %31 Input")
                    .replace("%103 = OpAccessChain %101 %102 %9",
                        "%34 = OpLoad %7 %32\n%35 = OpCompositeExtract %5 %34 0\n%36 = OpConvertFToU %3 %35\n%37 = OpBitwiseAnd %3 %36 %33\n%103 = OpAccessChain %101 %102 %9 %37")
            }else{source};
            module(&source,true)
        }
        let vs=module(r#"#version 450
void main(){
    vec2 p=vec2((gl_VertexIndex<<1)&2,gl_VertexIndex&2);
    gl_Position=vec4(p*2.0-1.0,0.0,1.0);
}
"#,false);
        let mut context=crate::host::Context::session(34).unwrap();
        context.buffer_op(|s|{
            let buffer=s.committed_create(16)?;
            let unrelated=s.committed_create(16)?;
            let target=s.image_create(4,4,28)?;
            let staging=s.create(16)?;
            let readback=s.create(64)?;
            let pointer=s.resolve_arena_pointer(buffer,0,4,4)?;
            let address=pointer.base+u64::from(pointer.offset);
            drop(pointer);
            let foreign=s.resolve_arena_pointer(unrelated,0,4,4)?;
            let foreign_address=foreign.base+u64::from(foreign.offset);
            drop(foreign);
            let signature=Signature{version:2,flags:0x801,static_samplers:vec![],parameters:vec![
                Parameter{visibility:5,binding:Binding::Table(vec![Range{kind:2,count:1,register:4,space:1,flags:1,offset:0}])}]};
            let physical=GraphicsPhysicalBindings{resources:vec![GraphicsPhysicalResource{class:2,space:1,register:4,byte_offset:0}],inline:None};
            let (table,_)=s.capture_graphics_root_table(&signature,5,0,&physical,
                &BTreeMap::from([((0,0),GraphicsPhysicalSource::RawBuffer{resource:buffer,offset:0,bytes:4})]),true)?;
            let plan=GraphicsArgumentPlan::new(&signature,0,1<<8,&[
                GraphicsWordMapping{destination:8,stages:32,source:GraphicsWordSource::PhysicalTablePointer{parameter:0}}]).unwrap();
            let snapshot=|s:&Store|s.snapshot_graphics_arguments(&signature,&plan,&BTreeMap::from([((5,0),table)]),
                &BTreeMap::new(),&BTreeMap::new());
            let state=BindlessPipelineState{key:crate::gpu::RetailRasterKey{depth_clip:true,..crate::gpu::RetailRasterKey::legacy(28,0)},
                input:None,depth:None,extra:vec![],profile:Default::default()};
            let sampler=[0,0,(1<<26)|(1<<29),0];
            let ps=fragment(address,false);
            let dynamic=fragment(address,true);
            let args=snapshot(s)?;
            assert_eq!(s.prove_graphics_physical_reads(&vs,&ps,&args)?,1);
            // The backing allocation is 16 bytes, but only four bytes
            // were retained by this exact draw's captured descriptor.
            assert!(s.prove_graphics_physical_reads(&vs,&fragment(address+4,false),&args).is_err());
            assert!(s.prove_graphics_physical_reads(&vs,&fragment(foreign_address,false),&args).is_err());
            assert!(s.prove_graphics_physical_reads(&vs,&dynamic,&args).is_err());
            assert!(s.release_graphics_physical_table(table).is_err());
            drop(args);
            for (value,expected) in [(0.0f32,0u8),(1.0f32,255u8)]{
                s.write(staging,0,&value.to_le_bytes())?;
                s.copy(staging,0,buffer,0,4)?;
                let args=snapshot(s)?;
                assert_eq!(s.prove_graphics_physical_reads(&vs,&ps,&args)?,1);
                s.draw_prepared_graphics_modules(&vs,&ps,&state,args,&[],&BTreeMap::new(),sampler,
                    &[target],None,&[],None,0,3,1,0,0,None)?;
                s.image_batch(&[[2,target,readback,0,16,0]])?;
                assert_eq!(s.read(readback,0,64)?,[0,expected,0,255].repeat(16));
            }
            s.release_graphics_physical_table(table)?;
            let (wide,_)=s.capture_graphics_root_table(&signature,5,0,&physical,
                &BTreeMap::from([((0,0),GraphicsPhysicalSource::RawBuffer{resource:buffer,offset:0,bytes:16})]),true)?;
            let data:Vec<_>=[0.0f32,1.0,0.0,1.0].into_iter().flat_map(f32::to_le_bytes).collect();
            s.write(staging,0,&data)?;s.copy(staging,0,buffer,0,16)?;
            let args=s.snapshot_graphics_arguments(&signature,&plan,&BTreeMap::from([((5,0),wide)]),
                &BTreeMap::new(),&BTreeMap::new())?;
            assert_eq!(s.prove_graphics_physical_reads(&vs,&dynamic,&args)?,1);
            s.draw_prepared_graphics_modules(&vs,&dynamic,&state,args,&[],&BTreeMap::new(),sampler,
                &[target],None,&[],None,0,3,1,0,0,None)?;
            s.image_batch(&[[2,target,readback,0,16,0]])?;
            assert_eq!(s.read(readback,0,64)?,[0,0,0,255,0,255,0,255].repeat(8));
            s.release_graphics_physical_table(wide)?;
            println!("V07 PROVEN_DYNAMIC_PHYSICAL_READ PASS draws=1 pixels=16 bounded_index=4 short_range_reject=1");
            s.placed_destroy(buffer)?;s.placed_destroy(unrelated)?;
            s.destroy(staging)?;s.destroy(readback)?;s.image_destroy(target)?;
            s.audit_memory_accounting()?;
            println!("V07 PROVEN_PHYSICAL_READ PASS draws=2 pixels=32 retained_range=1 foreign_reject=1 mutable_read=1");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
    #[test]
    #[ignore="requires Vulkan, physical buffer addresses, glslc and configured arena"]
    fn graphics_store_heap_draw_vulkan(){graphics_store_heap_draw_impl(false);}
    #[test]
    #[ignore="requires discrete Vulkan sparse images, physical buffer addresses, glslc and configured arena"]
    fn native_sparse_graphics_descriptors_vulkan(){graphics_store_heap_draw_impl(true);}
    fn graphics_store_heap_draw_impl(sparse:bool){
        use crate::containers::{GraphicsPhysicalBindings,GraphicsPhysicalResource};
        use crate::rootsig::{Binding,Parameter,Range,Signature,GraphicsArgumentPlan,GraphicsWordMapping,GraphicsWordSource};
        use crate::shader_reflection::SampledBank;
        use std::{io::Write,process::{Command,Stdio},sync::Arc};
        fn compile(stage:&str,source:&str)->Vec<u32>{
            let mut child=Command::new("glslc").args([format!("-fshader-stage={stage}"),"--target-env=vulkan1.2".into(),"-o".into(),"-".into(),"-".into()])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            child.stdin.take().unwrap().write_all(source.as_bytes()).unwrap();
            let out=child.wait_with_output().unwrap();assert!(out.status.success());
            ash::util::read_spv(&mut std::io::Cursor::new(out.stdout)).unwrap()
        }
        let vs=compile("vertex",r#"#version 450
layout(push_constant,std430) uniform Push {uint words[32];} pc;
layout(set=1,binding=0,std140) uniform Tail {uvec4 words;} tail;
layout(location=0) flat out float alpha;
void main(){
    vec2 xy=vec2((gl_VertexIndex<<1)&2,gl_VertexIndex&2);
    gl_Position=vec4(xy*2.0-1.0,0.0,1.0);
    alpha=float(pc.words[7]+tail.words.x)/255.0;
}
"#);
        let vs=crate::shader_reflection::lower_split_vertex_arguments(&vs).unwrap();
        let ps_source=r#"#version 450
#extension GL_EXT_buffer_reference : require
#extension GL_EXT_shader_explicit_arithmetic_types_int64 : require
layout(buffer_reference,std430,buffer_reference_align=4) readonly buffer Words {uint words[];};
layout(push_constant,std430) uniform Push {uint words[32];} pc;
layout(set=1,binding=0,std140) uniform Tail {uvec4 words;} tail;
layout(set=0,binding=16) uniform texture2D images[2];
layout(set=0,binding=1) uniform sampler samplers[2];
layout(set=0,binding=2,std430) readonly buffer Lookup {uint words[];} table;
layout(location=0) flat in float alpha;
layout(location=0) out vec4 color;
uint lookup(uint key[8]){
    uint h=2166136261u;for(int j=0;j<8;j++)h=(h^key[j])*16777619u;
    for(uint j=0u;j<8u;j++){uint at=1u+((h+j)&table.words[0])*10u;bool same=true;
        for(uint k=0u;k<8u;k++)same=same&&(key[k]==table.words[at+k]);
        if(same)return table.words[at+8u];}
    return 0u;
}
void main(){
    uint64_t base=uint64_t(tail.words.x)|(uint64_t(tail.words.y)<<32);
    Words resourceData=Words(base+uint64_t(pc.words[3]));
    Words samplerData=Words(base+uint64_t(pc.words[5]));
    uint key[8];for(int i=0;i<8;i++)key[i]=resourceData.words[i];
    uint skey[8];for(int i=0;i<4;i++){skey[i]=samplerData.words[i];skey[i+4]=0xffffffffu;}
    float red=(lookup(key)==1u&&lookup(skey)==1u)?textureLod(sampler2D(images[1],samplers[1]),vec2(0.5),0.0).r:0.0;
    color=vec4(red,float(pc.words[7])/255.0,32.0/255.0,alpha);
}
"#;
        let ps=compile("fragment",ps_source);
        let mut context=crate::host::Context::session(34).unwrap();
        context.buffer_op(|s|{
            let source=if sparse{s.sparse_image_create(256,256,1,1,vk::Format::R8G8B8A8_UNORM)?}
                else{s.image_create_with_usage(4,4,28,1,None).expect("sampled render source")};
            let target=s.image_create(4,4,28).expect("draw target");
            let readback=s.create(64).expect("readback buffer");
            let evicted=if sparse{
                let upload=s.create(65536)?;
                let tile=s.sparse_graphics_fixture_upload(source,upload)?;
                s.destroy(upload)?;
                s.sparse_image_evict(source,tile)?;
                Some(tile)
            }else{
                s.image_batch(&[[1,source,0x3f800000,0,0,0x3f800000]])?;None
            };
            let key=s.retail_native_view(source,1,28,5768,9,None,(0,1)).expect("sampled source view");
            let sampler=[146,0,(1<<26)|(1<<29),0];
            let sig=Signature{version:2,flags:0x801,static_samplers:vec![],parameters:vec![
                Parameter{visibility:5,binding:Binding::Table(vec![Range{kind:0,count:1,register:2,space:1,flags:1,offset:7}])},
                Parameter{visibility:0,binding:Binding::Constants{register:500,space:0,words:3}}]};
            let physical=GraphicsPhysicalBindings{resources:vec![GraphicsPhysicalResource{class:0,space:1,register:2,byte_offset:0}],inline:None};
            let before=s.logical;
            let (table,_)=s.capture_graphics_root_table(&sig,5,0,&physical,&BTreeMap::from([((0,7),GraphicsPhysicalSource::Sampled(key))]),true).expect("root table snapshot");
            let (st,_)=s.capture_graphics_sampler_table(&[(sampler,false)]).expect("sampler table snapshot");
            let map=[
                GraphicsWordMapping{destination:3,stages:32,source:GraphicsWordSource::PhysicalTablePointer{parameter:0}},
                GraphicsWordMapping{destination:5,stages:32,source:GraphicsWordSource::DirectSamplerPointer},
                GraphicsWordMapping{destination:7,stages:2,source:GraphicsWordSource::Constant{parameter:1,word:0}},
                GraphicsWordMapping{destination:7,stages:32,source:GraphicsWordSource::Constant{parameter:1,word:1}},
                GraphicsWordMapping{destination:32,stages:2,source:GraphicsWordSource::Constant{parameter:1,word:2}},
                GraphicsWordMapping{destination:32,stages:32,source:GraphicsWordSource::ArenaBaseWord{word:0}},
                GraphicsWordMapping{destination:33,stages:32,source:GraphicsWordSource::ArenaBaseWord{word:1}},
            ];
            let vr=(1<<7)|(1u64<<32);let pr=(1<<3)|(1<<5)|(1<<7)|(3u64<<32);
            let direct=GraphicsArgumentPlan::new(&sig,vr,pr,&map).unwrap();
            let mut wire=b"WHGABI1\0".to_vec();
            for w in [7u32,0,3,32,4,0,0,0,5,32,5,0,0,0,
                7,2,1,1,0,0,7,32,1,1,1,0,32,2,1,1,2,0,
                32,32,6,0,0,0,33,32,6,1,0,0]{wire.extend(w.to_le_bytes());}
            let abi=GraphicsArgumentPlan::decode(&sig,vr,pr,&wire).unwrap();
            assert_eq!(direct.snapshot_stages(&sig,|stage,_|Some(stage)).unwrap(),
                abi.snapshot_stages(&sig,|stage,_|Some(stage)).unwrap());
            let resources=BTreeMap::from([((5,0),table)]);let samplers=BTreeMap::from([(5,st)]);
            let snapshot=|s:&Store,green|s.snapshot_graphics_arguments(&sig,&abi,&resources,&samplers,&BTreeMap::from([((1,0),127),((1,1),green),((1,2),128)]));
            let bank=SampledBank{binding:16,arrayed:false,scalar:1};
            let args=snapshot(s,64).expect("initial argument snapshot");
            let plan=s.graphics_heap_plan(&args,&[bank]).expect("heap plan from retained resources");
            assert_eq!(plan.images.len(),1);assert_eq!(plan.samplers.len(),1);
            assert!(s.release_graphics_physical_table(table).is_err());
            let state=BindlessPipelineState{
                key:crate::gpu::RetailRasterKey{depth_clip:true,..crate::gpu::RetailRasterKey::legacy(28,0)},
                input:None,depth:None,extra:vec![],profile:Default::default()};
            let baseline=s.logical;
            assert!(s.draw_prepared_graphics_modules(&vs,&ps,&state,args,&[bank],&BTreeMap::new(),sampler,
                &[target],None,&[],None,0,3,1,0,0,None).is_err());
            assert_eq!(s.logical,baseline);
            assert!(s.prepared_graphics_variants.is_empty());
            if let Some(tile)=evicted{
                assert!(s.sparse_image_destroy(source).is_err());
                // Set a budget below the complete protected source working
                // set; the first draw must not execute. Restore the limit
                // before creating transient graphics argument buffers.
                let cap=s.allocation_limit;s.allocation_limit=s.allocated;
                let failed=s.draw_prepared_graphics_modules(&vs,&ps,&state,snapshot(s,64)?,&[bank],
                    &BTreeMap::from([(bank,key)]),sampler,&[target],None,&[],None,0,3,1,0,0,None);
                s.allocation_limit=cap;
                assert!(matches!(failed,Err(Error::Limit)));assert!(s.sparse_protected.is_empty());
                assert!(s.sparse_images[&source].snapshots.contains_key(&tile));
            }
            for green in [64u32,192]{
                let args=snapshot(s,green)?;
                s.draw_prepared_graphics_modules(&vs,&ps,&state,args,&[bank],&BTreeMap::from([(bank,key)]),sampler,
                    &[target],None,&[],None,0,3,1,0,0,None).expect("integrated native heap draw");
                s.image_batch(&[[2,target,readback,0,16,0]])?;
                assert_eq!(s.read(readback,0,64)?,[255,green as u8,32,255].repeat(16));
                assert_eq!(s.logical,baseline);
                assert!(s.pending_graphics_heap.is_none());
                if sparse&&green==64{s.sparse_image_evict(source,evicted.unwrap())?;}
            }
            if sparse{
                assert!(s.sparse_protected.is_empty());
                s.release_graphics_physical_table(st)?;s.release_graphics_physical_table(table)?;
                assert_eq!(s.logical,before);
                s.prepared_graphics_variants.clear();
                s.sparse_image_destroy(source)?;s.image_destroy(target)?;s.destroy(readback)?;
                s.audit_memory_accounting()?;
                println!("CORE SPARSE_GRAPHICS_DESCRIPTOR PASS draws=2 pixels=32 restored=2 budget=1 lifetime=1 cleanup=1");
                return Ok(());
            }
            assert_eq!(s.prepared_graphics_variants.len(),1);
            let cached=s.prepared_graphics_variants[0].raster.clone();
            assert!(Arc::ptr_eq(&cached,&s.prepared_graphics_variant(&vs,&ps,&state,&plan)?));
            let mut changed=state.clone();changed.key.mask=7;
            let different=s.prepared_graphics_variant(&vs,&ps,&changed,&plan)?;
            assert!(!Arc::ptr_eq(&cached,&different));assert_eq!(s.prepared_graphics_variants.len(),2);
            let mut invalid=state.clone();invalid.key.mask=16;
            assert!(s.prepared_graphics_variant(&vs,&ps,&invalid,&plan).is_err());
            assert_eq!(s.prepared_graphics_variants.len(),2);
            drop(cached);drop(different);
            println!("V07 PREPARED_GRAPHICS_EXECUTION PASS draws=2 cache_reuse=1 distinct_state=1 failure_preserves_cache=1");
            // A real shader reads the exact immutable lookup word and
            // samples the retained image/sampler. It must not be able to
            // select the layout-only fallback or an out-of-range index.
            let table_words=plan.lookup.words();
            let image_word=table_words[1..].chunks_exact(10).position(|slot|slot[..8]==key[..]).unwrap()*10+9;
            let sampler_key=crate::descriptor::sampler_key(sampler);
            let sampler_word=table_words[1..].chunks_exact(10).position(|slot|slot[..8]==sampler_key[..]).unwrap()*10+9;
            let proven_source=format!(r#"#version 450
layout(set=0,binding=16) uniform texture2D images[2];
layout(set=0,binding=1) uniform sampler samplers[2];
layout(set=0,binding=2,std430) readonly buffer Lookup {{uint words[];}} table;
layout(location=0) flat in float alpha;
layout(location=0) out vec4 color;
void main(){{
    color=textureLod(sampler2D(images[table.words[{image_word}]],samplers[table.words[{sampler_word}]]),vec2(0.5),0.0);
    color.a=alpha;
}}
"#);
            let proven=compile("fragment",&proven_source);
            crate::programs::validate_runtime_graphics_spirv(&proven).unwrap();
            // The original VS argument block is unavailable here after
            // lowering. Exercise the exact fragment verifier and draw path.
            let proof_args=snapshot(s,64)?;
            let empty_regions=[];
            let verify=|module:&[u32]|crate::physical_read_proof::verify_with_heap(module,4,
                &proof_args.payloads.fragment,&empty_regions,Some(&plan));
            assert_eq!(verify(&proven).unwrap(),(0,2));
            let bad_zero=compile("fragment",&proven_source.replace(&format!("table.words[{image_word}]"),"0"));
            assert!(verify(&bad_zero).is_err());
            let bad_lookup=compile("fragment",&proven_source.replace(&format!("table.words[{image_word}]"),
                &format!("table.words[{}]",table_words.len())));
            assert!(verify(&bad_lookup).is_err());
            s.draw_prepared_graphics_modules(&vs,&proven,&state,proof_args,&[bank],
                &BTreeMap::from([(bank,key)]),sampler,&[target],None,&[],None,0,3,1,0,0,None)?;
            s.image_batch(&[[2,target,readback,0,16,0]])?;
            assert_eq!(s.read(readback,0,64)?,[255,0,0,255].repeat(16));
            println!("V07 PROVEN_SAMPLED_READ PASS draws=1 pixels=16 lookup=2 descriptor_loads=2 negatives=2");
            // Native-owned mip chains: sample precisely the initialized view
            // through the same retained heap, proof, and real draw path.
            let desc=crate::xg::TypedLayout{width:4,height:4,layers:1,mips:3,
                format:28,layout:0,flags:0,alignment:0};
            let mip_image=s.native_mip_create(desc,None)?;
            let full=s.retail_native_view(mip_image,1,28,5768,9,None,(0,3))?;
            let selected=s.retail_native_view(mip_image,1,28,5768,9,None,(1,1))?;
            assert!(s.graphics_heap_image(&selected).is_err());
            let upload=s.create(64)?;
            s.write(upload,0,&[0,255,0,255].repeat(4))?;
            s.image_batch(&[[14,mip_image,upload,0,8,1]])?;
            assert!(s.graphics_heap_image(&full).is_err());
            assert!(s.resolve_descriptor_view(&selected,1).is_none()); // compute unchanged
            assert!(s.graphics_heap_image(&selected).is_ok());
            let (mip_table,_)=s.capture_graphics_root_table(&sig,5,0,&physical,
                &BTreeMap::from([((0,7),GraphicsPhysicalSource::Sampled(selected))]),true)?;
            let mip_args=s.snapshot_graphics_arguments(&sig,&abi,&BTreeMap::from([((5,0),mip_table)]),
                &samplers,&BTreeMap::from([((1,0),127),((1,1),64),((1,2),128)]))?;
            let mip_plan=s.graphics_heap_plan(&mip_args,&[bank])?;
            let lookup=mip_plan.lookup.words();
            let iw=lookup[1..].chunks_exact(10).position(|slot|slot[..8]==selected[..]).unwrap()*10+9;
            let sw=lookup[1..].chunks_exact(10).position(|slot|slot[..8]==sampler_key[..]).unwrap()*10+9;
            let mip_source=proven_source.replace(&format!("table.words[{image_word}]"),"MIP_IMAGE_SLOT")
                .replace(&format!("table.words[{sampler_word}]"),"MIP_SAMPLER_SLOT")
                .replace("MIP_IMAGE_SLOT",&format!("table.words[{iw}]"))
                .replace("MIP_SAMPLER_SLOT",&format!("table.words[{sw}]"));
            let mip_shader=compile("fragment",&mip_source);
            crate::programs::validate_runtime_graphics_spirv(&mip_shader).unwrap();
            assert_eq!(crate::physical_read_proof::verify_with_heap(&mip_shader,4,
                &mip_args.payloads.fragment,&[],Some(&mip_plan)).unwrap(),(0,2));
            s.draw_prepared_graphics_modules(&vs,&mip_shader,&state,mip_args,&[bank],
                &BTreeMap::from([(bank,selected)]),sampler,&[target],None,&[],None,0,3,1,0,0,None)?;
            s.image_batch(&[[2,target,readback,0,16,0]])?;
            assert_eq!(s.read(readback,0,64)?,[0,255,0,255].repeat(16));
            s.release_graphics_physical_table(mip_table)?;
            s.write(upload,0,&[255,0,0,255].repeat(16))?;
            s.image_batch(&[[14,mip_image,upload,0,16,0],[14,mip_image,upload,0,4,2]])?;
            assert!(s.graphics_heap_image(&full).is_ok());
            s.image_destroy(mip_image)?;s.destroy(upload)?;
            println!("V07 PROVEN_MIP_SAMPLED_READ PASS draws=1 pixels=16 undefined_reject=2 complete_view=1");
            // An independently linked vertex-input pipeline uses real
            // indexed arena geometry, including signed base-vertex handling.
            let indexed_vs=compile("vertex",r#"#version 450
layout(location=0) in vec4 position;
layout(push_constant,std430) uniform Push {uint words[32];} pc;
layout(set=1,binding=0,std140) uniform Tail {uvec4 words;} tail;
layout(location=0) flat out float alpha;
void main(){
    // R32G32_FLOAT supplies z=0 and w=1 through fixed-function fetch.
    gl_Position=position;
    alpha=(position.z==0.0 && position.w==1.0)?float(pc.words[7]+tail.words.x)/255.0:0.0;
}
"#);
            let indexed_vs=crate::shader_reflection::lower_split_vertex_arguments(&indexed_vs).unwrap();
            use crate::vertex_input::{Spec,Binding as VertexBinding,Attribute,ResourceView,IndexView};
            let spec=Spec{topology:4,bindings:vec![VertexBinding{slot:0,stride:8,per_instance:false}],
                attributes:vec![Attribute{location:0,slot:0,offset:0,dxgi:16}]};
            let args=snapshot(s,96)?;
            let indexed=Arc::new(crate::gpu::BindlessRetailRaster::new(&s.instance,s.physical,&s.device,s.cache,&indexed_vs,&ps,&plan,
                crate::gpu::RetailRasterKey{depth_clip:true,..crate::gpu::RetailRasterKey::legacy(28,0)},Some(&spec),None,&[],Default::default())
                .map_err(|why|{eprintln!("bindless input pipeline: {why}");Error::Backend})?);
            let vb=s.committed_create(24)?;let ib=s.committed_create(8)?;
            let staging=s.create(32)?;
            let vertex_bytes:Vec<_>=[-1.0f32,-1.0,3.0,-1.0,-1.0,3.0].into_iter().flat_map(f32::to_le_bytes).collect();
            s.write(staging,0,&vertex_bytes)?;
            s.write(staging,24,&[1,0,2,0,3,0,0,0])?;
            s.copy(staging,0,vb,0,24)?;s.copy(staging,24,ib,0,8)?;s.destroy(staging)?;
            let vv=ResourceView{slot:0,resource:vb,offset:0,bytes:24};
            let iv=IndexView{resource:ib,offset:0,bytes:8,dxgi:57};
            let fallback=BTreeMap::from([(bank,key)]);
            assert!(s.bindless_graphics_draw_input(&indexed,target,snapshot(s,96)?,&[bank],&fallback,sampler,
                &[ResourceView{bytes:16,..vv}],Some(iv),-1,3,1,0,0,None).is_err());
            assert!(s.bindless_graphics_draw_input(&indexed,target,snapshot(s,96)?,&[bank],&fallback,sampler,
                &[vv],Some(iv),0,3,1,0,0,None).is_err());
            s.bindless_graphics_draw_input(&indexed,target,args,&[bank],&fallback,sampler,&[vv],Some(iv),-1,3,1,0,0,None)?;
            s.image_batch(&[[2,target,readback,0,16,0]])?;
            assert_eq!(s.read(readback,0,64)?,[255,96,32,255].repeat(16));
            println!("V07 GRAPHICS_STORE_INDEXED PASS draws=1 pixels=16 arena_inputs=2 bounds_rejected=2");
            // Combined MRT, 4x MSAA, depth and stencil test on the same
            // indexed bindless path. No synthetic attachment contents are
            // substituted during execution. Verify both resolved colors.
            let mrt_source=ps_source.replace("layout(location=0) out vec4 color;","layout(location=0) out vec4 color;\nlayout(location=1) out vec4 auxiliary;")
                .replace("color=vec4(red,float(pc.words[7])/255.0,32.0/255.0,alpha);",
                    "color=vec4(red,float(pc.words[7])/255.0,32.0/255.0,alpha); auxiliary=color.bgra;");
            let mrt_ps=compile("fragment",&mrt_source);
            use crate::graphics_state::{DepthStencil,StencilFace,RasterProfile};
            let face=StencilFace{fail:1,depth_fail:1,pass:1,compare:3};
            let ds=DepthStencil{depth_test:true,depth_write:true,depth_compare:2,stencil_test:true,
                front:face,back:face,read_mask:255,write_mask:255};
            let key0=crate::gpu::RetailRasterKey{depth_clip:true,..crate::gpu::RetailRasterKey::legacy(28,20)};
            let key1=crate::gpu::RetailRasterKey{depth_clip:true,..crate::gpu::RetailRasterKey::legacy(28,0)};
            let profile=RasterProfile::decode([4,u32::MAX,0,3,1,1,0,0,0]).unwrap();
            let mrt=Arc::new(crate::gpu::BindlessRetailRaster::new(&s.instance,s.physical,&s.device,s.cache,&indexed_vs,&mrt_ps,&plan,
                key0,Some(&spec),Some(ds),&[key1],profile).map_err(|why|{eprintln!("bindless attachment pipeline: {why}");Error::Backend})?);
            let c0=s.msaa_image_create(4,4,28,9,4,0,None)?;
            let c1=s.msaa_image_create(4,4,28,9,4,0,None)?;
            let z=s.msaa_image_create(4,4,20,10,4,0,None)?;
            let resolve=s.image_create(4,4,28)?;
            s.retail_depth_clear(z,1.0,7)?;
            let draw_attachments=|s:&mut Store,targets:&[u64],depth,green|->Result<()>{
                let args=snapshot(s,green)?;
                s.bindless_graphics_draw_attachments(&mrt,targets,depth,args,&[bank],&fallback,sampler,&[vv],Some(iv),-1,3,1,0,0,None)
            };
            for (targets,depth) in [(vec![c0,c0],Some((z,7))),(vec![c0,target],Some((z,7))),
                (vec![c0,c1],None),(vec![c0,c1],Some((z,256)))]{
                assert!(draw_attachments(s,&targets,depth,80).is_err());
            }
            draw_attachments(s,&[c0,c1],Some((z,7)),80)?;
            // Equal depth must fail LESS, even though stencil still passes.
            draw_attachments(s,&[c0,c1],Some((z,7)),160)?;
            s.retail_depth_clear(z,1.0,7)?;
            // Depth would pass; mismatched stencil reference must fail.
            draw_attachments(s,&[c0,c1],Some((z,8)),240)?;
            for (id,expected) in [(c0,[255,80,32,255]),(c1,[32,80,255,255])]{
                s.image_batch(&[[7,resolve,id,0,0,0],[2,resolve,readback,0,16,0]])?;
                assert_eq!(s.read(readback,0,64)?,expected.repeat(16));
            }
            for id in [c0,c1,z,resolve]{s.image_destroy(id)?;}
            drop(mrt);
            s.placed_destroy(vb)?;s.placed_destroy(ib)?;drop(indexed);
            println!("V07 GRAPHICS_STORE_ATTACHMENTS PASS draws=3 pixels=32 colors=2 samples=4 depth=1 stencil=1 negatives=4");
            s.release_graphics_physical_table(st)?;s.release_graphics_physical_table(table)?;
            assert_eq!(s.logical,before);
            s.prepared_graphics_variants.clear();
            s.image_destroy(source)?;s.image_destroy(target)?;s.destroy(readback)?;
            s.audit_memory_accounting()?;
            println!("V07 GRAPHICS_STORE_HEAP PASS draws=2 pixels=32 physical_lookup=1 immutable_arguments=1 accounting=1");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
    #[test]fn raw_graphics_origin_rejects_foreign_pair_stage_and_root(){
        let sig=crate::rootsig::Signature{version:2,flags:0x800,static_samplers:vec![],parameters:vec![]};
        let identity=crate::programs::graphics_pair_identity([b"root",b"vertex",b"fragment"]);
        let origin=RawGraphicsTableOrigin{identity,signature:sig.clone(),stages:32};
        assert!(origin.matches(identity,&sig,0,5));
        assert!(!origin.matches(identity,&sig,0,1));
        assert!(!origin.matches(identity,&sig,1,5));
        assert!(!origin.matches(crate::programs::graphics_pair_identity([b"root",b"vertex",b"other"]),&sig,0,5));
        let mut other=sig.clone();other.flags^=1;
        assert!(!origin.matches(identity,&other,0,5));
    }
    #[test]fn graphics_table_origin_checks(){
        use crate::rootsig::{Binding,Parameter,Range,Signature};
        let sig=Signature{version:2,flags:0,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![
                Range{kind:0,count:1,register:12,space:2,flags:1,offset:0}])}]};
        let o=GraphicsTableOrigin{signature:sig.clone(),parameter:0,stages:34,slots:BTreeMap::from([(0,(32,32,8))])};
        let mut data=[0u8;64];data[40..44].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        assert!(o.matches(&sig,0,5));
        assert_eq!(o.word(&sig,0,5,0,2,&data),Some(0x1234_5678));
        assert_eq!(o.word(&sig,0,1,0,2,&data),None);
        assert_eq!(o.word(&sig,0,5,1,2,&data),None);
        assert_eq!(o.word(&sig,0,5,0,8,&data),None);
        assert_eq!(o.word(&sig,0,5,0,2,&data[..43]),None);
        assert!(o.matches(&sig,0,1));
        assert!(!o.matches(&sig,1,5));
        assert!(!o.matches(&sig,0,64));
        let mut different=sig.clone();different.flags=1;
        assert!(!o.matches(&different,0,5));
    }
    #[test]fn physical_graphics_table_layout_checks(){
        use crate::containers::{GraphicsPhysicalBindings,GraphicsPhysicalResource};
        let plan=GraphicsPhysicalBindings{resources:vec![
            GraphicsPhysicalResource{class:0,space:1,register:2,byte_offset:0},
            GraphicsPhysicalResource{class:2,space:1,register:4,byte_offset:64}],inline:None};
        let a=GraphicsPhysicalRow{byte_offset:0,source:GraphicsPhysicalSource::Sampled([1;8])};
        let b=GraphicsPhysicalRow{byte_offset:64,source:GraphicsPhysicalSource::RawBuffer{resource:1,offset:0,bytes:64}};
        assert_eq!(graphics_table_extent(&plan,&[b,a]).unwrap(),96);
        assert!(graphics_table_extent(&plan,&[a]).is_err());
        assert!(graphics_table_extent(&plan,&[a,a]).is_err());
        assert!(graphics_table_extent(&plan,&[a,GraphicsPhysicalRow{byte_offset:64,..a}]).is_err());
        assert!(graphics_table_extent(&plan,&[a,GraphicsPhysicalRow{byte_offset:32,..b}]).is_err());
    }
    #[test]fn checked_aperture_whole_interval(){
        assert_eq!(checked_aperture_offset(65536,65536,1024,256,256,262144,256).unwrap(),131328);
        assert!(checked_aperture_offset(65536,65536,1024,768,257,262144,256).is_err());
        assert!(checked_aperture_offset(65536,65536,1024,1,4,262144,4).is_err());
        assert!(checked_aperture_offset(65536,65536,1024,0,4,131074,4).is_err());
        assert!(checked_aperture_offset(u64::MAX,1,1024,0,4,u64::MAX,4).is_err());
        assert!(checked_aperture_offset(0,0,1024,0,4,262144,4).is_err());
        assert!(checked_aperture_offset(65536,0,1024,0,0,262144,4).is_err());
        assert!(checked_aperture_offset(65536,0,1024,0,4,262144,3).is_err());
        assert!(checked_aperture_offset(u64::from(u32::MAX)-3,0,8,0,8,u64::MAX,4).is_err());
    }
}

#[cfg(test)]
mod depth_plane_transfer_controls{
    use super::*;
    use crate::frontend_depth::{DepthFamily,TransferLayout};
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn depth_plane_roundtrip_vulkan(){
        // Graphics is required by retail_depth_clear. BDA also supplies the
        // storage-buffer usage needed for the separate backing contract.
        let mut context=crate::host::Context::session(34).unwrap();
        context.buffer_op(|s|{
            let (width,height)=(17,9);
            let mut cases=0;
            for dxgi in [19,39,44,53]{
                let family=DepthFamily::from_dxgi(dxgi).unwrap();
                let plan=TransferLayout::new(family,width,height).unwrap();
                let image=s.image_create_dim_with_depth_transfer(width,height,1,Plane,dxgi,Some(2),None,false,1,0,true)?;
                let backing=s.create(plan.total)?;
                let too_short=s.create(4)?;
                assert!(s.depth_plane_transfer(image,dxgi,backing,false).is_err());
                assert!(s.depth_plane_transfer(image,dxgi,too_short,true).is_err());
                s.destroy(too_short)?;
                let stencil=if family.has_stencil(){0x5a}else{0};
                s.retail_depth_clear(image,1.0,stencil)?;
                s.write(backing,0,&vec![0xa5;plan.total as usize])?;
                s.depth_plane_transfer(image,dxgi,backing,false)?;
                let first=s.read(backing,0,plan.total as usize)?;
                for pixel in first[..plan.depth.bytes as usize].chunks_exact(family.depth_bytes() as usize){
                    match family{
                        DepthFamily::D16=>assert_eq!(pixel,&[255,255]),
                        DepthFamily::D24S8=>assert_eq!(u32::from_le_bytes(pixel.try_into().unwrap())&0xffffff,0xffffff),
                        _=>assert_eq!(pixel,&1.0f32.to_le_bytes()),
                    }
                }
                if let Some(q)=plan.stencil{assert!(first[q.offset as usize..(q.offset+q.bytes) as usize].iter().all(|&b|b==0x5a));}
                let mut next=vec![0xa5;plan.total as usize];
                next[..plan.depth.bytes as usize].fill(0);
                if let Some(q)=plan.stencil{next[q.offset as usize..(q.offset+q.bytes) as usize].fill(0xc3);}
                s.write(backing,0,&next)?;
                s.depth_plane_transfer(image,dxgi,backing,true)?;
                s.write(backing,0,&vec![0xa5;plan.total as usize])?;
                s.depth_plane_transfer(image,dxgi,backing,false)?;
                let got=s.read(backing,0,plan.total as usize)?;
                for pixel in got[..plan.depth.bytes as usize].chunks_exact(family.depth_bytes() as usize){
                    if family==DepthFamily::D24S8{assert_eq!(u32::from_le_bytes(pixel.try_into().unwrap())&0xffffff,0);}
                    else{assert!(pixel.iter().all(|&b|b==0));}
                }
                if let Some(q)=plan.stencil{
                    assert!(got[q.offset as usize..(q.offset+q.bytes) as usize].iter().all(|&b|b==0xc3));
                    assert!(got[(q.offset+q.bytes) as usize..].iter().all(|&b|b==0xa5));
                }
                s.destroy(backing)?;s.image_destroy(image)?;cases+=1;
            }
            assert_eq!(cases,4);
            println!("V07 DEPTH_PLANE_ROUNDTRIP PASS families=4 directions=2 pixels=612");
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
    }
}

// Persistent native-only record. Separate monotonically assigned pair ID
// keeps internal image and buffer handles out of the caller's identity space.
#[derive(Clone,Copy)]
struct DepthStorageRecord{
    image:u64,backing:u64,format:u32,
    layout:crate::frontend_depth::TransferLayout,
    authority:crate::frontend_depth::Authority,transfers:u64,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct DepthStorageRequirements{
    attachment_bytes:u64,attachment_alignment:u64,
    backing_bytes:u64,backing_alignment:u64,plane_bytes:u64,
}
#[allow(dead_code)]
impl Store{
    /// Actual native requirements for two independent allocations, not a
    /// claim about Xbox placed-resource footprints or opaque metadata.
    fn depth_storage_requirements(&self,width:u32,height:u32,format:u32)->Result<DepthStorageRequirements>{
        use crate::frontend_depth::{DepthFamily,TransferLayout};
        if !self.graphics||!self.bda{return Err(Error::Invalid);}
        let family=DepthFamily::from_dxgi(format).ok_or(Error::Invalid)?;
        let plan=TransferLayout::new(family,width,height).ok_or(Error::Invalid)?;
        let (info,texel)=self.image_spec_dim_with_depth_transfer(width,height,1,Plane,format,Some(2),true,1,true)?;
        let image=self.create_image_checked(&info)?;
        let (req,_)=self.image_requirements_native(image);
        unsafe{self.device.destroy_image(image,None);}
        let (attachment_bytes,attachment_alignment)=Self::image_extent(req)?;
        if req.size<u64::from(width)*u64::from(height)*texel||!(0..self.props.memory_type_count).any(|i|
            req.memory_type_bits&(1<<i)!=0&&self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)){
            return Err(Error::Invalid);
        }
        let mut usage=vk::BufferUsageFlags::TRANSFER_SRC|vk::BufferUsageFlags::TRANSFER_DST|
            vk::BufferUsageFlags::VERTEX_BUFFER|vk::BufferUsageFlags::INDEX_BUFFER|
            vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS|vk::BufferUsageFlags::STORAGE_BUFFER|vk::BufferUsageFlags::UNIFORM_BUFFER;
        if self.raytrace.is_some(){usage|=vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR|vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR;}
        let buffer=unsafe{self.device.create_buffer(&vk::BufferCreateInfo::default().size(plan.total).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE),None)?};
        let b=unsafe{self.device.get_buffer_memory_requirements(buffer)};
        unsafe{self.device.destroy_buffer(buffer,None);}
        if b.size<plan.total||!b.alignment.is_power_of_two()||!(0..self.props.memory_type_count).any(|i|
            b.memory_type_bits&(1<<i)!=0&&self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE|vk::MemoryPropertyFlags::HOST_COHERENT)){
            return Err(Error::Invalid);
        }
        Ok(DepthStorageRequirements{attachment_bytes,attachment_alignment,backing_bytes:b.size,backing_alignment:b.alignment,plane_bytes:plan.total})
    }
    pub(crate) fn depth_storage_wire_requirements(&self,width:u32,height:u32,format:u32)->Result<[u64;5]>{
        let r=self.depth_storage_requirements(width,height,format)?;
        Ok([r.attachment_bytes,r.attachment_alignment,r.backing_bytes,r.backing_alignment,r.plane_bytes])
    }
    pub(crate) fn depth_storage_control_read(&mut self,id:u64,bytes:usize)->Result<Vec<u8>>{
        let r=self.depth_storage_pairs.get(&id).ok_or(Error::Invalid)?;
        if bytes==0||bytes>1024*1024||r.layout.total!=bytes as u64{return Err(Error::Invalid);}
        self.depth_storage_read(id)
    }
    pub(crate) fn depth_storage_control_read_range(&mut self,id:u64,offset:u64,bytes:usize)->Result<Vec<u8>>{
        let r=self.depth_storage_pairs.get(&id).ok_or(Error::Invalid)?;
        if bytes==0||bytes>1024*1024||offset.checked_add(bytes as u64).is_none_or(|end|end>r.layout.total){
            return Err(Error::Invalid);
        }
        self.with_depth_storage(id,|pair|{
            pair.synchronize(crate::frontend_depth::Representation::Storage)?;
            pair.store.read(pair.backing.ok_or(Error::Invalid)?,offset,bytes)
        })
    }
    pub(crate) fn depth_storage_create(&mut self,width:u32,height:u32,format:u32)->Result<u64>{
        if self.depth_storage_pairs.len()>=1024{return Err(Error::Limit);}
        let requirements=self.depth_storage_requirements(width,height,format)?;
        // Both actual allocations still go through their normal budget gates.
        let pair=DepthStorage::create(self,width,height,format)?;
        let (id,record)=pair.park()?;
        debug_assert_eq!(record.layout.total,requirements.plane_bytes);
        let old=self.depth_storage_pairs.insert(id,record);
        debug_assert!(old.is_none());
        Ok(id)
    }
    fn with_depth_storage<T>(&mut self,id:u64,f:impl FnOnce(&mut DepthStorage<'_>)->Result<T>)->Result<T>{
        let r=self.depth_storage_pairs.remove(&id).ok_or(Error::Invalid)?;
        let mut pair=DepthStorage{store:self,image:Some(r.image),backing:Some(r.backing),format:r.format,
            layout:r.layout,authority:r.authority,transfers:r.transfers};
        let result=f(&mut pair);
        // Keep a poisoned record live after a failed write, so it remains
        // explicitly destroyable and cannot be mistaken for a fresh pair.
        let record=pair.detach()?;
        drop(pair);
        self.depth_storage_pairs.insert(id,record);
        result
    }
    pub(crate) fn depth_storage_clear(&mut self,id:u64,depth:f32,stencil:u32)->Result<()>{
        self.with_depth_storage(id,|pair|pair.clear(depth,stencil))
    }
    fn depth_storage_read(&mut self,id:u64)->Result<Vec<u8>>{
        self.with_depth_storage(id,|pair|pair.read_storage())
    }
    pub(crate) fn depth_storage_zero(&mut self,id:u64)->Result<()>{
        self.with_depth_storage(id,|pair|pair.zero_storage_gpu())
    }
    pub(crate) fn depth_storage_prepare_attachment(&mut self,id:u64)->Result<()>{
        self.with_depth_storage(id,|pair|pair.synchronize(crate::frontend_depth::Representation::Attachment))
    }
    pub(crate) fn depth_storage_destroy(&mut self,id:u64)->Result<()>{
        self.drain()?;
        let r=self.depth_storage_pairs.remove(&id).ok_or(Error::Invalid)?;
        DepthStorage{store:self,image:Some(r.image),backing:Some(r.backing),format:r.format,
            layout:r.layout,authority:r.authority,transfers:r.transfers}.close()
    }
}
// Owns both native allocations under the exclusive Store borrow. No native
// handle escapes this boundary; a failure after an attempted write poisons
// the pair rather than publishing a potentially stale representation.
// Guest resource and shader descriptor integration are separate work.
#[allow(dead_code)]
struct DepthStorage<'a>{
    store:&'a mut Store,
    image:Option<u64>,
    backing:Option<u64>,
    format:u32,
    layout:crate::frontend_depth::TransferLayout,
    authority:crate::frontend_depth::Authority,
    transfers:u64,
}
#[allow(dead_code)]
impl<'a> DepthStorage<'a>{
    fn create(store:&'a mut Store,width:u32,height:u32,format:u32)->Result<Self>{
        use crate::frontend_depth::{Authority,DepthFamily,TransferLayout};
        let family=DepthFamily::from_dxgi(format).ok_or(Error::Invalid)?;
        let layout=TransferLayout::new(family,width,height).ok_or(Error::Invalid)?;
        let image=store.image_create_dim_with_depth_transfer(width,height,1,Plane,format,Some(2),None,false,1,0,true)?;
        let backing=match store.create(layout.total){
            Ok(id)=>id,
            Err(e)=>{store.image_destroy(image)?;return Err(e);}
        };
        Ok(Self{store,image:Some(image),backing:Some(backing),format,layout,
            authority:Authority::Empty,transfers:0})
    }
    fn detach(&mut self)->Result<DepthStorageRecord>{
        let image=self.image.ok_or(Error::Invalid)?;
        let backing=self.backing.ok_or(Error::Invalid)?;
        self.image=None;self.backing=None;
        Ok(DepthStorageRecord{image,backing,format:self.format,layout:self.layout,
            authority:self.authority,transfers:self.transfers})
    }
    fn park(mut self)->Result<(u64,DepthStorageRecord)>{
        let id=self.store.next;
        let next=id.checked_add(1).ok_or(Error::Limit)?;
        let record=self.detach()?;
        self.store.next=next;
        Ok((id,record))
    }
    fn synchronize(&mut self,target:crate::frontend_depth::Representation)->Result<()>{
        use crate::frontend_depth::{Authority,Transfer};
        let transfer=self.authority.prepare(target).ok_or(Error::Invalid)?;
        if transfer==Transfer::None{return Ok(());}
        let next=self.authority.transferred(transfer).ok_or(Error::Invalid)?;
        let count=self.transfers.checked_add(1).ok_or(Error::Limit)?;
        let image=self.image.ok_or(Error::Invalid)?;
        let backing=self.backing.ok_or(Error::Invalid)?;
        self.authority=Authority::Poisoned;
        self.store.depth_plane_transfer(image,self.format,backing,transfer==Transfer::ToAttachment)?;
        self.authority=next;self.transfers=count;Ok(())
    }
    fn clear(&mut self,depth:f32,stencil:u32)->Result<()>{
        use crate::frontend_depth::{Authority,Representation};
        let next=self.authority.written(Representation::Attachment).ok_or(Error::Invalid)?;
        let image=self.image.ok_or(Error::Invalid)?;
        self.authority=Authority::Poisoned;
        self.store.retail_depth_clear(image,depth,stencil)?;
        self.authority=next;Ok(())
    }
    /// Internal trusted storage writer. Partial writes first import every
    /// authoritative aspect. The writer must not retain the backing handle,
    /// destroy it or write outside its declared representation. Completion is
    /// observed before updating authority; failed submission poisons the pair.
    fn write_storage(&mut self,full_overwrite:bool,
        write:impl FnOnce(&mut Store,u64,crate::frontend_depth::TransferLayout)->Result<()>)->Result<()>{
        use crate::frontend_depth::{Authority,Representation};
        if !full_overwrite{self.synchronize(Representation::Storage)?;}
        let next=self.authority.written(Representation::Storage).ok_or(Error::Invalid)?;
        let backing=self.backing.ok_or(Error::Invalid)?;
        self.authority=Authority::Poisoned;
        write(self.store,backing,self.layout)?;
        self.store.drain()?;
        self.authority=next;Ok(())
    }
    /// Full zero is a valid depth/stencil value for all supported families.
    fn zero_storage_gpu(&mut self)->Result<()>{
        self.write_storage(true,|s,backing,layout|s.fill(backing,0,layout.total,0))
    }
    fn read_storage(&mut self)->Result<Vec<u8>>{
        self.synchronize(crate::frontend_depth::Representation::Storage)?;
        self.store.read(self.backing.ok_or(Error::Invalid)?,0,self.layout.total as usize)
    }
    fn close(mut self)->Result<()>{
        self.store.drain()?;
        if let Some(id)=self.image{self.store.image_destroy(id)?;self.image=None;}
        if let Some(id)=self.backing{self.store.destroy(id)?;self.backing=None;}
        Ok(())
    }
}
impl Drop for DepthStorage<'_>{
    fn drop(&mut self){
        if self.image.is_none()&&self.backing.is_none(){return;}
        // Failure-safe fallback: never destroy while GPU work is pending.
        // Store retains any unreleased allocation until its own teardown.
        if self.store.drain().is_err(){return;}
        if let Some(id)=self.image.take(){let _=self.store.image_destroy(id);}
        if let Some(id)=self.backing.take(){let _=self.store.destroy(id);}
    }
}

#[cfg(test)]
mod depth_storage_coherence_controls{
    use super::*;
    use crate::frontend_depth::{Authority,Representation,DepthFamily};
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn depth_storage_coherence_vulkan(){
        // Graphics is required by retail_depth_clear. BDA also supplies the
        // storage-buffer usage needed for the separate backing contract.
        let mut context=crate::host::Context::session(34).unwrap();
        context.buffer_op(|s|{
            let mut cases=0;
            for format in [19,39,44,53]{
                let family=DepthFamily::from_dxgi(format).unwrap();
                let mut pair=DepthStorage::create(s,17,9,format)?;
                assert!(pair.read_storage().is_err());
                assert_eq!(pair.authority,Authority::Empty);
                pair.clear(1.0,if family.has_stencil(){0x5a}else{0})?;
                let initial=pair.read_storage()?;
                assert_eq!(pair.authority,Authority::Both);
                assert_eq!(pair.read_storage()?,initial);
                assert_eq!(pair.transfers,1);
                pair.zero_storage_gpu()?;
                assert_eq!(pair.authority,Authority::Storage);
                assert!(pair.read_storage()?.iter().all(|&b|b==0));
                pair.synchronize(Representation::Attachment)?;
                pair.synchronize(Representation::Attachment)?;
                assert_eq!(pair.transfers,2);
                // Independent buffer receives attachment data after import.
                // Do not mistake a cached storage read for an actual readback.
                let check=pair.store.create(pair.layout.total)?;
                pair.store.write(check,0,&vec![0xa5;pair.layout.total as usize])?;
                pair.store.depth_plane_transfer(pair.image.unwrap(),format,check,false)?;
                let pixels=pair.store.read(check,0,pair.layout.total as usize)?;
                for pixel in pixels[..pair.layout.depth.bytes as usize].chunks_exact(family.depth_bytes() as usize){
                    if family==DepthFamily::D24S8{assert_eq!(u32::from_le_bytes(pixel.try_into().unwrap())&0xffffff,0);}
                    else{assert!(pixel.iter().all(|&b|b==0));}
                }
                if let Some(p)=pair.layout.stencil{assert!(pixels[p.offset as usize..(p.offset+p.bytes) as usize].iter().all(|&b|b==0));}
                pair.store.destroy(check)?;
                pair.clear(1.0,if family.has_stencil(){0x5a}else{0})?;
                let again=pair.read_storage()?;
                // Compare exact pixel payloads, excluding D24 unused bits
                // and alignment padding that have no defined pixel value.
                if family==DepthFamily::D24S8{
                    for (a,b) in initial[..pair.layout.depth.bytes as usize].chunks_exact(4)
                        .zip(again[..pair.layout.depth.bytes as usize].chunks_exact(4)){
                        assert_eq!(a[..3],b[..3]);
                    }
                }else{assert_eq!(initial[..pair.layout.depth.bytes as usize],again[..pair.layout.depth.bytes as usize]);}
                if let Some(p)=pair.layout.stencil{assert_eq!(initial[p.offset as usize..(p.offset+p.bytes) as usize],again[p.offset as usize..(p.offset+p.bytes) as usize]);}
                assert_eq!(pair.transfers,3);
                pair.close()?;
                s.audit_memory_accounting()?;
                cases+=1;
            }
            assert_eq!(cases,4);
            println!("V07 DEPTH_STORAGE_COHERENCE PASS families=4 transfers=12 gpu_zero=4 cached_reads=4");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
}

#[cfg(test)]
mod depth_storage_shader_controls{
    use super::*;
    use crate::frontend_depth::{Authority,DepthFamily,Representation};
    #[test]
    #[ignore="requires Vulkan, validation and glslc"]
    fn depth_storage_shader_vulkan(){
        use std::{io::Write,process::{Command,Stdio}};
        // An independent synthetic shader writes ONLY the depth-plane words.
        // Stencil and any later buffer words are preserved.
        let mut compiler=Command::new("glslc").args(["-fshader-stage=compute","--target-env=vulkan1.2","-o","-","-"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        compiler.stdin.take().unwrap().write_all(br#"#version 450
layout(local_size_x=64) in;
layout(set=0,binding=0,std430) buffer Plane { uint words[]; } plane;
layout(push_constant) uniform Params { uint count; uint pattern; } pc;
void main(){
    uint i=gl_GlobalInvocationID.x;
    if(i<pc.count) plane.words[i]=pc.pattern;
}
"#).unwrap();
        let out=compiler.wait_with_output().unwrap();
        assert!(out.status.success());
        let words=ash::util::read_spv(&mut std::io::Cursor::new(out.stdout)).unwrap();
        let mut context=crate::host::Context::session(34).unwrap();
        context.buffer_op(|s|{
            let mut cases=0;
            for format in [19,39,44,53]{
                let family=DepthFamily::from_dxgi(format).unwrap();
                let mut pair=DepthStorage::create(s,17,9,format)?;
                // Partial writes cannot initialize an empty resource.
                assert!(pair.write_storage(false,|_,_,_|panic!("uninitialized writer invoked")).is_err());
                assert_eq!(pair.authority,Authority::Empty);
                pair.clear(1.0,if family.has_stencil(){0x5a}else{0})?;
                let pattern=match family{
                    DepthFamily::D16=>0x8000_8000u32,
                    DepthFamily::D24S8=>0x0080_0000,
                    _=>0.5f32.to_bits(),
                };
                pair.write_storage(false,|s,backing,layout|{
                    if !s.bda||!s.direct_host_buffer(backing){return Err(Error::Invalid);}
                    let (buf,offset)=s.transfer_range(backing,0,layout.total)?;
                    if offset!=0{return Err(Error::Invalid);}
                    let count=u32::try_from(layout.depth.bytes.div_ceil(4)).map_err(|_|Error::Limit)?;
                    let device=s.device.clone();
                    let limits=unsafe{s.instance.get_physical_device_properties(s.physical)}.limits;
                    let mut kernel=crate::gpu::DepthPlaneWriteControl::new(&device,s.props,&limits,&words,buf,layout.total,count,pattern)
                        .map_err(|why|{eprintln!("depth shader control: {why}");Error::Backend})?;
                    s.submit(|d,cb|kernel.record(d,cb))
                })?;
                assert_eq!(pair.authority,Authority::Storage);
                assert_eq!(pair.transfers,1);
                pair.synchronize(Representation::Attachment)?;
                assert_eq!(pair.transfers,2);
                // Copy the real attachment to a different allocation, so this
                // cannot pass by observing only the shader's original buffer.
                let check=pair.store.create(pair.layout.total)?;
                pair.store.write(check,0,&vec![0xa5;pair.layout.total as usize])?;
                pair.store.depth_plane_transfer(pair.image.unwrap(),format,check,false)?;
                let got=pair.store.read(check,0,pair.layout.total as usize)?;
                for pixel in got[..pair.layout.depth.bytes as usize].chunks_exact(family.depth_bytes() as usize){
                    match family{
                        DepthFamily::D16=>assert_eq!(u16::from_le_bytes(pixel.try_into().unwrap()),0x8000),
                        DepthFamily::D24S8=>assert_eq!(u32::from_le_bytes(pixel.try_into().unwrap())&0xffffff,0x800000),
                        _=>assert_eq!(u32::from_le_bytes(pixel.try_into().unwrap()),0.5f32.to_bits()),
                    }
                }
                if let Some(q)=pair.layout.stencil{assert!(got[q.offset as usize..(q.offset+q.bytes) as usize].iter().all(|&b|b==0x5a));}
                pair.store.destroy(check)?;
                // Failed writer is fail-closed and cannot publish old data.
                assert!(pair.write_storage(false,|_,_,_|Err(Error::Invalid)).is_err());
                assert_eq!(pair.authority,Authority::Poisoned);
                assert!(pair.read_storage().is_err());
                pair.close()?;
                s.audit_memory_accounting()?;
                cases+=1;
            }
            assert_eq!(cases,4);
            println!("V07 DEPTH_STORAGE_SHADER PASS families=4 dispatches=4 pixels=612 stencil_preserved=2 poison=4");
            Ok(())
        }).unwrap();
        context.close().unwrap();
    }
}

#[cfg(test)]
mod depth_storage_registry_controls{
    use super::*;
    use crate::frontend_depth::Authority;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn depth_storage_registry_vulkan(){
        let mut context=crate::host::Context::session(34).unwrap();
        // Exercise separate session operations, not just one scoped borrow.
        let (a,b)=context.buffer_op(|s|{
            let before=(s.logical,s.allocated,s.allocation_slots());
            let req=s.depth_storage_requirements(17,9,19)?;
            assert_eq!(req.plane_bytes,768);
            assert!(req.attachment_bytes>=17*9*8&&req.backing_bytes>=req.plane_bytes);
            assert!(req.attachment_alignment.is_power_of_two()&&req.backing_alignment.is_power_of_two());
            assert!(s.depth_storage_requirements(0,9,19).is_err());
            assert!(s.depth_storage_requirements(17,9,28).is_err());
            assert_eq!(before,(s.logical,s.allocated,s.allocation_slots()));
            let a=s.depth_storage_create(17,9,19)?;
            let b=s.depth_storage_create(17,9,44)?;
            assert_ne!(a,b);
            assert!(s.depth_storage_read(a).is_err());
            let r=s.depth_storage_pairs[&a];
            assert!(s.image_destroy(r.image).is_err());
            assert!(s.destroy(r.backing).is_err());
            Ok((a,b))
        }).unwrap();
        context.buffer_op(|s|{
            s.depth_storage_clear(a,1.0,0x5a)?;
            s.depth_storage_clear(b,1.0,0x23)?;
            s.depth_storage_zero(a)?;
            s.depth_storage_prepare_attachment(a)?;
            assert_eq!(s.depth_storage_pairs[&a].authority,Authority::Both);
            assert!(s.depth_storage_read(a)?.iter().all(|&b|b==0));
            let other=s.depth_storage_read(b)?;
            let q=s.depth_storage_pairs[&b].layout.stencil.unwrap();
            assert!(other[q.offset as usize..(q.offset+q.bytes) as usize].iter().all(|&v|v==0x23));
            s.depth_storage_destroy(a)?;
            assert!(s.depth_storage_read(a).is_err());
            assert!(s.depth_storage_destroy(a).is_err());
            assert_eq!(s.depth_storage_read(b)?,other);
            s.depth_storage_destroy(b)?;
            assert!(s.depth_storage_pairs.is_empty());
            s.audit_memory_accounting()
        }).unwrap();
        context.close().unwrap();
        println!("V07 DEPTH_STORAGE_REGISTRY PASS pairs=2 independent=1 stale_rejected=1 query_no_reservation=1 accounting=1");
    }
}
