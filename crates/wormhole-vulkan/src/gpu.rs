// SPDX-License-Identifier: GPL-3.0-only
//! Native Vulkan execution of the bounded fixture IR. Synchronous, conservative
//! barriers, coherent memory and immutable descriptor sets are deliberate V01-V06
//! correctness choices. No D3D12 calls or synthetic GPU completion.
use ash::{vk,Device,Instance};
use wormhole_vulkan::texture::{Format,ImageDesc,Subresource,State,DrawRect};
use std::{collections::{BTreeMap,BTreeSet,HashMap},error::Error,path::Path};
use wormhole_vulkan::{placement::{PlacementMode,HeapLimits,MemoryKind},suballoc::{PoolPlan,Request},memory::Span,runtime::{Backend,Command,Plan,Receipt},shader::ScalarAdd};
type Result<T> = std::result::Result<T,Box<dyn Error>>;
const FORMAT:vk::Format=vk::Format::R8G8B8A8_UNORM;

pub struct Native<'a> {
    pub instance:&'a Instance,
    pub device:&'a Device,
    pub physical:vk::PhysicalDevice,
    pub family:u32,
    pub queue:vk::Queue,
    pub semaphore:vk::Semaphore,
    pub shader_dir:&'a Path,
    pub bda:bool,
    pub cache:Option<vk::PipelineCache>,
}
#[derive(Clone,Copy)]
struct Buffer { handle:vk::Buffer, memory:vk::DeviceMemory, offset:u64, size:u64, address:u64 }
impl Buffer {
    fn address(&self,span:Span)->Result<u64>{
        if self.address==0 || span.size==0 || span.offset%4!=0 || span.size%4!=0
            || span.offset.checked_add(span.size).ok_or("address range overflow")?>self.size {
            return Err("invalid device address span".into());
        }
        let address=self.address.checked_add(span.offset).ok_or("device address overflow")?;
        address.checked_add(span.size-1).ok_or("device address end overflow")?;
        if address%4!=0{return Err("unaligned device address".into());}
        Ok(address)
    }
}

struct Resources<'a> {
    d:&'a Device,
    memory_properties:vk::PhysicalDeviceMemoryProperties,
    buffers:Vec<vk::Buffer>,
    images:Vec<vk::Image>,
    views:Vec<vk::ImageView>,
    samplers:Vec<vk::Sampler>,
    memory:Vec<vk::DeviceMemory>,
    shaders:Vec<vk::ShaderModule>,
    pipelines:Vec<vk::Pipeline>,
    layouts:Vec<vk::PipelineLayout>,
    set_layouts:Vec<vk::DescriptorSetLayout>,
    descriptor_pool:vk::DescriptorPool,
    extra_pools:Vec<vk::DescriptorPool>,
    command_pool:vk::CommandPool,
    cache:vk::PipelineCache,
    owns_cache:bool,
    allocated:u64,
    heap_limits:HeapLimits,
    placement_mode:PlacementMode,
    submitted:bool,
}
impl<'a> Resources<'a> {
    fn new(d:&'a Device, memory_properties:vk::PhysicalDeviceMemoryProperties,heap_limits:HeapLimits,placement_mode:PlacementMode)->Self {
        Self{d,memory_properties,buffers:vec![],images:vec![],views:vec![],samplers:vec![],memory:vec![],shaders:vec![],
            pipelines:vec![],layouts:vec![],set_layouts:vec![],descriptor_pool:vk::DescriptorPool::null(),extra_pools:vec![],
            command_pool:vk::CommandPool::null(),cache:vk::PipelineCache::null(),owns_cache:false,allocated:0,heap_limits,placement_mode,submitted:false}
    }
    fn memory_type(&self,req:vk::MemoryRequirements,flags:vk::MemoryPropertyFlags)->Result<u32>{
        (0..self.memory_properties.memory_type_count).find(|&i|
            req.memory_type_bits&(1u32<<i)!=0 &&
            self.memory_properties.memory_types[i as usize].property_flags.contains(flags))
            .ok_or_else(||"no compatible Vulkan memory type".into())
    }
    fn buffer_memory_type(&self,req:vk::MemoryRequirements)->Result<u32>{
        let flags=vk::MemoryPropertyFlags::HOST_VISIBLE|vk::MemoryPropertyFlags::HOST_COHERENT;
        (0..self.memory_properties.memory_type_count).find(|&i|{
            let ty=self.memory_properties.memory_types[i as usize];
            let local=self.memory_properties.memory_heaps[ty.heap_index as usize].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL);
            let compatible=if self.placement_mode.staged() {
                ty.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL) &&
                    (self.placement_mode!=PlacementMode::Device || !ty.property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE))
            }else{ty.property_flags.contains(flags)};
            req.memory_type_bits&(1u32<<i)!=0 && compatible &&
                self.placement_mode.accepts(if local{MemoryKind::DeviceLocal}else{MemoryKind::Host})
        }).ok_or_else(||format!("no compatible buffer memory for placement={}",self.placement_mode.label()).into())
    }
    fn allocate(&mut self,size:u64,index:u32,dedicated:Option<vk::MemoryDedicatedAllocateInfo<'_>>,bda:bool)->Result<vk::DeviceMemory>{
        let total=self.allocated.checked_add(size).ok_or("allocation accounting overflow")?;
        if total>128*1024*1024 {return Err("physical fixture allocation budget exceeded".into());}
        let heap=self.memory_properties.memory_types[index as usize].heap_index as usize;
        self.heap_limits.check(heap,size)?;
        let mut info=vk::MemoryAllocateInfo::default().allocation_size(size).memory_type_index(index);
        let mut dedicated=dedicated;
        let mut address_flags=vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        if bda {info=info.push_next(&mut address_flags);}
        if let Some(ref mut d)=dedicated { info=info.push_next(d); }
        let memory=unsafe{self.d.allocate_memory(&info,None)?};
        self.memory.push(memory);self.allocated=total;self.heap_limits.record(heap,size)?;Ok(memory)
    }
    fn buffers(&mut self,backings:impl Iterator<Item=(u64,u64)>,max_allocations:u32,bda:bool)->Result<BTreeMap<u64,Buffer>>{
        let mut planner=PoolPlan::default();
        let mut pending=BTreeMap::new();
        for (id,size) in backings {
            let mut usage=vk::BufferUsageFlags::TRANSFER_SRC|vk::BufferUsageFlags::TRANSFER_DST|vk::BufferUsageFlags::STORAGE_BUFFER|vk::BufferUsageFlags::VERTEX_BUFFER;
            if bda {usage|=vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;}
            let info=vk::BufferCreateInfo::default().size(size).usage(usage)
                .sharing_mode(vk::SharingMode::EXCLUSIVE);
            let handle=unsafe{self.d.create_buffer(&info,None)?};self.buffers.push(handle);
            let mut dedicated=vk::MemoryDedicatedRequirements::default();
            let req={
                let mut out=vk::MemoryRequirements2::default().push_next(&mut dedicated);
                unsafe{self.d.get_buffer_memory_requirements2(&vk::BufferMemoryRequirementsInfo2::default().buffer(handle),&mut out);}
                out.memory_requirements
            };
            let index=self.buffer_memory_type(req)?;
            planner.insert(Request{id,size:req.size,alignment:req.alignment,memory_type:index,
                dedicated:dedicated.requires_dedicated_allocation==vk::TRUE || dedicated.prefers_dedicated_allocation==vk::TRUE})?;
            pending.insert(id,(handle,size));
        }
        let total=planner.total_bytes()?;
        if total>128*1024*1024 || planner.blocks().len()>max_allocations as usize{
            return Err("buffer pool size or allocation count exceeds limit".into());
        }
        let mut buffers=BTreeMap::new();
        for block in planner.blocks(){
            let dedicated=block.dedicated.map(|id|vk::MemoryDedicatedAllocateInfo::default().buffer(pending[&id].0));
            let memory=self.allocate(block.size,block.memory_type,dedicated,bda)?;
            let heap=self.memory_properties.memory_types[block.memory_type as usize].heap_index;
            let local=self.memory_properties.memory_heaps[heap as usize].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL);
            println!("V02_PLACEMENT mode={} memory_type={} heap={} device_local={} bytes={}",self.placement_mode.label(),block.memory_type,heap,local,block.size);
            let host_visible=self.memory_properties.memory_types[block.memory_type as usize].property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE);
            println!("V02_BUFFER_PATH mode={} memory_type={} host_visible={} mapped={}",self.placement_mode.label(),block.memory_type,host_visible,!self.placement_mode.staged());
            if !self.placement_mode.staged(){
                unsafe{
                    let ptr=self.d.map_memory(memory,0,block.size,vk::MemoryMapFlags::empty())?;
                    std::ptr::write_bytes(ptr.cast::<u8>(),0,block.size as usize);
                    self.d.unmap_memory(memory);
                }
            }
            for placement in &block.placements {
                let (handle,size)=pending[&placement.id];
                unsafe{self.d.bind_buffer_memory(handle,memory,placement.offset)?;}
                let address=if bda {
                    let a=unsafe{self.d.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(handle))};
                    if a==0 || a%4!=0{return Err("invalid Vulkan buffer address".into());}
                    a
                }else{0};
                buffers.insert(placement.id,Buffer{handle,memory,offset:placement.offset,size,address});
            }
        }
        println!("V02_POOL buffers={} blocks={} buffer_allocation_bytes={} dedicated_blocks={}",
            buffers.len(),planner.blocks().len(),total,planner.blocks().iter().filter(|b|b.dedicated.is_some()).count());
        Ok(buffers)
    }
    fn staging(&mut self,size:u64)->Result<Buffer>{
        self.staging_usage(size,vk::BufferUsageFlags::empty())
    }
    fn staging_usage(&mut self,size:u64,extra:vk::BufferUsageFlags)->Result<Buffer>{
        let info=vk::BufferCreateInfo::default().size(size)
            .usage(vk::BufferUsageFlags::TRANSFER_SRC|vk::BufferUsageFlags::TRANSFER_DST|extra)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let handle=unsafe{self.d.create_buffer(&info,None)?};self.buffers.push(handle);
        let req=unsafe{self.d.get_buffer_memory_requirements(handle)};
        let flags=vk::MemoryPropertyFlags::HOST_VISIBLE|vk::MemoryPropertyFlags::HOST_COHERENT;
        let index=(0..self.memory_properties.memory_type_count)
            .filter(|&i|req.memory_type_bits&(1u32<<i)!=0 && self.memory_properties.memory_types[i as usize].property_flags.contains(flags))
            .min_by_key(|&i|{
                let ty=self.memory_properties.memory_types[i as usize];
                self.memory_properties.memory_heaps[ty.heap_index as usize].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL)
            }).ok_or("no coherent staging memory type")?;
        let memory=self.allocate(req.size,index,Some(vk::MemoryDedicatedAllocateInfo::default().buffer(handle)),false)?;
        unsafe{self.d.bind_buffer_memory(handle,memory,0)?;}
        let heap=self.memory_properties.memory_types[index as usize].heap_index;
        println!("V02_STAGING_MEMORY memory_type={index} heap={heap} allocation_bytes={}",req.size);
        Ok(Buffer{handle,memory,offset:0,size,address:0})
    }
    fn color_image(&mut self,width:u32,height:u32)->Result<(vk::Image,vk::ImageView)> {
        let info=vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D).format(FORMAT)
            .extent(vk::Extent3D{width,height,depth:1}).mip_levels(1).array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1).tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT|vk::ImageUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE).initial_layout(vk::ImageLayout::UNDEFINED);
        let image=unsafe{self.d.create_image(&info,None)?};self.images.push(image);
        // Images stay separate from buffer pools to avoid buffer-image granularity hazards.
        let mut dedicated=vk::MemoryDedicatedRequirements::default();
        let req={
            let mut out=vk::MemoryRequirements2::default().push_next(&mut dedicated);
            unsafe{self.d.get_image_memory_requirements2(&vk::ImageMemoryRequirementsInfo2::default().image(image),&mut out);}
            out.memory_requirements
        };
        let index=self.memory_type(req,vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
        let memory=self.allocate(req.size,index,Some(vk::MemoryDedicatedAllocateInfo::default().image(image)),false)?;
        unsafe{self.d.bind_image_memory(image,memory,0)?};
        let info=vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D)
            .format(FORMAT).subresource_range(color_range());
        let view=unsafe{self.d.create_image_view(&info,None)?};self.views.push(view);
        Ok((image,view))
    }
    fn shader(&mut self,words:&[u32])->Result<vk::ShaderModule> {
        let info=vk::ShaderModuleCreateInfo::default().code(words);
        let m=unsafe{self.d.create_shader_module(&info,None)?};self.shaders.push(m);Ok(m)
    }
    fn layout(&mut self,sets:&[vk::DescriptorSetLayout],push:&[vk::PushConstantRange])->Result<vk::PipelineLayout> {
        let info=vk::PipelineLayoutCreateInfo::default().set_layouts(sets).push_constant_ranges(push);
        let layout=unsafe{self.d.create_pipeline_layout(&info,None)?};self.layouts.push(layout);Ok(layout)
    }
    fn save_pipeline(&mut self,result:std::result::Result<Vec<vk::Pipeline>,(Vec<vk::Pipeline>,vk::Result)>)->Result<vk::Pipeline> {
        match result {
            Ok(p)=>{let first=p[0];self.pipelines.extend(p);Ok(first)},
            Err((p,e))=>{self.pipelines.extend(p.into_iter().filter(|x|*x!=vk::Pipeline::null()));Err(e.into())}
        }
    }
}
impl Drop for Resources<'_> {
    fn drop(&mut self) {
        unsafe {
            if self.submitted { let _=self.d.device_wait_idle(); }
            if self.command_pool!=vk::CommandPool::null(){self.d.destroy_command_pool(self.command_pool,None);}
            for &p in &self.pipelines{self.d.destroy_pipeline(p,None);}
            if self.descriptor_pool!=vk::DescriptorPool::null(){self.d.destroy_descriptor_pool(self.descriptor_pool,None);}
            for &pool in &self.extra_pools{self.d.destroy_descriptor_pool(pool,None);}
            for &l in &self.layouts{self.d.destroy_pipeline_layout(l,None);}
            for &l in &self.set_layouts{self.d.destroy_descriptor_set_layout(l,None);}
            for &s in &self.shaders{self.d.destroy_shader_module(s,None);}
            for &s in &self.samplers{self.d.destroy_sampler(s,None);}
            for &v in &self.views{self.d.destroy_image_view(v,None);}
            for &i in &self.images{self.d.destroy_image(i,None);}
            for &b in &self.buffers{self.d.destroy_buffer(b,None);}
            for &m in &self.memory{self.d.free_memory(m,None);}
            if self.owns_cache && self.cache!=vk::PipelineCache::null(){self.d.destroy_pipeline_cache(self.cache,None);}
        }
    }
}
fn color_range()->vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR)
        .level_count(1).layer_count(1)
}
fn global_barrier(d:&Device,cb:vk::CommandBuffer) {
    // Includes host writes at the beginning and host readback at the end.
    let barriers=[vk::MemoryBarrier2::default()
        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS|vk::PipelineStageFlags2::HOST)
        .src_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE|vk::AccessFlags2::HOST_WRITE)
        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS|vk::PipelineStageFlags2::HOST)
        .dst_access_mask(vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE|vk::AccessFlags2::HOST_READ)];
    unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));}
}
fn read_words(path:&Path)->Result<Vec<u32>> {
    let mut file=std::fs::File::open(path)?;
    if file.metadata()?.len()>1024*1024{return Err("fixture shader exceeds size cap".into());}
    Ok(ash::util::read_spv(&mut file)?)
}
fn make_compute(r:&mut Resources<'_>,layout:vk::PipelineLayout,program:ScalarAdd)->Result<vk::Pipeline> {
    let module=r.shader(&program.spirv())?;
    let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE)
        .module(module).name(c"main");
    let info=[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)];
    let result=unsafe{r.d.create_compute_pipelines(r.cache,&info,None)};
    r.save_pipeline(result)
}
fn make_graphics(r:&mut Resources<'_>,layout:vk::PipelineLayout,dir:&Path)->Result<vk::Pipeline> {
    make_graphics_fragment(r,layout,dir,"solid.frag.spv")
}
fn make_graphics_fragment(r:&mut Resources<'_>,layout:vk::PipelineLayout,dir:&Path,fragment:&str)->Result<vk::Pipeline> {
    make_graphics_state(r,layout,dir,fragment,15)
}
fn make_graphics_state(r:&mut Resources<'_>,layout:vk::PipelineLayout,dir:&Path,fragment:&str,state:u32)->Result<vk::Pipeline> {
    let vs=read_words(&dir.join("fullscreen.vert.spv"))?;
    let fs=read_words(&dir.join(fragment))?;
    make_graphics_modules(r,layout,&vs,&fs,state,false)
}
fn make_graphics_modules(r:&mut Resources<'_>,layout:vk::PipelineLayout,vs:&[u32],fs:&[u32],state:u32,fetch:bool)->Result<vk::Pipeline>{
    make_graphics_stages(r,layout,vs,fs,state,fetch,false,None)
}
fn make_graphics_stages(r:&mut Resources<'_>,layout:vk::PipelineLayout,vs:&[u32],fs:&[u32],state:u32,fetch:bool,mesh:bool,depth:Option<u32>)->Result<vk::Pipeline>{
    make_graphics_options(r,layout,vs,fs,state,fetch,mesh,depth,None)
}
fn make_graphics_options(r:&mut Resources<'_>,layout:vk::PipelineLayout,vs:&[u32],fs:&[u32],state:u32,fetch:bool,mesh:bool,depth:Option<u32>,msaa:Option<(u32,bool)>)->Result<vk::Pipeline>{
    make_graphics_format(r,layout,vs,fs,state,fetch,mesh,depth,msaa,FORMAT)
}
fn make_graphics_format(r:&mut Resources<'_>,layout:vk::PipelineLayout,vs:&[u32],fs:&[u32],state:u32,fetch:bool,mesh:bool,depth:Option<u32>,msaa:Option<(u32,bool)>,format:vk::Format)->Result<vk::Pipeline>{
    let vs=r.shader(vs)?;let fs=r.shader(fs)?;
    let stages=[
        vk::PipelineShaderStageCreateInfo::default().stage(if mesh{vk::ShaderStageFlags::MESH_EXT}else{vk::ShaderStageFlags::VERTEX}).module(vs).name(c"main"),
        vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(fs).name(c"main"),
    ];
    let bindings=[vk::VertexInputBindingDescription::default().binding(0).stride(16).input_rate(vk::VertexInputRate::VERTEX)];
    let attributes=[vk::VertexInputAttributeDescription::default().location(0).binding(0).format(vk::Format::R32G32B32A32_SFLOAT).offset(0)];
    let vertex=if fetch{vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(&bindings).vertex_attribute_descriptions(&attributes)}
        else{vk::PipelineVertexInputStateCreateInfo::default()};
    let assembly=vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport=vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
    let raster=vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE).front_face(vk::FrontFace::COUNTER_CLOCKWISE).line_width(1.0);
    let mask=[msaa.map_or(1,|x|x.0)];
    let samples=vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(if msaa.is_some(){vk::SampleCountFlags::TYPE_4}else{vk::SampleCountFlags::TYPE_1}).sample_mask(&mask);
    let attachment=[vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::from_raw(state&15)).blend_enable(state&16!=0)
        .src_color_blend_factor(vk::BlendFactor::ONE).dst_color_blend_factor(vk::BlendFactor::ONE).color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE).dst_alpha_blend_factor(vk::BlendFactor::ZERO).alpha_blend_op(vk::BlendOp::ADD)];
    let blend=vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachment);
    let dynamics=[vk::DynamicState::VIEWPORT,vk::DynamicState::SCISSOR];
    let dynamic=vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamics);
    let formats=[format];
    let mut rendering=vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
    let stencil=vk::StencilOpState::default().fail_op(vk::StencilOp::KEEP).depth_fail_op(vk::StencilOp::KEEP)
        .pass_op(if msaa.is_some_and(|x|x.1){vk::StencilOp::REPLACE}else{vk::StencilOp::KEEP})
        .compare_op(if msaa.is_some_and(|x|x.1){vk::CompareOp::ALWAYS}else{vk::CompareOp::EQUAL})
        .compare_mask(255).write_mask(if msaa.is_some_and(|x|x.1){255}else{0}).reference(1);
    let depth_state=vk::PipelineDepthStencilStateCreateInfo::default().stencil_test_enable(msaa.is_some()).front(stencil).back(stencil).depth_test_enable(depth.is_some())
        .depth_write_enable(depth.is_some_and(|s|s&8!=0)).depth_compare_op(vk::CompareOp::from_raw((depth.unwrap_or(7)&7) as i32));
    if depth.is_some(){rendering=rendering.depth_attachment_format(vk::Format::D32_SFLOAT);}
    if msaa.is_some(){rendering=rendering.stencil_attachment_format(vk::Format::D32_SFLOAT_S8_UINT);}
    let mut info=vk::GraphicsPipelineCreateInfo::default().stages(&stages).viewport_state(&viewport).rasterization_state(&raster)
        .multisample_state(&samples).color_blend_state(&blend).dynamic_state(&dynamic)
        .layout(layout).push_next(&mut rendering);
    if !mesh{info=info.vertex_input_state(&vertex).input_assembly_state(&assembly);}
    if depth.is_some() || msaa.is_some(){info=info.depth_stencil_state(&depth_state);}
    let result=unsafe{r.d.create_graphics_pipelines(r.cache,&[info],None)};
    r.save_pipeline(result)
}
fn draw(r:&mut Resources<'_>,cb:vk::CommandBuffer,pipeline:vk::Pipeline,layout:vk::PipelineLayout,
        buffer:vk::Buffer,span:Span,width:u32,height:u32,rgba:u32)->Result<()> {
    let (image,view)=r.color_image(width,height)?;
    let to_color=[vk::ImageMemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::NONE)
        .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
        .dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
        .old_layout(vk::ImageLayout::UNDEFINED).new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image).subresource_range(color_range())];
    let rect=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}};
    let attachment=[vk::RenderingAttachmentInfo::default().image_view(view)
        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL).load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE).clear_value(vk::ClearValue{color:vk::ClearColorValue{float32:[0.0;4]}})];
    let info=vk::RenderingInfo::default().render_area(rect).layer_count(1).color_attachments(&attachment);
    let viewport=[vk::Viewport{x:0.0,y:0.0,width:width as f32,height:height as f32,min_depth:0.0,max_depth:1.0}];
    let color:Vec<u8>=rgba.to_le_bytes().iter().flat_map(|x|(*x as f32/255.0).to_ne_bytes()).collect();
    let to_copy=[vk::ImageMemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
        .src_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
        .dst_stage_mask(vk::PipelineStageFlags2::COPY).dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
        .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL).new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image).subresource_range(color_range())];
    let copy=[vk::BufferImageCopy::default().buffer_offset(span.offset)
        .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1))
        .image_extent(vk::Extent3D{width,height,depth:1})];
    unsafe{
        r.d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&to_color));
        r.d.cmd_begin_rendering(cb,&info);
        r.d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,pipeline);
        r.d.cmd_set_viewport(cb,0,&viewport);
        r.d.cmd_set_scissor(cb,0,&[rect]);
        r.d.cmd_push_constants(cb,layout,vk::ShaderStageFlags::FRAGMENT,0,&color);
        r.d.cmd_draw(cb,3,1,0,0);
        r.d.cmd_end_rendering(cb);
        r.d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&to_copy));
        r.d.cmd_copy_image_to_buffer(cb,image,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,buffer,&copy);
    }
    Ok(())
}
impl Native<'_> {
    fn execute_native(&mut self,plan:&Plan)->Result<Receipt> {
        let start=std::time::Instant::now();
        let d=self.device;
        let props=unsafe{self.instance.get_physical_device_properties(self.physical)};
        let limits=props.limits;
        let memory=unsafe{self.instance.get_physical_device_memory_properties(self.physical)};
        let mode=match std::env::var("WORMHOLE_BUFFER_PLACEMENT"){
            Ok(v)=>PlacementMode::parse(&v)?,
            Err(std::env::VarError::NotPresent)=>PlacementMode::Default,
            Err(e)=>return Err(e.into()),
        };
        // Budget is a conservative snapshot of available heap capacity, not a reservation.
        let extensions=unsafe{self.instance.enumerate_device_extension_properties(self.physical)?};
        let has_budget=extensions.iter().any(|e| unsafe{std::ffi::CStr::from_ptr(e.extension_name.as_ptr())}==ash::ext::memory_budget::NAME);
        let mut budget=vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        if has_budget {
            let mut props=vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
            unsafe{self.instance.get_physical_device_memory_properties2(self.physical,&mut props);}
        }
        let override_cap=match std::env::var("WORMHOLE_HEAP_CAP_BYTES"){
            Ok(v)=>Some(v.parse::<u64>()?),
            Err(std::env::VarError::NotPresent)=>None,
            Err(e)=>return Err(e.into()),
        };
        let caps:Vec<u64>=memory.memory_heaps[..memory.memory_heap_count as usize].iter().enumerate()
            .map(|(i,h)|{
                let free=if has_budget{h.size.min(budget.heap_budget[i].saturating_sub(budget.heap_usage[i]))}else{h.size};
                free.min(override_cap.unwrap_or(u64::MAX))
            }).collect();
        println!("V02_BUDGET source={} placement={}",if has_budget{"extension_snapshot"}else{"heap_size"},mode.label());
        for (i,&cap) in caps.iter().enumerate(){println!("V02_HEAP_LIMIT heap={i} bytes={cap}");}
        let mut r=Resources::new(d,memory,HeapLimits::new(caps),mode);
        let needs_bindless=plan.commands().iter().any(|c|matches!(c,Command::ImageBindlessDraw{..}));
        let image_count=plan.commands().iter().map(|c|match c{Command::Draw{..}=>1u32,Command::Raster{..}=>3,Command::ImageMsaaResolve{..}=>2,_=>0}).sum::<u32>()+plan.images().len() as u32;
        // One zero source can initialize each backing; uploads and readbacks
        // use distinct packed regions, all sizes and offsets are four-aligned.
        let zero_bytes=if mode.staged(){plan.memory().resident_backings().map(|(_,n)|n).max().unwrap_or(0)}else{0};
        let upload_bytes:u64=plan.commands().iter().filter_map(|c|match c{Command::Upload{dst,..}=>Some(dst.size),_=>None}).sum();
        let readback_bytes:u64=if mode.staged(){plan.reads().iter().map(|s|s.size).sum()}else{0};
        let staging_size=zero_bytes.checked_add(upload_bytes).and_then(|n|n.checked_add(readback_bytes)).ok_or("staging size overflow")?;
        let reserve=image_count+u32::from(staging_size>0)+if needs_bindless{2}else{0};
        let buffer_limit=limits.max_memory_allocation_count.checked_sub(reserve).ok_or("image/staging allocation count exceeds device limit")?;
        let buffers=r.buffers(plan.memory().resident_backings(),buffer_limit,self.bda)?;
        let staging=if staging_size>0{
            let b=r.staging(staging_size)?;
            unsafe{
                let ptr=d.map_memory(b.memory,0,staging_size,vk::MemoryMapFlags::empty())?.cast::<u8>();
                std::ptr::write_bytes(ptr,0,staging_size as usize);
                let mut offset=zero_bytes as usize;
                for c in plan.commands(){
                    if let Command::Upload{dst,seed}=*c{
                        // Host-generated nonuniform wrapping pattern, copied by the GPU.
                        for i in 0..dst.size/4{
                            let word=seed.wrapping_add(i as u32).to_le_bytes();
                            std::ptr::copy_nonoverlapping(word.as_ptr(),ptr.add(offset),4);
                            offset+=4;
                        }
                    }
                }
                d.unmap_memory(b.memory);
            }
            Some(b)
        }else{None};
        if let Some(cache)=self.cache{r.cache=cache;}else{
            r.cache=unsafe{d.create_pipeline_cache(&vk::PipelineCacheCreateInfo::default(),None)?};r.owns_cache=true;
        }
        let pool_info=vk::CommandPoolCreateInfo::default().queue_family_index(self.family)
            .flags(vk::CommandPoolCreateFlags::TRANSIENT);
        r.command_pool=unsafe{d.create_command_pool(&pool_info,None)?};
        let command_buffers=unsafe{d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default()
            .command_pool(r.command_pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(plan.submissions().len() as u32))?};
        let mut batch=0usize;
        let mut cb=command_buffers[0];
        let dispatches=plan.commands().iter().filter(|x|matches!(x,Command::Dispatch{..})).count() as u32;
        let compute=if dispatches>0 {
            let bindings=[vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE)];
            let set=unsafe{d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),None)?};
            r.set_layouts.push(set);
            let layout=r.layout(&[set],&[])?;
            let sizes=[vk::DescriptorPoolSize::default().ty(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(dispatches)];
            r.descriptor_pool=unsafe{d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default()
                .max_sets(dispatches).pool_sizes(&sizes),None)?};
            Some((set,layout))
        }else{None};
        let sampled_sources:BTreeSet<_>=plan.commands().iter().filter_map(|c|match c{Command::ImageSample{src,..}=>Some(*src),_=>None}).collect();
        let mut sampled_ids:BTreeSet<_>=sampled_sources.iter().map(|s|s.id).collect();
        sampled_ids.extend(plan.commands().iter().filter_map(|c|match c{
            Command::ImageTransition{sub,after:State::Sampled,..}=>Some(sub.id),_=>None
        }));
        let persistent=make_persistent_images(&mut r,self.instance,self.physical,plan.images(),&sampled_ids)?;
        let mut sample=if sampled_sources.is_empty(){None}else{
            Some(Sampling::new(&mut r,self.shader_dir,&persistent,plan.images(),&sampled_sources)?)
        };
        let bindless_sources:BTreeSet<_>=plan.commands().iter().filter_map(|c|match c{Command::ImageBindlessDraw{src,..}=>Some(*src),_=>None}).collect();
        let mut bindless=if bindless_sources.is_empty(){None}else{
            Some(GraphicsBindless::new(&mut r,self.instance,self.physical,self.shader_dir,&persistent,&bindless_sources)?)
        };
        let mut bindless_draws=0usize;
        let mut sample_draws=0usize;
        let graphics=if plan.commands().iter().any(|x|matches!(x,Command::Draw{..}|Command::ImageDraw{..})){
            let features=unsafe{self.instance.get_physical_device_format_properties(self.physical,FORMAT)}.optimal_tiling_features;
            if !features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT|vk::FormatFeatureFlags::TRANSFER_SRC){
                return Err("offscreen RGBA8 format unsupported".into());
            }
            let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::FRAGMENT).offset(0).size(16)];
            let layout=r.layout(&[],&push)?;
            Some((make_graphics(&mut r,layout,self.shader_dir)?,layout))
        }else{None};
        let graphics_profiles:BTreeSet<_>=plan.commands().iter().filter_map(|c|match c{Command::ImageTranslatedDraw{smooth,..}=>Some(*smooth),_=>None}).collect();
        let mut translated_graphics=BTreeMap::new();
        if !graphics_profiles.is_empty(){
            let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT).offset(0).size(128)];
            let layout=r.layout(&[],&push)?;
            for smooth in graphics_profiles{
                let (v,p)=if smooth{("vs_smooth.spv","ps_smooth.spv")}else{("vs_fixture.spv","ps_fixture.spv")};
                let vs=read_words(&self.shader_dir.join(v))?;
                let fs=read_words(&self.shader_dir.join(p))?;
                check_graphics_fixture(self.instance,self.physical,&vs,&fs,smooth,false,false,false)?;
                translated_graphics.insert(smooth,(make_graphics_modules(&mut r,layout,&vs,&fs,15,false)?,layout));
            }
        }
        let vertex_graphics=if plan.commands().iter().any(|c|matches!(c,Command::ImageVertexDraw{..})){
            let vs=read_words(&self.shader_dir.join("vs_fetch.spv"))?;
            let fs=read_words(&self.shader_dir.join("ps_fetch.spv"))?;
            check_graphics_fixture(self.instance,self.physical,&vs,&fs,false,true,false,false)?;
            let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT).offset(0).size(128)];
            let layout=r.layout(&[],&push)?;
            Some((make_graphics_modules(&mut r,layout,&vs,&fs,15,true)?,layout))
        }else{None};
        let mesh_graphics=if plan.commands().iter().any(|c|matches!(c,Command::ImageMeshDraw{..})){
            let ms=read_words(&self.shader_dir.join("ms_fixture.spv"))?;
            let ps=read_words(&self.shader_dir.join("ps_mesh.spv"))?;
            check_mesh_limits(self.instance,self.physical,&ms)?;
            check_graphics_fixture(self.instance,self.physical,&ms,&ps,false,false,false,true)?;
            let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::MESH_EXT|vk::ShaderStageFlags::FRAGMENT).offset(0).size(128)];
            let layout=r.layout(&[],&push)?;
            Some((make_graphics_stages(&mut r,layout,&ms,&ps,15,false,true,None)?,layout,ash::ext::mesh_shader::Device::new(self.instance,d)))
        }else{None};
        let msaa_masks:BTreeSet<_>=plan.commands().iter().filter_map(|c|match c{Command::ImageMsaaResolve{mask,..}=>Some(*mask),_=>None}).collect();
        let mut msaa_pipelines=BTreeMap::new();let mut msaa_views=BTreeMap::new();let mut msaa_draws=0usize;
        let msaa_layout=if msaa_masks.is_empty(){None}else{
            if !limits.framebuffer_color_sample_counts.contains(vk::SampleCountFlags::TYPE_4) ||
                !limits.framebuffer_stencil_sample_counts.contains(vk::SampleCountFlags::TYPE_4){
                return Err("four-sample framebuffer unsupported".into());
            }
            for (format,usage) in [(FORMAT,vk::ImageUsageFlags::COLOR_ATTACHMENT),
                (vk::Format::D32_SFLOAT_S8_UINT,vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT)]{
                let caps=unsafe{self.instance.get_physical_device_image_format_properties(self.physical,format,vk::ImageType::TYPE_2D,
                    vk::ImageTiling::OPTIMAL,usage,vk::ImageCreateFlags::empty())?};
                if !caps.sample_counts.contains(vk::SampleCountFlags::TYPE_4){return Err("four-sample format unsupported".into());}
            }
            let vs=read_words(&self.shader_dir.join("fullscreen.vert.spv"))?;
            let fs=read_words(&self.shader_dir.join("solid.frag.spv"))?;
            let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::FRAGMENT).offset(0).size(16)];
            let layout=r.layout(&[],&push)?;
            let clip=read_words(&self.shader_dir.join("stencil_clip.frag.spv"))?;
            let write=make_graphics_options(&mut r,layout,&vs,&clip,0,false,false,None,Some((15,true)))?;
            for mask in msaa_masks{msaa_pipelines.insert(mask,make_graphics_options(&mut r,layout,&vs,&fs,15,false,false,None,Some((mask,false)))?);}
            Some((layout,write))
        };
        let depth_states:BTreeSet<_>=plan.commands().iter().filter_map(|c|match c{Command::ImageDepthDraw{state,..}=>Some(*state),_=>None}).collect();
        let mut depth_pipelines=BTreeMap::new();let mut depth_views=BTreeMap::new();let mut depth_draws=0usize;
        let depth_layout=if depth_states.is_empty(){None}else{
            let vs=read_words(&self.shader_dir.join("depth.vert.spv"))?;
            let fs=read_words(&self.shader_dir.join("solid.frag.spv"))?;
            let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT).offset(0).size(20)];
            let layout=r.layout(&[],&push)?;
            for state in depth_states{depth_pipelines.insert(state,make_graphics_stages(&mut r,layout,&vs,&fs,15,false,false,Some(state))?);}
            Some(layout)
        };
        let mut mesh_draws=0usize;
        let mut vertex_draws=0usize;
        let mut translated_views=BTreeMap::new();let mut translated_draws=0usize;
        let states:BTreeSet<_>=plan.commands().iter().filter_map(|c|match c{Command::ImageStateDraw{state,..}=>Some(*state),_=>None}).collect();
        let mut configured=BTreeMap::new();let mut configured_views=BTreeMap::new();let mut configured_draws=0usize;
        let configured_layout=if states.is_empty(){None}else{
            let features=unsafe{self.instance.get_physical_device_format_properties(self.physical,FORMAT)}.optimal_tiling_features;
            if !features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT|vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND){
                return Err("configured graphics format unsupported".into());
            }
            let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::FRAGMENT).offset(0).size(16)];
            let layout=r.layout(&[],&push)?;
            for state in states{configured.insert(state,make_graphics_state(&mut r,layout,self.shader_dir,"solid.frag.spv",state)?);}
            Some(layout)
        };
        let raster=if plan.commands().iter().any(|c|matches!(c,Command::Raster{..})){
            let depth=unsafe{self.instance.get_physical_device_format_properties(self.physical,vk::Format::D32_SFLOAT)}.optimal_tiling_features;
            let color=unsafe{self.instance.get_physical_device_format_properties(self.physical,FORMAT)}.optimal_tiling_features;
            if !depth.contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT) ||
                !color.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT|vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND|vk::FormatFeatureFlags::TRANSFER_SRC){
                return Err("V05 required depth/color format features unavailable".into());
            }
            let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT).offset(0).size(20)];
            let layout=r.layout(&[],&push)?;
            Some((make_indexed_graphics(&mut r,layout,self.shader_dir,false)?,make_indexed_graphics(&mut r,layout,self.shader_dir,true)?,layout))
        }else{None};
        let address_compute=if plan.commands().iter().any(|c|matches!(c,Command::AddressAdd{..})) {
            let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::COMPUTE).offset(0).size(20)];
            let layout=r.layout(&[],&push)?;
            let module=r.shader(&read_words(&self.shader_dir.join("address-add.comp.spv"))?)?;
            let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
            let info=[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)];
            let result=unsafe{d.create_compute_pipelines(r.cache,&info,None)};
            Some((r.save_pipeline(result)?,layout))
        }else{None};
        let translated_layout=if plan.commands().iter().any(|c|matches!(c,Command::Translated{..})){
            let range=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::COMPUTE).offset(0).size(144)];
            if limits.max_push_constants_size<144{return Err("V04 translated dispatch needs full ABI".into());}
            Some(r.layout(&[],&range)?)
        }else{None};
        let mut translated_pipelines=HashMap::<u32,vk::Pipeline>::new();
        let mut translated_dispatches=0;
        let mut address_dispatches=0;
        let mut compute_cache=HashMap::<ScalarAdd,vk::Pipeline>::new();
        unsafe{d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;}
        global_barrier(d,cb);
        if mode.staged(){
            let stage=staging.ok_or("missing staging buffer")?;
            for b in buffers.values(){
                let region=[vk::BufferCopy::default().size(b.size)];
                unsafe{d.cmd_copy_buffer(cb,stage.handle,b.handle,&region);}
            }
            global_barrier(d,cb);
        }
        if let Some(b)=&bindless{b.initialize(d,cb);}
        let mut upload_offset=zero_bytes;
        for (index,&command) in plan.commands().iter().enumerate(){
            match command {
                Command::Fill{dst,value}=>unsafe{d.cmd_fill_buffer(cb,buffers[&dst.backing].handle,dst.offset,dst.size,value)},
                Command::Copy{src,dst}=>{
                    let regions=[vk::BufferCopy::default().src_offset(src.offset).dst_offset(dst.offset).size(src.size)];
                    unsafe{d.cmd_copy_buffer(cb,buffers[&src.backing].handle,buffers[&dst.backing].handle,&regions);}
                },
                Command::Dispatch{dst,shader}=>{
                    let (set_layout,layout)=compute.ok_or("compute resources missing")?;
                    if dst.offset%limits.min_storage_buffer_offset_alignment.max(1)!=0 || dst.size>limits.max_storage_buffer_range as u64
                        || dst.size/4>limits.max_compute_work_group_count[0] as u64 {return Err("device storage buffer or dispatch limit".into());}
                    let pipeline=if let Some(&p)=compute_cache.get(&shader){p}else{
                        let p=make_compute(&mut r,layout,shader)?;compute_cache.insert(shader,p);p
                    };
                    let sets=[set_layout];
                    let set=unsafe{d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(r.descriptor_pool).set_layouts(&sets))?}[0];
                    let buffer_info=[vk::DescriptorBufferInfo::default().buffer(buffers[&dst.backing].handle).offset(dst.offset).range(dst.size)];
                    let writes=[vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&buffer_info)];
                    unsafe{
                        d.update_descriptor_sets(&writes,&[]);
                        d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,pipeline);
                        d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::COMPUTE,layout,0,&[set],&[]);
                        d.cmd_dispatch(cb,(dst.size/4) as u32,1,1);
                    }
                },
                Command::Upload{dst,..}=>{
                    let stage=staging.ok_or("missing upload staging buffer")?;
                    let region=[vk::BufferCopy::default().src_offset(upload_offset).dst_offset(dst.offset).size(dst.size)];
                    unsafe{d.cmd_copy_buffer(cb,stage.handle,buffers[&dst.backing].handle,&region);}
                    upload_offset+=dst.size;
                },
                Command::AddressAdd{src,dst,delta}=>{
                    let (pipeline,layout)=address_compute.ok_or("buffer device addressing not enabled")?;
                    if src.size!=dst.size || dst.size/4>limits.max_compute_work_group_count[0] as u64 {
                        return Err("address dispatch range or group limit".into());
                    }
                    let source=buffers[&src.backing].address(src)?;
                    let destination=buffers[&dst.backing].address(dst)?;
                    let mut push=[0u8;20];
                    push[..8].copy_from_slice(&source.to_ne_bytes());
                    push[8..16].copy_from_slice(&destination.to_ne_bytes());
                    push[16..20].copy_from_slice(&delta.to_ne_bytes());
                    unsafe{
                        d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,pipeline);
                        d.cmd_push_constants(cb,layout,vk::ShaderStageFlags::COMPUTE,0,&push);
                        d.cmd_dispatch(cb,(dst.size/4) as u32,1,1);
                    }
                    address_dispatches+=1;
                },
                Command::Barrier{span:_}=>{
                    // A conservative full memory dependency covers aliases as
                    // well as separate buffers. State validation happens in V04 IR.
                    global_barrier(d,cb);
                },
                Command::Translated{dst,wave}=>{
                    let layout=translated_layout.ok_or("translated pipeline layout missing")?;
                    let pipeline=if let Some(&p)=translated_pipelines.get(&wave){p}else{
                        let p=make_translated_compute(&mut r,self.instance,self.physical,self.shader_dir,wave,layout)?;
                        translated_pipelines.insert(wave,p);p
                    };
                    let b=buffers[&dst.backing];
                    // Bounded fixture ABI: guest VA = offset within this backing,
                    // not the title's process-wide console VA.
                    b.address(dst)?;
                    let mut push=[0u8;144];
                    push[..8].copy_from_slice(&dst.offset.to_le_bytes());
                    push[128..136].copy_from_slice(&b.address.to_le_bytes());
                    unsafe{
                        d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,pipeline);
                        d.cmd_push_constants(cb,layout,vk::ShaderStageFlags::COMPUTE,0,&push);
                        d.cmd_dispatch(cb,1,1,1);
                    }
                    translated_dispatches+=1;
                },
                Command::Detile{src,dst,sub}=>{
                    let copy=&plan.xg()[&sub];
                    let regions:Vec<_>=copy.runs.iter().map(|run|vk::BufferCopy::default()
                        .src_offset(src.offset+run.source).dst_offset(dst.offset+run.dest).size(run.bytes)).collect();
                    unsafe{d.cmd_copy_buffer(cb,buffers[&src.backing].handle,buffers[&dst.backing].handle,&regions);}
                    println!("V05_XG_DETILE image={} mip={} layer={} layout={} source_bytes={} linear_bytes={} runs={}",
                        sub.id,sub.mip,sub.layer,copy.layout,copy.source_bytes,copy.linear_bytes,regions.len());
                },
                Command::ImageTransition{sub,before,after}=>{
                    transition_image(d,cb,persistent[&sub.id],sub,before,after,plan.images()[&sub.id].format);
                },
                Command::ImageUpload{sub,src,pitch}=>{
                    let region=image_region(plan.images()[&sub.id],sub,src.offset,pitch)?;
                    unsafe{d.cmd_copy_buffer_to_image(cb,buffers[&src.backing].handle,persistent[&sub.id],vk::ImageLayout::TRANSFER_DST_OPTIMAL,&[region]);}
                },
                Command::ImageRead{sub,dst,pitch}=>{
                    let region=image_region(plan.images()[&sub.id],sub,dst.offset,pitch)?;
                    unsafe{d.cmd_copy_image_to_buffer(cb,persistent[&sub.id],vk::ImageLayout::TRANSFER_SRC_OPTIMAL,buffers[&dst.backing].handle,&[region]);}
                },
                Command::ImageCopy{src,dst}=>{
                    let (width,height)=plan.images()[&src.id].extent(src.mip)?;
                    let aspect=image_aspect(plan.images()[&src.id].format);
                    let region=vk::ImageCopy::default().src_subresource(sub_layers(src).aspect_mask(aspect)).dst_subresource(sub_layers(dst).aspect_mask(aspect))
                        .extent(vk::Extent3D{width,height,depth:1});
                    unsafe{d.cmd_copy_image(cb,persistent[&src.id],vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        persistent[&dst.id],vk::ImageLayout::TRANSFER_DST_OPTIMAL,&[region]);}
                },
                Command::ImageSample{src,dst}=>{
                    let sampler=sample.as_mut().ok_or("sampling pipeline missing")?;
                    let (width,height)=plan.images()[&dst.id].extent(dst.mip)?;
                    sampler.draw(&mut r,cb,persistent[&dst.id],src,dst,width,height)?;
                    sample_draws+=1;
                },
                Command::ImageMsaaResolve{sub,background,foreground,rect,mask}=>{
                    let (layout,write)=msaa_layout.ok_or("multisample graphics layout missing")?;
                    if !msaa_views.contains_key(&sub){
                        let view=persistent_view(&mut r,persistent[&sub.id],sub,Format::Rgba8)?;
                        msaa_views.insert(sub,view);
                    }
                    let (width,height)=plan.images()[&sub.id].extent(0)?;
                    draw_msaa_stencil(&mut r,self.instance,self.physical,cb,msaa_views[&sub],layout,write,msaa_pipelines[&mask],width,height,background,foreground,rect)?;
                    msaa_draws+=1;
                },
                Command::ImageDepthDraw{color,depth,rgba,z,rect,state}=>{
                    let layout=depth_layout.ok_or("depth graphics layout missing")?;
                    for sub in [color,depth]{
                        if !depth_views.contains_key(&sub){
                            let view=persistent_view(&mut r,persistent[&sub.id],sub,plan.images()[&sub.id].format)?;
                            depth_views.insert(sub,view);
                        }
                    }
                    let (width,height)=plan.images()[&color.id].extent(0)?;
                    let mut push:Vec<u8>=rgba.to_le_bytes().iter().flat_map(|x|(*x as f32/255.0).to_ne_bytes()).collect();
                    push.extend(z.to_ne_bytes());
                    draw_push_depth_view(d,cb,depth_views[&color],depth_pipelines[&state],layout,width,height,rect,
                        vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT,&push,None,None,Some(depth_views[&depth]));
                    depth_draws+=1;
                },
                Command::ImageMeshDraw{sub,rgba,rect}=>{
                    let (pipeline,layout,loader)=mesh_graphics.as_ref().ok_or("mesh graphics pipeline missing")?;
                    let view=if let Some(&v)=translated_views.get(&sub){v}else{
                        let v=persistent_view(&mut r,persistent[&sub.id],sub,Format::Rgba8)?;
                        translated_views.insert(sub,v);v
                    };
                    let (width,height)=plan.images()[&sub.id].extent(sub.mip)?;
                    let mut push=[0u8;128];
                    for (i,c) in rgba.to_le_bytes().into_iter().enumerate(){push[i*4..i*4+4].copy_from_slice(&(c as f32/255.0).to_ne_bytes());}
                    draw_push_view(d,cb,view,*pipeline,*layout,width,height,rect,
                        vk::ShaderStageFlags::MESH_EXT|vk::ShaderStageFlags::FRAGMENT,&push,None,Some(loader));
                    mesh_draws+=1;
                },
                Command::ImageBindlessDraw{src,dst,mode}=>{
                    let b=bindless.as_mut().ok_or("bindless graphics resources missing")?;
                    let (width,height)=plan.images()[&dst.id].extent(dst.mip)?;
                    b.draw(&mut r,cb,persistent[&dst.id],src,dst,width,height,mode)?;
                    bindless_draws+=1;
                },
                Command::ImageVertexDraw{sub,vertices,rgba}=>{
                    let (pipeline,layout)=vertex_graphics.ok_or("vertex graphics pipeline missing")?;
                    let view=if let Some(&v)=translated_views.get(&sub){v}else{
                        let v=persistent_view(&mut r,persistent[&sub.id],sub,Format::Rgba8)?;
                        translated_views.insert(sub,v);v
                    };
                    let (width,height)=plan.images()[&sub.id].extent(sub.mip)?;
                    let mut push=[0u8;128];
                    for (i,c) in rgba.to_le_bytes().into_iter().enumerate(){push[i*4..i*4+4].copy_from_slice(&(c as f32/255.0).to_ne_bytes());}
                    draw_push_view(d,cb,view,pipeline,layout,width,height,DrawRect{x:0,y:0,width,height},
                        vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT,&push,
                        Some((buffers[&vertices.backing].handle,vertices.offset)),None);
                    vertex_draws+=1;
                },
                Command::ImageTranslatedDraw{sub,rgba,rect,smooth}=>{
                    let &(pipeline,layout)=translated_graphics.get(&smooth).ok_or("translated graphics pipeline missing")?;
                    let view=if let Some(&v)=translated_views.get(&sub){v}else{
                        let v=persistent_view(&mut r,persistent[&sub.id],sub,Format::Rgba8)?;
                        translated_views.insert(sub,v);v
                    };
                    let (width,height)=plan.images()[&sub.id].extent(sub.mip)?;
                    let mut push=[0u8;128];
                    for (i,c) in rgba.to_le_bytes().into_iter().enumerate(){
                        push[i*4..i*4+4].copy_from_slice(&(c as f32/255.0).to_ne_bytes());
                    }
                    draw_push_view(d,cb,view,pipeline,layout,width,height,rect,
                        vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT,&push,None,None);
                    translated_draws+=1;
                },
                Command::ImageStateDraw{sub,rgba,rect,state}=>{
                    let layout=configured_layout.ok_or("configured layout missing")?;
                    let view=if let Some(&v)=configured_views.get(&sub){v}else{
                        let v=persistent_view(&mut r,persistent[&sub.id],sub,Format::Rgba8)?;
                        configured_views.insert(sub,v);v
                    };
                    let (width,height)=plan.images()[&sub.id].extent(sub.mip)?;
                    draw_color_view(d,cb,view,configured[&state],layout,width,height,rgba,rect);
                    configured_draws+=1;
                },
                Command::ImageDraw{sub,rgba,left}=>{
                    let (pipeline,layout)=graphics.ok_or("persistent graphics pipeline missing")?;
                    let (width,height)=plan.images()[&sub.id].extent(sub.mip)?;
                    draw_persistent(&mut r,cb,persistent[&sub.id],sub,pipeline,layout,width,height,rgba,left)?;
                },
                Command::Raster{dst,width,height}=>{
                    if width>limits.max_image_dimension2_d || height>limits.max_image_dimension2_d ||
                        width>limits.max_framebuffer_width || height>limits.max_framebuffer_height ||
                        width>limits.max_viewport_dimensions[0] || height>limits.max_viewport_dimensions[1]{
                        return Err("V05 raster extent exceeds device limits".into());
                    }
                    let (opaque,blend,layout)=raster.ok_or("raster resources missing")?;
                    draw_indexed_fixture(&mut r,cb,opaque,blend,layout,buffers[&dst.backing].handle,dst,width,height)?;
                },
                Command::Draw{dst,width,height,rgba}=>{
                    if width>limits.max_image_dimension2_d || height>limits.max_image_dimension2_d ||
                        width>limits.max_framebuffer_width || height>limits.max_framebuffer_height {
                        return Err("device image or framebuffer limit".into());
                    }
                    let (pipeline,layout)=graphics.ok_or("graphics resources missing")?;
                    draw(&mut r,cb,pipeline,layout,buffers[&dst.backing].handle,dst,width,height,rgba)?;
                },
            }
            global_barrier(d,cb);
            if index+1==plan.submissions()[batch].0 && batch+1<command_buffers.len(){
                unsafe{d.end_command_buffer(cb)?;}
                batch+=1;cb=command_buffers[batch];
                unsafe{d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;}
                global_barrier(d,cb);
            }
        }
        let mut read_offset=zero_bytes+upload_bytes;
        if mode.staged(){
            let stage=staging.ok_or("missing readback staging buffer")?;
            for s in plan.reads(){
                let region=[vk::BufferCopy::default().src_offset(s.offset).dst_offset(read_offset).size(s.size)];
                unsafe{d.cmd_copy_buffer(cb,buffers[&s.backing].handle,stage.handle,&region);}
                read_offset+=s.size;
            }
            global_barrier(d,cb);
        }
        unsafe{d.end_command_buffer(cb)?;}
        let current=unsafe{d.get_semaphore_counter_value(self.semaphore)?};
        let end=current.checked_add(command_buffers.len() as u64).ok_or("timeline exhausted")?;
        let mut host_waits=0usize;
        for (i,&cb) in command_buffers.iter().enumerate(){
            let next=current+i as u64+1;
            let command=[vk::CommandBufferSubmitInfo::default().command_buffer(cb)];
            let signal=[vk::SemaphoreSubmitInfo::default().semaphore(self.semaphore).value(next)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
            let waits=[vk::SemaphoreSubmitInfo::default().semaphore(self.semaphore).value(next-1)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
            let submit=[vk::SubmitInfo2::default().command_buffer_infos(&command).signal_semaphore_infos(&signal).wait_semaphore_infos(&waits)];
            unsafe{d.queue_submit2(self.queue,&submit,vk::Fence::null())?;}
            r.submitted=true;
            if plan.submissions()[i].1 || i+1==command_buffers.len(){
                unsafe{d.wait_semaphores(&vk::SemaphoreWaitInfo::default().semaphores(&[self.semaphore]).values(&[next]),30_000_000_000)?;}
                if unsafe{d.get_semaphore_counter_value(self.semaphore)?}!=next{return Err("timeline completion mismatch".into());}
                r.submitted=false;
                if plan.submissions()[i].1{host_waits+=1;}
            }
        }
        if command_buffers.len()>1 || host_waits>0 || translated_dispatches>0{
            println!("V04_QUEUE_SUBMITS batches={} timeline_start={current} timeline_end={end} host_waits={host_waits} translated_dispatches={translated_dispatches}",command_buffers.len());
        }
        let mut outputs=Vec::new();
        let mut read_offset=zero_bytes+upload_bytes;
        for s in plan.reads(){
            let (b,offset)=if mode.staged(){
                let b=staging.ok_or("missing readback staging buffer")?;
                let offset=read_offset;read_offset+=s.size;(b,offset)
            }else{let b=buffers[&s.backing];(b,b.offset+s.offset)};
            // Map only coherent memory, never device-only backing.
            let ptr=unsafe{d.map_memory(b.memory,0,vk::WHOLE_SIZE,vk::MemoryMapFlags::empty())?};
            let data=unsafe{std::slice::from_raw_parts(ptr.cast::<u8>().add(offset as usize),s.size as usize).to_vec()};
            unsafe{d.unmap_memory(b.memory);}
            outputs.push(data);
        }
        if staging.is_some(){
            let zero_copied=if mode.staged(){plan.memory().resident_bytes()}else{0};
            println!("V02_STAGING mode={} zero_copied={} upload_bytes={} readback_bytes={} staging_buffer_bytes={}",mode.label(),zero_copied,upload_bytes,readback_bytes,staging_size);
        }
        if let Some(s)=&sample{
            println!("V05_SAMPLING draws={sample_draws} source_views={} target_views={} descriptor_sets={} sampler_count=1",
                s.sets.len(),s.targets.len(),s.sets.len());
        }
        if let Some(b)=&bindless{
            println!("V05_BINDLESS_GRAPHICS draws={bindless_draws} source_sets={} target_views={} samplers=2 table=1",b.sets.len(),b.targets.len());
        }
        if msaa_draws>0{println!("V05_MSAA_STENCIL resolves={msaa_draws} samples=4 pipeline_variants={} target_views={}",msaa_pipelines.len()+1,msaa_views.len());}
        if depth_draws>0{println!("V05_DEPTH_STATE draws={depth_draws} pipeline_variants={} target_views={}",depth_pipelines.len(),depth_views.len());}
        if mesh_draws>0{println!("V05_MESH_GRAPHICS draws={mesh_draws} groups_per_draw=1 local_size=64 max_vertices=3 max_primitives=1");}
        if vertex_draws>0{println!("V05_VERTEX_FETCH draws={vertex_draws} stride=16 vertices_per_draw=3");}
        if translated_draws>0{
            println!("V05_TRANSLATED_GRAPHICS draws={translated_draws} pipeline_variants={} target_views={} pc_bytes=128",translated_graphics.len(),translated_views.len());
        }
        if configured_draws>0{
            println!("V05_GRAPHICS_STATE draws={configured_draws} pipeline_variants={} target_views={}",configured.len(),configured_views.len());
        }
        if !persistent.is_empty(){
            println!("V05_PERSISTENT images={} subresources={} batches={} image_bytes={}",persistent.len(),
                plan.images().values().map(|x|x.mips*x.layers).sum::<u32>(),command_buffers.len(),
                plan.logical_bytes()-plan.memory().resident_bytes());
        }
        if self.bda {println!("V02_ADDRESS dispatches={} addressed_buffers={}",address_dispatches,buffers.len());}
        for (i,used) in r.heap_limits.used().iter().enumerate(){println!("V02_HEAP_USED heap={i} bytes={used}");}
        Ok(Receipt{outputs,elapsed_ns:start.elapsed().as_nanos(),logical_resident_bytes:plan.logical_bytes(),
            physical_allocation_bytes:Some(r.allocated),commands:plan.commands().len(),pipeline_builds:r.pipelines.len()})
    }
}
impl Backend for Native<'_>{
    fn execute(&mut self,plan:&Plan)->wormhole_vulkan::Result<Receipt>{
        self.execute_native(plan).map_err(|e|e.to_string())
    }
}

// V03B executes only trusted, independently generated compiler fixtures.
// A bounded 1 KiB arena does not implement the title's entire address space.
pub fn run_translated(instance:&Instance,d:&Device,physical:vk::PhysicalDevice,family:u32,
    queue:vk::Queue,timeline:vk::Semaphore,module_path:&Path,wave:u32,tail:bool,kind:u8)->Result<()> {
    let image=kind!=0;
    let sample=kind==2;
    const SIZE:u64=1024; const VA:u32=256; const GUARD:u32=0xdeadbeef;
    let mut subgroup=vk::PhysicalDeviceSubgroupProperties::default();
    let mut float=vk::PhysicalDeviceFloatControlsProperties::default();
    let props={
        let mut p=vk::PhysicalDeviceProperties2::default().push_next(&mut subgroup).push_next(&mut float);
        unsafe{instance.get_physical_device_properties2(physical,&mut p);}
        p.properties
    };
    if image && (wave!=32 || tail){return Err("image fixture requires full wave32 ABI".into());}
    let pc_bytes=if tail{128}else{144};
    if props.limits.max_push_constants_size<pc_bytes{return Err("translated fixture push constant limit".into());}
    if props.limits.max_compute_work_group_invocations<wave || props.limits.max_compute_work_group_size[0]<wave {
        return Err("translated workgroup limit".into());
    }
    if wave==32 && (subgroup.subgroup_size!=32 || !subgroup.supported_stages.contains(vk::ShaderStageFlags::COMPUTE)){
        return Err("translated wave32 requires a native 32-lane compute subgroup".into());
    }
    // Inspect the actual module's declared execution modes. Only the exact
    // software integer fixture profile may omit the two pinned controls.
    let words=read_words(module_path)?;
    let controls=translated_float_modes(&words)?;
    let software_integer=!image && controls.is_empty() && props.device_type==vk::PhysicalDeviceType::CPU
        && std::env::var_os("WORMHOLE_REQUIRE_CPU").is_some() && wave==64 && tail;
    if !software_integer{
        if controls!=[(4459,16),(4461,32)] {return Err("unexpected translated fixture float-control modes".into());}
        if float.shader_signed_zero_inf_nan_preserve_float32!=vk::TRUE || float.shader_denorm_preserve_float16!=vk::TRUE{
            return Err("translated fixture float-control property unavailable".into());
        }
    }
    println!("V03_FLOAT_PROFILE software_integer={software_integer}");
    let mp=unsafe{instance.get_physical_device_memory_properties(physical)};
    let caps=mp.memory_heaps[..mp.memory_heap_count as usize].iter().map(|h|h.size.min(1024*1024)).collect();
    let mut r=Resources::new(d,mp,HeapLimits::new(caps),PlacementMode::Staged);
    // Two distinct synthetic T# identities that deliberately collide in the
    // low bits of the eight-dword hash. The third key is not registered.
    let keys=image_keys();
    let sampler_words=sampler_words();
    let table=if sample{
        Some(wormhole_vulkan::descriptor::Snapshot::build_bindless(
            &[(keys[0],1),(keys[1],2)],3,&[(sampler_words[0],1),(sampler_words[1],2)],3,16)?)
    }else if image {
        Some(wormhole_vulkan::descriptor::Snapshot::build(&[(keys[0],1),(keys[1],2)],3,16)?)
    }else{None};
    let table_bytes=table.as_ref().map(|t|t.bytes()).unwrap_or_default();
    let mut backing=vec![(1,SIZE)];
    if image{backing.push((2,table_bytes.len() as u64));}
    let reserve=(if tail{2}else{1})+if image{3}else{0};
    let buffers=r.buffers(backing.into_iter(),props.limits.max_memory_allocation_count.checked_sub(reserve).ok_or("allocation count limit")?,true)?;
    let arena=buffers[&1];
    let address=arena.address(Span{backing:1,offset:0,size:SIZE})?;
    let staging_size=SIZE*2+table_bytes.len() as u64;
    let staging=r.staging(staging_size)?;
    unsafe {
        let ptr=d.map_memory(staging.memory,0,staging_size,vk::MemoryMapFlags::empty())?.cast::<u8>();
        for i in 0..SIZE as usize/4{std::ptr::copy_nonoverlapping(GUARD.to_le_bytes().as_ptr(),ptr.add(i*4),4);}
        std::ptr::write_bytes(ptr.add(SIZE as usize),0,SIZE as usize);
        if image{std::ptr::copy_nonoverlapping(table_bytes.as_ptr(),ptr.add((SIZE*2) as usize),table_bytes.len());}
        d.unmap_memory(staging.memory);
    }
    let mut push=vec![0u8;pc_bytes as usize];
    push[..4].copy_from_slice(&VA.to_le_bytes());
    let mut tail_data=[0u8;16];tail_data[..8].copy_from_slice(&address.to_le_bytes());
    let mut sets=Vec::new();let mut tail_set=None;
    let image_set=if image{let (layout,set,images)=make_image_set(&mut r,instance,physical,buffers[&2],table_bytes.len() as u64,sample)?;sets.push(layout);Some((set,images))}else{None};
    if tail {
        let empty=unsafe{d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default(),None)?};
        r.set_layouts.push(empty);sets.push(empty);
        let bindings=[vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
            .descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE)];
        let layout=unsafe{d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),None)?};
        r.set_layouts.push(layout);sets.push(layout);
        let ubo=r.staging_usage(16,vk::BufferUsageFlags::UNIFORM_BUFFER)?;
        unsafe{
            let ptr=d.map_memory(ubo.memory,0,16,vk::MemoryMapFlags::empty())?.cast::<u8>();
            std::ptr::copy_nonoverlapping(tail_data.as_ptr(),ptr,16);d.unmap_memory(ubo.memory);
        }
        let sizes=[vk::DescriptorPoolSize::default().ty(vk::DescriptorType::UNIFORM_BUFFER).descriptor_count(1)];
        r.descriptor_pool=unsafe{d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),None)?};
        let ls=[layout];
        let set=unsafe{d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(r.descriptor_pool).set_layouts(&ls))?}[0];
        let info=[vk::DescriptorBufferInfo::default().buffer(ubo.handle).offset(0).range(16)];
        let writes=[vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&info)];
        unsafe{d.update_descriptor_sets(&writes,&[]);}tail_set=Some(set);
    }else{push[128..144].copy_from_slice(&tail_data);}
    let ranges=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::COMPUTE).offset(0).size(pc_bytes)];
    let layout=r.layout(&sets,&ranges)?;
    let module=r.shader(&words)?;
    let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
    let infos=[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)];
    let pipeline=r.save_pipeline(unsafe{d.create_compute_pipelines(vk::PipelineCache::null(),&infos,None)})?;
    r.command_pool=unsafe{d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family),None)?};
    let cb=unsafe{d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(r.command_pool)
        .level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1))?}[0];
    unsafe{d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;}
    global_barrier(d,cb);
    unsafe{d.cmd_copy_buffer(cb,staging.handle,arena.handle,&[vk::BufferCopy::default().size(SIZE)]);}
    if let Some((_,images))=&image_set{
        unsafe{d.cmd_copy_buffer(cb,staging.handle,buffers[&2].handle,&[vk::BufferCopy::default().src_offset(SIZE*2).size(table_bytes.len() as u64)]);}
        for (&im,value) in images.iter().zip([0.25f32,1.0,2.0]){
            clear_sampled_image(d,cb,im,value);
        }
    }
    global_barrier(d,cb);
    unsafe{
        d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,pipeline);
        if let Some(set)=tail_set{d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::COMPUTE,layout,1,&[set],&[]);}
        if let Some((set,_))=&image_set{
            d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::COMPUTE,layout,0,&[*set],&[]);
            for (i,key) in keys.iter().enumerate(){
                push[..4].copy_from_slice(&(VA+i as u32*128).to_le_bytes());
                let key=if sample{&keys[1]}else{key};
                for (j,word) in key.iter().enumerate(){push[16+j*4..20+j*4].copy_from_slice(&word.to_le_bytes());}
                if sample{
                    for (j,word) in sampler_words[i].iter().enumerate(){push[48+j*4..52+j*4].copy_from_slice(&word.to_le_bytes());}
                }
                d.cmd_push_constants(cb,layout,vk::ShaderStageFlags::COMPUTE,0,&push);
                d.cmd_dispatch(cb,1,1,1);
                global_barrier(d,cb);
            }
        }else{
            d.cmd_push_constants(cb,layout,vk::ShaderStageFlags::COMPUTE,0,&push);d.cmd_dispatch(cb,1,1,1);
        }
    }
    global_barrier(d,cb);
    unsafe{d.cmd_copy_buffer(cb,arena.handle,staging.handle,&[vk::BufferCopy::default().dst_offset(SIZE).size(SIZE)]);}
    global_barrier(d,cb);
    unsafe{d.end_command_buffer(cb)?;}
    let next=unsafe{d.get_semaphore_counter_value(timeline)?}.checked_add(1).ok_or("timeline exhausted")?;
    let cmds=[vk::CommandBufferSubmitInfo::default().command_buffer(cb)];
    let signals=[vk::SemaphoreSubmitInfo::default().semaphore(timeline).value(next).stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
    unsafe{d.queue_submit2(queue,&[vk::SubmitInfo2::default().command_buffer_infos(&cmds).signal_semaphore_infos(&signals)],vk::Fence::null())?;}
    r.submitted=true;
    unsafe{d.wait_semaphores(&vk::SemaphoreWaitInfo::default().semaphores(&[timeline]).values(&[next]),30_000_000_000)?;}
    r.submitted=false;
    let ptr=unsafe{d.map_memory(staging.memory,0,SIZE*2,vk::MemoryMapFlags::empty())?};
    let data=unsafe{std::slice::from_raw_parts(ptr.cast::<u8>().add(SIZE as usize),SIZE as usize).to_vec()};
    unsafe{d.unmap_memory(staging.memory);}
    let mut expected=vec![GUARD;SIZE as usize/4];
    if image {
        let values=if sample{[1.0f32,0.0,2.0]}else{[1.0f32,2.0,0.25]};
        for (i,value) in values.into_iter().enumerate(){
            expected[VA as usize/4+i*32..VA as usize/4+(i+1)*32].fill(value.to_bits());
        }
    }else{
        for i in 0..wave as usize{expected[VA as usize/4+i]=if wave==32{i as u32}else{40};}
    }
    for (i,(bytes,want)) in data.chunks_exact(4).zip(expected).enumerate(){
        let actual=u32::from_le_bytes(bytes.try_into().unwrap());
        if actual!=want{return Err(format!("translated readback mismatch word={i} actual={actual:#x} expected={want:#x}").into());}
    }
    if let Some(t)=table{
        println!("V03_IMAGE_EXEC physical_subgroup={} table_slots={} table_bytes={} descriptor_count=3 table_device_local=true guard_words=160",subgroup.subgroup_size,t.capacity(),table_bytes.len());
        if sample{println!("V03_SAMPLER_EXEC samplers=3 registered=2 point=1 border_white=1 border_black=1 fallback_clamp_edge=1");}
    }else{
        println!("V03_WAVE_EXEC wave={wave} physical_subgroup={} pc_bytes={pc_bytes} ubo_tail={tail} words={} guard_words={}",subgroup.subgroup_size,wave,SIZE/4-wave as u64);
    }
    Ok(())
}

// SPIR-V OpExecutionMode (16): entry point, mode, literal width.
// Never strip requested execution modes or infer their absence from metadata.
fn translated_float_modes(words:&[u32])->Result<Vec<(u32,u32)>>{
    if words.len()<5 || words[0]!=0x07230203{return Err("invalid SPIR-V header".into());}
    let mut modes=Vec::new();
    let mut i=5;
    while i<words.len(){
        let n=(words[i]>>16) as usize;
        let op=words[i]&0xffff;
        if n==0 || n>words.len()-i{return Err("invalid SPIR-V instruction length".into());}
        if op==16 && n>=3 && (4459..=4463).contains(&words[i+2]){
            if n!=4{return Err("invalid SPIR-V float mode".into());}
            modes.push((words[i+2],words[i+3]));
        }
        i+=n;
    }
    modes.sort_unstable();Ok(modes)
}
#[cfg(test)]
mod translated_profile_tests{
    use super::*;
    #[test] fn mode_words_are_checked(){
        let mut words=vec![0x07230203,0x00010400,0,8,0,(4<<16)|16,1,4461,32,(4<<16)|16,1,4459,16];
        assert_eq!(translated_float_modes(&words).unwrap(),[(4459,16),(4461,32)]);
        words.pop();assert!(translated_float_modes(&words).is_err());
        assert!(translated_float_modes(&[0x07230203,0,0,0,0,0]).is_err());
    }
}

// Reviewed Leonida set-0 ABI. The fixture uses synthetic keys with the
// R32_FLOAT format field (22) and deliberately colliding low hash bits.
// Other T# fields are opaque identities here, not a decoded Xbox image.
fn image_keys()->[[u32;8];3]{
    [[0x10,22<<20,0,0,0,0,0,0],[0x20,22<<20,0,0,0,0,0,0],[0x30,22<<20,0,0,0,0,0,0]]
}
fn make_image_set(r:&mut Resources<'_>,instance:&Instance,physical:vk::PhysicalDevice,
    table:Buffer,table_size:u64,sample:bool)->Result<(vk::DescriptorSetLayout,vk::DescriptorSet,Vec<vk::Image>)>{
    let d=r.d;
    let format=vk::Format::R32_SFLOAT;
    let features=unsafe{instance.get_physical_device_format_properties(physical,format)}.optimal_tiling_features;
    if !features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE|vk::FormatFeatureFlags::TRANSFER_DST){
        return Err("fixture sampled image format unsupported".into());
    }
    let limits=unsafe{instance.get_physical_device_properties(physical)}.limits;
    let sampler_count=if sample{3}else{1};
    if limits.max_per_stage_descriptor_sampled_images<3 || limits.max_descriptor_set_sampled_images<3 ||
        limits.max_per_stage_descriptor_samplers<sampler_count || limits.max_descriptor_set_samplers<sampler_count ||
        limits.max_per_stage_descriptor_storage_buffers<1 || limits.max_descriptor_set_storage_buffers<1 ||
        limits.max_per_stage_resources<4+sampler_count || table_size>limits.max_storage_buffer_range as u64{
        return Err("fixture descriptor limits unsupported".into());
    }
    let mut images=Vec::new();
    let mut views=Vec::new();
    for _ in 0..3{
        let info=vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D).format(format)
            .extent(vk::Extent3D{width:1,height:1,depth:1}).mip_levels(1).array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1).tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::SAMPLED|vk::ImageUsageFlags::TRANSFER_DST)
            .sharing_mode(vk::SharingMode::EXCLUSIVE).initial_layout(vk::ImageLayout::UNDEFINED);
        let im=unsafe{d.create_image(&info,None)?};r.images.push(im);
        let req=unsafe{d.get_image_memory_requirements(im)};
        let ty=r.memory_type(req,vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
        let mem=r.allocate(req.size,ty,Some(vk::MemoryDedicatedAllocateInfo::default().image(im)),false)?;
        unsafe{d.bind_image_memory(im,mem,0)?;}
        let view=unsafe{d.create_image_view(&vk::ImageViewCreateInfo::default().image(im).view_type(vk::ImageViewType::TYPE_2D)
            .format(format).subresource_range(color_range()),None)?};
        r.views.push(view);images.push(im);views.push(view);
    }
    let mut samplers=Vec::new();
    for index in 0..sampler_count{
        let mode=if index==0{vk::SamplerAddressMode::CLAMP_TO_EDGE}else{vk::SamplerAddressMode::CLAMP_TO_BORDER};
        let border=if index==1{vk::BorderColor::FLOAT_OPAQUE_WHITE}else{vk::BorderColor::FLOAT_OPAQUE_BLACK};
        let sampler=unsafe{d.create_sampler(&vk::SamplerCreateInfo::default().mag_filter(vk::Filter::NEAREST)
            .min_filter(vk::Filter::NEAREST).mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(mode).address_mode_v(mode).address_mode_w(mode).border_color(border).max_lod(0.0),None)?};
        r.samplers.push(sampler);samplers.push(sampler);
    }
    let bindings=[
        vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).descriptor_count(3).stage_flags(vk::ShaderStageFlags::COMPUTE),
        vk::DescriptorSetLayoutBinding::default().binding(1).descriptor_type(vk::DescriptorType::SAMPLER).descriptor_count(sampler_count).stage_flags(vk::ShaderStageFlags::COMPUTE),
        vk::DescriptorSetLayoutBinding::default().binding(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE),
    ];
    let layout=unsafe{d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),None)?};
    r.set_layouts.push(layout);
    let sizes=[
        vk::DescriptorPoolSize::default().ty(vk::DescriptorType::SAMPLED_IMAGE).descriptor_count(3),
        vk::DescriptorPoolSize::default().ty(vk::DescriptorType::SAMPLER).descriptor_count(sampler_count),
        vk::DescriptorPoolSize::default().ty(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1),
    ];
    r.descriptor_pool=unsafe{d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),None)?};
    let ls=[layout];
    let set=unsafe{d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(r.descriptor_pool).set_layouts(&ls))?}[0];
    let ii:Vec<_>=views.iter().map(|&v|vk::DescriptorImageInfo::default().image_view(v).image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)).collect();
    let si:Vec<_>=samplers.iter().map(|&s|vk::DescriptorImageInfo::default().sampler(s)).collect();
    let bi=[vk::DescriptorBufferInfo::default().buffer(table.handle).offset(0).range(table_size)];
    let writes=[
        vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&ii),
        vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&si),
        vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&bi),
    ];
    unsafe{d.update_descriptor_sets(&writes,&[]);}
    Ok((layout,set,images))
}
fn clear_sampled_image(d:&Device,cb:vk::CommandBuffer,im:vk::Image,value:f32){
    let range=color_range();
    let to_clear=[vk::ImageMemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::NONE)
        .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER).dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
        .old_layout(vk::ImageLayout::UNDEFINED).new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(im).subresource_range(range)];
    let to_read=[vk::ImageMemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
        .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE).dst_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
        .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
        .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL).new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(im).subresource_range(range)];
    unsafe{
        d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&to_clear));
        d.cmd_clear_color_image(cb,im,vk::ImageLayout::TRANSFER_DST_OPTIMAL,&vk::ClearColorValue{float32:[value,0.0,0.0,1.0]},&[range]);
        d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&to_read));
    }
}

// GFX10 S# CLAMP_BORDER=6, point filters, max LOD zero, border type 2/1/0.
// Third key is not registered, exercising the fallback sampler.
fn sampler_words()->[[u32;4];3]{
    let border=6|(6<<3)|(6<<6);
    [[border,0,0,2<<30],[border,0,0,1<<30],[border,0,0,0]]
}

// V04 uses only the independently qualified binary-origin compute fixtures.
// Production arbitrary shader/pipeline objects require a reflected ABI.
fn make_translated_compute(r:&mut Resources<'_>,instance:&Instance,physical:vk::PhysicalDevice,
    dir:&Path,wave:u32,layout:vk::PipelineLayout)->Result<vk::Pipeline>{
    if !matches!(wave,32|64){return Err("unsupported translated fixture wave".into());}
    let mut subgroup=vk::PhysicalDeviceSubgroupProperties::default();
    let mut float=vk::PhysicalDeviceFloatControlsProperties::default();
    let props={
        let mut p=vk::PhysicalDeviceProperties2::default().push_next(&mut subgroup).push_next(&mut float);
        unsafe{instance.get_physical_device_properties2(physical,&mut p);}
        p.properties
    };
    if props.limits.max_compute_work_group_invocations<wave || props.limits.max_compute_work_group_size[0]<wave{
        return Err("translated dispatch exceeds workgroup limit".into());
    }
    if wave==32 && (subgroup.subgroup_size!=32 || !subgroup.supported_stages.contains(vk::ShaderStageFlags::COMPUTE)){
        return Err("native wave32 subgroup unavailable".into());
    }
    let words=read_words(&dir.join(format!("cs_wave{wave}.spv")))?;
    if translated_float_modes(&words)?!=[(4459,16),(4461,32)] ||
        float.shader_signed_zero_inf_nan_preserve_float32!=vk::TRUE || float.shader_denorm_preserve_float16!=vk::TRUE{
        return Err("V04 translated shader full floating-point profile unavailable".into());
    }
    let module=r.shader(&words)?;
    let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
    let info=[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)];
    let result=unsafe{r.d.create_compute_pipelines(r.cache,&info,None)};
    r.save_pipeline(result)
}

// V05A: actual vertex/index/indirect buffers, dynamic scissor, depth attachment
// and blend-state pipeline variants. Deliberately a bounded independent fixture.
fn depth_range()->vk::ImageSubresourceRange{
    vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::DEPTH).level_count(1).layer_count(1)
}
fn make_depth(r:&mut Resources<'_>,width:u32,height:u32)->Result<(vk::Image,vk::ImageView)>{
    let d=r.d;let format=vk::Format::D32_SFLOAT;
    let info=vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D).format(format)
        .extent(vk::Extent3D{width,height,depth:1}).mip_levels(1).array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1).tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT).sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let im=unsafe{d.create_image(&info,None)?};r.images.push(im);
    let req=unsafe{d.get_image_memory_requirements(im)};
    let ty=r.memory_type(req,vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
    let memory=r.allocate(req.size,ty,Some(vk::MemoryDedicatedAllocateInfo::default().image(im)),false)?;
    unsafe{d.bind_image_memory(im,memory,0)?;}
    let view=unsafe{d.create_image_view(&vk::ImageViewCreateInfo::default().image(im).view_type(vk::ImageViewType::TYPE_2D)
        .format(format).subresource_range(depth_range()),None)?};
    r.views.push(view);Ok((im,view))
}
fn make_indexed_graphics(r:&mut Resources<'_>,layout:vk::PipelineLayout,dir:&Path,additive:bool)->Result<vk::Pipeline>{
    let vs=r.shader(&read_words(&dir.join("indexed.vert.spv"))?)?;
    let fs=r.shader(&read_words(&dir.join("solid.frag.spv"))?)?;
    let stages=[
        vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vs).name(c"main"),
        vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(fs).name(c"main"),
    ];
    let bindings=[vk::VertexInputBindingDescription::default().binding(0).stride(8).input_rate(vk::VertexInputRate::VERTEX)];
    let attributes=[vk::VertexInputAttributeDescription::default().location(0).binding(0).format(vk::Format::R32G32_SFLOAT).offset(0)];
    let vertex=vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(&bindings).vertex_attribute_descriptions(&attributes);
    let assembly=vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport=vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
    let raster=vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE).front_face(vk::FrontFace::COUNTER_CLOCKWISE).line_width(1.0);
    let samples=vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let depth=vk::PipelineDepthStencilStateCreateInfo::default().depth_test_enable(true).depth_write_enable(true)
        .depth_compare_op(vk::CompareOp::LESS);
    let attachment=[vk::PipelineColorBlendAttachmentState::default().blend_enable(additive)
        .src_color_blend_factor(vk::BlendFactor::ONE).dst_color_blend_factor(vk::BlendFactor::ONE).color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE).dst_alpha_blend_factor(vk::BlendFactor::ZERO).alpha_blend_op(vk::BlendOp::ADD)
        .color_write_mask(vk::ColorComponentFlags::R|vk::ColorComponentFlags::G|vk::ColorComponentFlags::B|vk::ColorComponentFlags::A)];
    let blend=vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachment);
    let dynamics=[vk::DynamicState::VIEWPORT,vk::DynamicState::SCISSOR];
    let dynamic=vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamics);
    let formats=[FORMAT];
    let mut rendering=vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats).depth_attachment_format(vk::Format::D32_SFLOAT);
    let info=[vk::GraphicsPipelineCreateInfo::default().stages(&stages).vertex_input_state(&vertex)
        .input_assembly_state(&assembly).viewport_state(&viewport).rasterization_state(&raster)
        .multisample_state(&samples).depth_stencil_state(&depth).color_blend_state(&blend).dynamic_state(&dynamic)
        .layout(layout).push_next(&mut rendering)];
    let result=unsafe{r.d.create_graphics_pipelines(r.cache,&info,None)};
    r.save_pipeline(result)
}
fn draw_indexed_fixture(r:&mut Resources<'_>,cb:vk::CommandBuffer,opaque:vk::Pipeline,blend:vk::Pipeline,
    layout:vk::PipelineLayout,output:vk::Buffer,span:Span,width:u32,height:u32)->Result<()>{
    let (color,cv)=r.color_image(width,height)?;
    let (depth,dv)=make_depth(r,width,height)?;
    // Vertex bytes 0..24, three uint32 indices 24..36, one 20-byte indirect
    // command 36..56. Nontrivial indices address the actual vertex input.
    let geo=r.staging_usage(56,vk::BufferUsageFlags::VERTEX_BUFFER|vk::BufferUsageFlags::INDEX_BUFFER|vk::BufferUsageFlags::INDIRECT_BUFFER)?;
    let mut data=Vec::new();
    for x in [-1.0f32,-1.0,3.0,-1.0,-1.0,3.0]{data.extend(x.to_ne_bytes());}
    for x in [2u32,0,1,3,1,0,0,0]{data.extend(x.to_ne_bytes());}
    let d=r.d;
    unsafe{
        let ptr=d.map_memory(geo.memory,0,56,vk::MemoryMapFlags::empty())?;
        std::ptr::copy_nonoverlapping(data.as_ptr(),ptr.cast::<u8>(),56);
        d.unmap_memory(geo.memory);
    }
    global_barrier(d,cb);
    let transition=[
        vk::ImageMemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::NONE)
            .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT).dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED).new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED).image(color).subresource_range(color_range()),
        vk::ImageMemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::NONE)
            .dst_stage_mask(vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS|vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS)
            .dst_access_mask(vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_READ|vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED).new_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED).image(depth).subresource_range(depth_range()),
    ];
    let full=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}};
    let left=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width:width/2,height}};
    let color_info=[vk::RenderingAttachmentInfo::default().image_view(cv).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::CLEAR).store_op(vk::AttachmentStoreOp::STORE)
        .clear_value(vk::ClearValue{color:vk::ClearColorValue{float32:[0.0,0.0,0.0,1.0]}})];
    let depth_info=vk::RenderingAttachmentInfo::default().image_view(dv).image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::CLEAR).store_op(vk::AttachmentStoreOp::DONT_CARE)
        .clear_value(vk::ClearValue{depth_stencil:vk::ClearDepthStencilValue{depth:1.0,stencil:0}});
    let info=vk::RenderingInfo::default().render_area(full).layer_count(1).color_attachments(&color_info).depth_attachment(&depth_info);
    let vp=[vk::Viewport{x:0.0,y:0.0,width:width as f32,height:height as f32,min_depth:0.0,max_depth:1.0}];
    let stages=vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT;
    let push=|rgba:[f32;4],z:f32|->Vec<u8>{rgba.into_iter().chain([z]).flat_map(f32::to_ne_bytes).collect()};
    unsafe{
        d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&transition));
        d.cmd_begin_rendering(cb,&info);
        d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,opaque);
        d.cmd_set_viewport(cb,0,&vp);d.cmd_set_scissor(cb,0,&[full]);
        d.cmd_bind_vertex_buffers(cb,0,&[geo.handle],&[0]);
        d.cmd_bind_index_buffer(cb,geo.handle,24,vk::IndexType::UINT32);
        d.cmd_push_constants(cb,layout,stages,0,&push([0.0,0.0,1.0,1.0],0.5));
        d.cmd_draw_indexed(cb,3,1,0,0,0);
        // Red lies behind blue and must fail depth testing.
        d.cmd_push_constants(cb,layout,stages,0,&push([1.0,0.0,0.0,1.0],0.75));
        d.cmd_draw_indexed_indirect(cb,geo.handle,36,1,20);
        // Green lies in front but only in the left half, additive cyan.
        d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,blend);
        d.cmd_set_scissor(cb,0,&[left]);
        d.cmd_push_constants(cb,layout,stages,0,&push([0.0,1.0,0.0,1.0],0.25));
        d.cmd_draw_indexed_indirect(cb,geo.handle,36,1,20);
        d.cmd_end_rendering(cb);
        let copy_barrier=[vk::ImageMemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
            .src_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE).dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_READ).old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED).image(color).subresource_range(color_range())];
        d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&copy_barrier));
        let copy=[vk::BufferImageCopy::default().buffer_offset(span.offset)
            .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1))
            .image_extent(vk::Extent3D{width,height,depth:1})];
        d.cmd_copy_image_to_buffer(cb,color,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,output,&copy);
    }
    println!("V05_RASTER recorded indexed=1 indirect=2 depth=1 blend=1 scissor=1 width={width} height={height}");
    Ok(())
}

// V05B persistent for the lifetime of a replay, across all queue batches.
// Subresource layout state is checked before submission by runtime::decode.
fn sub_range(s:Subresource)->vk::ImageSubresourceRange{
    color_range().base_mip_level(s.mip).base_array_layer(s.layer)
}
fn sub_layers(s:Subresource)->vk::ImageSubresourceLayers{
    vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(s.mip).base_array_layer(s.layer).layer_count(1)
}
fn make_persistent_images(r:&mut Resources<'_>,instance:&Instance,physical:vk::PhysicalDevice,
    descs:&BTreeMap<u32,ImageDesc>,sampled:&BTreeSet<u32>)->Result<BTreeMap<u32,vk::Image>>{
    let mut out=BTreeMap::new();
    if descs.is_empty(){return Ok(out);}
    let limits=unsafe{instance.get_physical_device_properties(physical)}.limits;
    for (&id,desc) in descs{
        let format=image_format(desc.format);
        let mut usage=vk::ImageUsageFlags::TRANSFER_SRC|vk::ImageUsageFlags::TRANSFER_DST;
        if desc.format==Format::Rgba8{usage|=vk::ImageUsageFlags::COLOR_ATTACHMENT;}
        if desc.format==Format::Depth32{usage|=vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;}
        if sampled.contains(&id){usage|=vk::ImageUsageFlags::SAMPLED;}
        let caps=unsafe{instance.get_physical_device_image_format_properties(physical,format,vk::ImageType::TYPE_2D,
            vk::ImageTiling::OPTIMAL,usage,vk::ImageCreateFlags::empty())?};
        if desc.width>caps.max_extent.width || desc.height>caps.max_extent.height || desc.mips>caps.max_mip_levels ||
            desc.layers>caps.max_array_layers || !caps.sample_counts.contains(vk::SampleCountFlags::TYPE_1) ||
            desc.width>limits.max_framebuffer_width || desc.height>limits.max_framebuffer_height ||
            desc.width>limits.max_viewport_dimensions[0] || desc.height>limits.max_viewport_dimensions[1]{
            return Err("persistent image exceeds device limits".into());
        }
        let info=vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D).format(format)
            .extent(vk::Extent3D{width:desc.width,height:desc.height,depth:1}).mip_levels(desc.mips).array_layers(desc.layers)
            .samples(vk::SampleCountFlags::TYPE_1).tiling(vk::ImageTiling::OPTIMAL).usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE).initial_layout(vk::ImageLayout::UNDEFINED);
        let image=unsafe{r.d.create_image(&info,None)?};r.images.push(image);
        let req=unsafe{r.d.get_image_memory_requirements(image)};
        let ty=r.memory_type(req,vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
        let mem=r.allocate(req.size,ty,Some(vk::MemoryDedicatedAllocateInfo::default().image(image)),false)?;
        unsafe{r.d.bind_image_memory(image,mem,0)?;}
        out.insert(id,image);
    }
    Ok(out)
}
fn state_vk(s:State)->(vk::ImageLayout,vk::PipelineStageFlags2,vk::AccessFlags2){
    match s{
        State::Undefined=>(vk::ImageLayout::UNDEFINED,vk::PipelineStageFlags2::NONE,vk::AccessFlags2::NONE),
        State::TransferDst=>(vk::ImageLayout::TRANSFER_DST_OPTIMAL,vk::PipelineStageFlags2::ALL_TRANSFER,vk::AccessFlags2::TRANSFER_WRITE),
        State::TransferSrc=>(vk::ImageLayout::TRANSFER_SRC_OPTIMAL,vk::PipelineStageFlags2::ALL_TRANSFER,vk::AccessFlags2::TRANSFER_READ),
        State::Sampled=>(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,vk::PipelineStageFlags2::FRAGMENT_SHADER,vk::AccessFlags2::SHADER_SAMPLED_READ),
        State::Depth=>(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS|vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS,
            vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_READ|vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE),
        State::Color=>(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
            vk::AccessFlags2::COLOR_ATTACHMENT_READ|vk::AccessFlags2::COLOR_ATTACHMENT_WRITE),
    }
}
fn transition_subresource(d:&Device,cb:vk::CommandBuffer,im:vk::Image,sub:Subresource,before:State,after:State){
    transition_image(d,cb,im,sub,before,after,Format::Rgba8);
}
fn image_aspect(format:Format)->vk::ImageAspectFlags{
    if format==Format::Depth32{vk::ImageAspectFlags::DEPTH}else{vk::ImageAspectFlags::COLOR}
}
fn transition_image(d:&Device,cb:vk::CommandBuffer,im:vk::Image,sub:Subresource,before:State,after:State,format:Format){
    let (old,src_stage,src_access)=state_vk(before);let (new,dst_stage,dst_access)=state_vk(after);
    let barriers=[vk::ImageMemoryBarrier2::default().old_layout(old).new_layout(new)
        .src_stage_mask(src_stage).src_access_mask(src_access).dst_stage_mask(dst_stage).dst_access_mask(dst_access)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(im).subresource_range(sub_range(sub).aspect_mask(image_aspect(format)))];
    unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barriers));}
}
fn image_format(format:Format)->vk::Format{match format{Format::Rgba8=>FORMAT,Format::Bgra8=>vk::Format::B8G8R8A8_UNORM,Format::Bc1=>vk::Format::BC1_RGBA_UNORM_BLOCK,Format::Bc3=>vk::Format::BC3_UNORM_BLOCK,Format::Depth32=>vk::Format::D32_SFLOAT,Format::R8=>vk::Format::R8_UNORM}}
fn image_region(desc:ImageDesc,sub:Subresource,offset:u64,pitch:u32)->Result<vk::BufferImageCopy>{
    let (width,height)=desc.extent(sub.mip)?;
    let (block,bytes)=desc.format.block();
    let (row,_,_)=desc.transfer(sub.mip,pitch)?;
    Ok(vk::BufferImageCopy::default().buffer_offset(offset).buffer_row_length(if pitch==row{0}else{pitch/bytes*block}).image_subresource(sub_layers(sub).aspect_mask(image_aspect(desc.format))).image_extent(vk::Extent3D{width,height,depth:1}))
}
fn draw_persistent(r:&mut Resources<'_>,cb:vk::CommandBuffer,image:vk::Image,sub:Subresource,
    pipeline:vk::Pipeline,layout:vk::PipelineLayout,width:u32,height:u32,rgba:u32,left:bool)->Result<()>{
    let d=r.d;
    let view=unsafe{d.create_image_view(&vk::ImageViewCreateInfo::default().image(image)
        .view_type(vk::ImageViewType::TYPE_2D).format(FORMAT).subresource_range(sub_range(sub)),None)?};
    r.views.push(view);
    draw_color_view(d,cb,view,pipeline,layout,width,height,rgba,DrawRect{x:0,y:0,width:if left{width/2}else{width},height});
    Ok(())
}
fn draw_color_view(d:&Device,cb:vk::CommandBuffer,view:vk::ImageView,pipeline:vk::Pipeline,
    layout:vk::PipelineLayout,width:u32,height:u32,rgba:u32,clip:DrawRect){
    let mut color=[0u8;16];
    for (i,x) in rgba.to_le_bytes().into_iter().enumerate(){
        color[i*4..i*4+4].copy_from_slice(&(x as f32/255.0).to_ne_bytes());
    }
    draw_push_view(d,cb,view,pipeline,layout,width,height,clip,vk::ShaderStageFlags::FRAGMENT,&color,None,None);
}
pub(crate) fn draw_push_view(d:&Device,cb:vk::CommandBuffer,view:vk::ImageView,pipeline:vk::Pipeline,
    layout:vk::PipelineLayout,width:u32,height:u32,clip:DrawRect,stages:vk::ShaderStageFlags,push:&[u8],vertex:Option<(vk::Buffer,u64)>,mesh:Option<&ash::ext::mesh_shader::Device>){
    draw_push_depth_view(d,cb,view,pipeline,layout,width,height,clip,stages,push,vertex,mesh,None);
}
// Only the persistent recorder may reuse state across adjacent draws in
// one command buffer. Rendering scopes and synchronization stay independent.
pub(crate) fn draw_persistent_view(d:&Device,cb:vk::CommandBuffer,view:vk::ImageView,pipeline:vk::Pipeline,
    layout:vk::PipelineLayout,width:u32,height:u32,clip:DrawRect,push:&[u8],
    reuse_pipeline:bool,reuse_viewport:bool,reuse_scissor:bool,reuse_push:bool){
    let area=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}};
    let scissor=vk::Rect2D{offset:vk::Offset2D{x:clip.x as i32,y:clip.y as i32},
        extent:vk::Extent2D{width:clip.width,height:clip.height}};
    let viewport=[vk::Viewport{x:0.,y:0.,width:width as f32,height:height as f32,min_depth:0.,max_depth:1.}];
    let attachments=[vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE)];
    unsafe{
        d.cmd_begin_rendering(cb,&vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&attachments));
        if !reuse_pipeline{d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,pipeline);}
        if !reuse_viewport{d.cmd_set_viewport(cb,0,&viewport);}
        if !reuse_scissor{d.cmd_set_scissor(cb,0,&[scissor]);}
        if !reuse_push{d.cmd_push_constants(cb,layout,vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT,0,push);}
        d.cmd_draw(cb,3,1,0,0);
        d.cmd_end_rendering(cb);
    }
}
fn draw_push_depth_view(d:&Device,cb:vk::CommandBuffer,view:vk::ImageView,pipeline:vk::Pipeline,
    layout:vk::PipelineLayout,width:u32,height:u32,clip:DrawRect,stages:vk::ShaderStageFlags,push:&[u8],
    vertex:Option<(vk::Buffer,u64)>,mesh:Option<&ash::ext::mesh_shader::Device>,depth:Option<vk::ImageView>){
    let rect=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}};
    let scissor=vk::Rect2D{offset:vk::Offset2D{x:clip.x as i32,y:clip.y as i32},
        extent:vk::Extent2D{width:clip.width,height:clip.height}};
    let vp=[vk::Viewport{x:0.,y:0.,width:width as f32,height:height as f32,min_depth:0.,max_depth:1.}];
    let attachments=[vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE)];
    let depth_attachment=vk::RenderingAttachmentInfo::default().image_view(depth.unwrap_or(vk::ImageView::null()))
        .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL).load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE);
    let mut info=vk::RenderingInfo::default().render_area(rect).layer_count(1).color_attachments(&attachments);
    if depth.is_some(){info=info.depth_attachment(&depth_attachment);}
    unsafe{
        d.cmd_begin_rendering(cb,&info);d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,pipeline);
        d.cmd_set_viewport(cb,0,&vp);d.cmd_set_scissor(cb,0,&[scissor]);
        if let Some((buffer,offset))=vertex{d.cmd_bind_vertex_buffers(cb,0,&[buffer],&[offset]);}
        d.cmd_push_constants(cb,layout,stages,0,push);
        if let Some(loader)=mesh{loader.cmd_draw_mesh_tasks(cb,1,1,1);}else{d.cmd_draw(cb,3,1,0,0);}
        d.cmd_end_rendering(cb);
    }
}

// V05C: reuse one immutable descriptor set per source subresource and
// one view per sampled-render destination. All survive timeline completion.
struct Sampling{
    layout:vk::PipelineLayout,pipeline:vk::Pipeline,
    sets:BTreeMap<Subresource,vk::DescriptorSet>,targets:BTreeMap<Subresource,vk::ImageView>,
}
fn persistent_view(r:&mut Resources<'_>,image:vk::Image,sub:Subresource,format:Format)->Result<vk::ImageView>{
    let view=unsafe{r.d.create_image_view(&vk::ImageViewCreateInfo::default().image(image)
        .view_type(vk::ImageViewType::TYPE_2D).format(image_format(format)).subresource_range(sub_range(sub).aspect_mask(image_aspect(format))),None)?};
    r.views.push(view);Ok(view)
}
impl Sampling{
    fn new(r:&mut Resources<'_>,dir:&Path,images:&BTreeMap<u32,vk::Image>,descs:&BTreeMap<u32,ImageDesc>,sources:&BTreeSet<Subresource>)->Result<Self>{
        let d=r.d;let count=sources.len() as u32;
        let binding=[vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        let set_layout=unsafe{d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&binding),None)?};
        r.set_layouts.push(set_layout);
        let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::FRAGMENT).offset(0).size(8)];
        let layout=r.layout(&[set_layout],&push)?;
        let pipeline=make_graphics_fragment(r,layout,dir,"sample.frag.spv")?;
        let sampler=unsafe{d.create_sampler(&vk::SamplerCreateInfo::default().mag_filter(vk::Filter::NEAREST)
            .min_filter(vk::Filter::NEAREST).mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE).address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE).max_lod(0.0),None)?};
        r.samplers.push(sampler);
        let sizes=[vk::DescriptorPoolSize::default().ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).descriptor_count(count)];
        let pool=unsafe{d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(count).pool_sizes(&sizes),None)?};
        r.extra_pools.push(pool);
        let mut sets=BTreeMap::new();
        for &sub in sources{
            let view=persistent_view(r,images[&sub.id],sub,descs[&sub.id].format)?;
            let layouts=[set_layout];
            let set=unsafe{d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts))?}[0];
            let info=[vk::DescriptorImageInfo::default().sampler(sampler).image_view(view).image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let writes=[vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&info)];
            unsafe{d.update_descriptor_sets(&writes,&[]);}
            sets.insert(sub,set);
        }
        Ok(Self{layout,pipeline,sets,targets:BTreeMap::new()})
    }
    fn draw(&mut self,r:&mut Resources<'_>,cb:vk::CommandBuffer,image:vk::Image,src:Subresource,dst:Subresource,width:u32,height:u32)->Result<()>{
        let view=if let Some(&v)=self.targets.get(&dst){v}else{
            let v=persistent_view(r,image,dst,Format::Rgba8)?;self.targets.insert(dst,v);v
        };
        let rect=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}};
        let viewport=[vk::Viewport{x:0.,y:0.,width:width as f32,height:height as f32,min_depth:0.,max_depth:1.}];
        let attachments=[vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE)];
        let info=vk::RenderingInfo::default().render_area(rect).layer_count(1).color_attachments(&attachments);
        let push:Vec<u8>=[width,height].into_iter().flat_map(u32::to_ne_bytes).collect();
        unsafe{
            let d=r.d;d.cmd_begin_rendering(cb,&info);d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,self.pipeline);
            d.cmd_set_viewport(cb,0,&viewport);d.cmd_set_scissor(cb,0,&[rect]);
            d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::GRAPHICS,self.layout,0,&[self.sets[&src]],&[]);
            d.cmd_push_constants(cb,self.layout,vk::ShaderStageFlags::FRAGMENT,0,&push);d.cmd_draw(cb,3,1,0,0);
            d.cmd_end_rendering(cb);
        }
        Ok(())
    }
}

// Strictly bounded fixture shader capabilities; reject subgroup operations,
// storage, arbitrary descriptors and other unnegotiated SPIR-V features.
fn check_graphics_fixture(instance:&Instance,physical:vk::PhysicalDevice,vs:&[u32],fs:&[u32],smooth:bool,fetch:bool,bindless:bool,mesh:bool)->Result<()>{
    let mut float=vk::PhysicalDeviceFloatControlsProperties::default();
    let props={let mut p=vk::PhysicalDeviceProperties2::default().push_next(&mut float);
        unsafe{instance.get_physical_device_properties2(physical,&mut p)};p.properties};
    if props.limits.max_push_constants_size<128{return Err("graphics push constant limit".into());}
    let software=props.device_type==vk::PhysicalDeviceType::CPU;
    if bindless{
        let mut subgroup=vk::PhysicalDeviceSubgroupProperties::default();
        let mut p=vk::PhysicalDeviceProperties2::default().push_next(&mut subgroup);
        unsafe{instance.get_physical_device_properties2(physical,&mut p);}
        let operations=vk::SubgroupFeatureFlags::BASIC|vk::SubgroupFeatureFlags::BALLOT|vk::SubgroupFeatureFlags::SHUFFLE;
        if !subgroup.supported_stages.contains(vk::ShaderStageFlags::FRAGMENT) || !subgroup.supported_operations.contains(operations) ||
            (!software && subgroup.subgroup_size!=32){return Err("bindless fragment subgroup contract unsupported".into());}
        // Software uses subgroup-uniform descriptor operands in this fixture only.
        println!("V05_BINDLESS_SUBGROUP size={} software={software}",subgroup.subgroup_size);
    }
    for (words,model) in [(vs,if mesh{5365u32}else{0u32}),(fs,4u32)]{
        let modes=translated_float_modes(words)?;
        if software{
            if !modes.is_empty(){return Err("software requires separate endpoint graphics profile".into());}
        }else if modes!=[(4459,16),(4461,32)] || float.shader_signed_zero_inf_nan_preserve_float32!=vk::TRUE ||
            float.shader_denorm_preserve_float16!=vk::TRUE{return Err("strict graphics floating-point profile unsupported".into());}
        let mut i=5;let mut entries=0;let mut bindings=BTreeMap::new();let mut sets=BTreeMap::new();
        while i<words.len(){
            let n=(words[i]>>16) as usize;let op=words[i]&65535;
            if op==17{
                if n!=2 || !(matches!(words[i+1],1|4427|4464|4466) ||
                    (bindless && model==4 && matches!(words[i+1],29|61|64|65|5302)) || (mesh && model==5365 && words[i+1]==5283)){
                    return Err(format!("unsupported translated graphics capability model={model} operand={:?}",words.get(i+1)).into());
                }
            }
            if op==15{
                if n<4 || words[i+1]!=model{return Err("wrong translated graphics execution model".into());}
                entries+=1;
            }
            if op==71 && n>=3 && matches!(words[i+2],33|34){
                if !bindless || model!=4 || n!=4{return Err("translated graphics descriptors unsupported".into());}
                let map=if words[i+2]==33{&mut bindings}else{&mut sets};
                if map.insert(words[i+1],words[i+3]).is_some(){return Err("duplicate graphics descriptor decoration".into());}
            }
            i+=n;
        }
        if entries!=1{return Err("expected one graphics entry point".into());}
        if bindless && model==4 && (bindings.values().copied().collect::<BTreeSet<_>>()!=BTreeSet::from([0,1,2]) ||
            bindings.keys().ne(sets.keys()) || sets.values().any(|&s|s!=0)){
            return Err("translated graphics descriptor ABI mismatch".into());
        }
    }
    let (vin,vout,_)=graphics_locations(vs)?;
    let (fin,fout,flat)=graphics_locations(fs)?;
    if (if fetch{vin!=BTreeSet::from([0])}else{!vin.is_empty()}) || vout!=fin || !matches!(vout.len(),0|1) ||
        vout.iter().any(|&v|v!=0) || fout!=BTreeSet::from([0]) ||
        (if smooth{fin!=BTreeSet::from([0]) || !flat.is_empty()}else{flat!=fin}){
        return Err("translated graphics location mismatch".into());
    }
    println!("V05_GRAPHICS_LINK locations={} flat={}",fin.len(),flat.len());
    Ok(())
}
// SPIR-V reflection for the narrow vec4<f32> location contract. Builtins
// are intentionally excluded. Full arbitrary interfaces remain unsupported.
fn graphics_locations(words:&[u32])->Result<(BTreeSet<u32>,BTreeSet<u32>,BTreeSet<u32>)>{
    let mut loc=BTreeMap::new();let mut flats=BTreeSet::new();
    let mut vars=BTreeMap::new();let mut pointers=BTreeMap::new();
    let mut vectors=BTreeMap::new();let mut floats=BTreeSet::new();
    let mut i=5;
    while i<words.len(){
        let n=(words[i]>>16) as usize;let op=words[i]&65535;
        if n==0 || n>words.len()-i{return Err("invalid graphics instruction".into());}
        let a=&words[i..i+n];
        match op{
            71 if n==4 && a[2]==30=>{if loc.insert(a[1],a[3]).is_some(){return Err("duplicate graphics location".into());}},
            71 if n==3 && a[2]==14=>{flats.insert(a[1]);},
            59 if n>=4=>{vars.insert(a[2],(a[1],a[3]));},
            32 if n==4=>{pointers.insert(a[1],(a[2],a[3]));},
            23 if n==4=>{vectors.insert(a[1],(a[2],a[3]));},
            22 if n==3 && a[2]==32=>{floats.insert(a[1]);},
            _=>{},
        }
        i+=n;
    }
    let mut input=BTreeSet::new();let mut output=BTreeSet::new();let mut flat=BTreeSet::new();
    for (id,location) in loc{
        let &(ptr,storage)=vars.get(&id).ok_or("location variable missing")?;
        let &(class,ty)=pointers.get(&ptr).ok_or("location pointer missing")?;
        let &(component,count)=vectors.get(&ty).ok_or("location must be vec4")?;
        if class!=storage || count!=4 || !floats.contains(&component){return Err("location type mismatch".into());}
        let inserted=match storage{
            1=>{if flats.contains(&id){flat.insert(location);}input.insert(location)},
            3=>output.insert(location),
            _=>return Err("unsupported location storage".into()),
        };
        if !inserted{return Err("duplicate stage location".into());}
    }
    Ok((input,output,flat))
}

// V05E5: one immutable source set per view. This avoids binding unrelated
// images whose layout may be changing in another batch. Synthetic T#/S# keys
// use the reviewed table format, not a general guest descriptor decoder.
fn graphics_image_key(miss:bool)->[u32;8]{[if miss{0x30}else{0x10},56<<20,0,0,0,0,0,0]}
struct GraphicsBindless{
    fallback:vk::Image,layout:vk::PipelineLayout,pipeline:vk::Pipeline,
    sets:BTreeMap<Subresource,vk::DescriptorSet>,targets:BTreeMap<Subresource,vk::ImageView>,
}
impl GraphicsBindless{
    fn new(r:&mut Resources<'_>,instance:&Instance,physical:vk::PhysicalDevice,dir:&Path,
        images:&BTreeMap<u32,vk::Image>,sources:&BTreeSet<Subresource>)->Result<Self>{
        let d=r.d;let limits=unsafe{instance.get_physical_device_properties(physical)}.limits;
        let count=sources.len() as u32;
        let snapshot=wormhole_vulkan::descriptor::Snapshot::build_bindless(&[(graphics_image_key(false),1)],2,
            &[(sampler_words()[0],1)],2,16)?;
        let bytes=snapshot.bytes();
        if limits.max_per_stage_descriptor_sampled_images<2 || limits.max_descriptor_set_sampled_images<2 ||
            limits.max_per_stage_descriptor_samplers<2 || limits.max_descriptor_set_samplers<2 ||
            limits.max_per_stage_descriptor_storage_buffers<1 || limits.max_descriptor_set_storage_buffers<1 ||
            limits.max_per_stage_resources<5 || bytes.len() as u64>limits.max_storage_buffer_range as u64{
            return Err("graphics descriptor limits unsupported".into());
        }
        let table=r.staging_usage(bytes.len() as u64,vk::BufferUsageFlags::STORAGE_BUFFER)?;
        unsafe{
            let ptr=d.map_memory(table.memory,0,bytes.len() as u64,vk::MemoryMapFlags::empty())?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(),ptr.cast::<u8>(),bytes.len());d.unmap_memory(table.memory);
        }
        let fallback=make_persistent_images(r,instance,physical,&BTreeMap::from([(0,ImageDesc::new(1,1,1,1)?)]),&BTreeSet::from([0]))?[&0];
        let fallback_view=persistent_view(r,fallback,Subresource{id:0,mip:0,layer:0},Format::Rgba8)?;
        let mut samplers=Vec::new();
        for mode in [vk::SamplerAddressMode::CLAMP_TO_EDGE,vk::SamplerAddressMode::CLAMP_TO_BORDER]{
            let sampler=unsafe{d.create_sampler(&vk::SamplerCreateInfo::default().mag_filter(vk::Filter::NEAREST)
                .min_filter(vk::Filter::NEAREST).mipmap_mode(vk::SamplerMipmapMode::NEAREST)
                .address_mode_u(mode).address_mode_v(mode).address_mode_w(mode)
                .border_color(vk::BorderColor::FLOAT_OPAQUE_WHITE).max_lod(0.),None)?};
            r.samplers.push(sampler);samplers.push(sampler);
        }
        let bindings=[
            vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).descriptor_count(2).stage_flags(vk::ShaderStageFlags::FRAGMENT),
            vk::DescriptorSetLayoutBinding::default().binding(1).descriptor_type(vk::DescriptorType::SAMPLER).descriptor_count(2).stage_flags(vk::ShaderStageFlags::FRAGMENT),
            vk::DescriptorSetLayoutBinding::default().binding(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT),
        ];
        let set_layout=unsafe{d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),None)?};
        r.set_layouts.push(set_layout);
        let sizes=[
            vk::DescriptorPoolSize::default().ty(vk::DescriptorType::SAMPLED_IMAGE).descriptor_count(count*2),
            vk::DescriptorPoolSize::default().ty(vk::DescriptorType::SAMPLER).descriptor_count(count*2),
            vk::DescriptorPoolSize::default().ty(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(count),
        ];
        let pool=unsafe{d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(count).pool_sizes(&sizes),None)?};
        r.extra_pools.push(pool);let mut sets=BTreeMap::new();
        for &sub in sources{
            let view=persistent_view(r,images[&sub.id],sub,Format::Rgba8)?;
            let set=unsafe{d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&[set_layout]))?}[0];
            let ii=[fallback_view,view].map(|v|vk::DescriptorImageInfo::default().image_view(v).image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL));
            let si:Vec<_>=samplers.iter().map(|&s|vk::DescriptorImageInfo::default().sampler(s)).collect();
            let bi=[vk::DescriptorBufferInfo::default().buffer(table.handle).range(bytes.len() as u64)];
            let writes=[
                vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&ii),
                vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&si),
                vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&bi)];
            unsafe{d.update_descriptor_sets(&writes,&[]);}sets.insert(sub,set);
        }
        let vs=read_words(&dir.join("vs_bindless.spv"))?;let ps=read_words(&dir.join("ps_bindless.spv"))?;
        check_graphics_fixture(instance,physical,&vs,&ps,false,false,true,false)?;
        let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT).offset(0).size(128)];
        let layout=r.layout(&[set_layout],&push)?;
        let pipeline=make_graphics_modules(r,layout,&vs,&ps,15,false)?;
        Ok(Self{fallback,layout,pipeline,sets,targets:BTreeMap::new()})
    }
    fn initialize(&self,d:&Device,cb:vk::CommandBuffer){
        let s=Subresource{id:0,mip:0,layer:0};
        transition_subresource(d,cb,self.fallback,s,State::Undefined,State::TransferDst);
        unsafe{d.cmd_clear_color_image(cb,self.fallback,vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &vk::ClearColorValue{float32:[0.,0.,1.,1.]},&[sub_range(s)]);}
        transition_subresource(d,cb,self.fallback,s,State::TransferDst,State::Sampled);
    }
    fn draw(&mut self,r:&mut Resources<'_>,cb:vk::CommandBuffer,image:vk::Image,src:Subresource,dst:Subresource,width:u32,height:u32,mode:u32)->Result<()>{
        let view=if let Some(&v)=self.targets.get(&dst){v}else{
            let v=persistent_view(r,image,dst,Format::Rgba8)?;self.targets.insert(dst,v);v
        };
        let mut push=[0u32;32];
        push[4..12].copy_from_slice(&graphics_image_key(mode==2));
        push[12..16].copy_from_slice(&sampler_words()[if mode==1{0}else{2}]);
        let bytes:Vec<u8>=push.into_iter().flat_map(u32::to_ne_bytes).collect();
        unsafe{r.d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::GRAPHICS,self.layout,0,&[self.sets[&src]],&[]);}
        draw_push_view(r.d,cb,view,self.pipeline,self.layout,width,height,DrawRect{x:0,y:0,width,height},
            vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT,&bytes,None,None);
        Ok(())
    }
}

// Mesh execution is explicit opt-in via wire 33, not a silent fallback.
// The pinned fixture's local workgroup and output counts are checked
// against the module and device properties before pipeline creation.
fn check_mesh_limits(instance:&Instance,physical:vk::PhysicalDevice,words:&[u32])->Result<()>{
    let mut props=vk::PhysicalDeviceMeshShaderPropertiesEXT::default();
    let mut p=vk::PhysicalDeviceProperties2::default().push_next(&mut props);
    unsafe{instance.get_physical_device_properties2(physical,&mut p);}
    if props.max_mesh_work_group_invocations<64 || props.max_mesh_work_group_size[0]<64 ||
        props.max_mesh_work_group_count[0]<1 || props.max_mesh_work_group_total_count<1 ||
        props.max_mesh_output_vertices<3 || props.max_mesh_output_primitives<1 ||
        props.max_mesh_shared_memory_size<568 || props.max_mesh_output_memory_size<128{
        return Err("mesh fixture exceeds device limits".into());
    }
    translated_float_modes(words)?;
    let mut modes=BTreeMap::<u32,Vec<u32>>::new();let mut i=5;
    while i<words.len(){
        let n=(words[i]>>16) as usize;let op=words[i]&65535;
        if op==16 && n>=3 && matches!(words[i+2],17|26|5270|5298){
            if modes.insert(words[i+2],words[i+3..i+n].to_vec()).is_some(){return Err("duplicate mesh execution mode".into());}
        }
        i+=n;
    }
    if modes!=BTreeMap::from([(17,vec![64,1,1]),(26,vec![3]),(5270,vec![1]),(5298,vec![])]){
        return Err("mesh fixture execution modes mismatch".into());
    }
    // Reflect the two bounded uint workgroup allocations: 141 scheduler
    // words (4*(2*64+6+6+1)) and one mesh count word.
    let mut ints=BTreeSet::new();let mut constants=BTreeMap::new();let mut arrays=BTreeMap::new();
    let mut pointers=BTreeMap::new();let mut workgroup=Vec::new();let mut j=5;
    while j<words.len(){
        let n=(words[j]>>16) as usize;let op=words[j]&65535;let a=&words[j..j+n];
        match op{
            21 if n==4 && a[2]==32=>{ints.insert(a[1]);},
            43 if n==4=>{constants.insert(a[2],(a[1],a[3]));},
            28 if n==4=>{arrays.insert(a[1],(a[2],a[3]));},
            32 if n==4 && a[2]==4=>{pointers.insert(a[1],a[3]);},
            59 if n>=4 && a[3]==4=>{workgroup.push(a[1]);},
            _=>{},
        }
        j+=n;
    }
    let mut sizes=Vec::new();
    for ptr in workgroup{
        let ty=*pointers.get(&ptr).ok_or("mesh workgroup pointer missing")?;
        if ints.contains(&ty){sizes.push(4u32);}else{
            let &(elem,len)=arrays.get(&ty).ok_or("mesh workgroup array missing")?;
            let &(ct,count)=constants.get(&len).ok_or("mesh workgroup array length missing")?;
            if !ints.contains(&elem)||!ints.contains(&ct){return Err("mesh workgroup type mismatch".into());}
            sizes.push(count.checked_mul(4).ok_or("mesh workgroup size overflow")?);
        }
    }
    sizes.sort_unstable();
    if sizes!=[4,564]{return Err(format!("mesh workgroup allocation mismatch: {sizes:?}").into());}
    println!("V05_MESH_LIMITS local_size=64 output_vertices=3 output_primitives=1 shared_bytes=568 max_invocations={} max_vertices={} max_primitives={}",
        props.max_mesh_work_group_invocations,props.max_mesh_output_vertices,props.max_mesh_output_primitives);
    Ok(())
}

 // V05D6: transient multisample attachments with native stencil operations
 // and average resolve into a persistent single-sample color target.
fn msaa_attachment(r:&mut Resources<'_>,instance:&Instance,physical:vk::PhysicalDevice,width:u32,height:u32,
    format:vk::Format,usage:vk::ImageUsageFlags,aspect:vk::ImageAspectFlags)->Result<(vk::Image,vk::ImageView)>{
    let caps=unsafe{instance.get_physical_device_image_format_properties(physical,format,vk::ImageType::TYPE_2D,
        vk::ImageTiling::OPTIMAL,usage,vk::ImageCreateFlags::empty())?};
    if !caps.sample_counts.contains(vk::SampleCountFlags::TYPE_4) || width>caps.max_extent.width || height>caps.max_extent.height{
        return Err("four-sample attachment unsupported".into());
    }
    let info=vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D).format(format)
        .extent(vk::Extent3D{width,height,depth:1}).mip_levels(1).array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_4).tiling(vk::ImageTiling::OPTIMAL).usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE).initial_layout(vk::ImageLayout::UNDEFINED);
    let im=unsafe{r.d.create_image(&info,None)?};r.images.push(im);
    let req=unsafe{r.d.get_image_memory_requirements(im)};
    let index=r.memory_type(req,vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
    let memory=r.allocate(req.size,index,Some(vk::MemoryDedicatedAllocateInfo::default().image(im)),false)?;
    unsafe{r.d.bind_image_memory(im,memory,0)?;}
    let view=unsafe{r.d.create_image_view(&vk::ImageViewCreateInfo::default().image(im)
        .view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(color_range().aspect_mask(aspect)),None)?};
    r.views.push(view);Ok((im,view))
}
fn draw_msaa_stencil(r:&mut Resources<'_>,instance:&Instance,physical:vk::PhysicalDevice,cb:vk::CommandBuffer,
    resolve:vk::ImageView,layout:vk::PipelineLayout,write:vk::Pipeline,paint:vk::Pipeline,
    width:u32,height:u32,background:u32,foreground:u32,clip:DrawRect)->Result<()>{
    let (color,cv)=msaa_attachment(r,instance,physical,width,height,FORMAT,vk::ImageUsageFlags::COLOR_ATTACHMENT,vk::ImageAspectFlags::COLOR)?;
    let (stencil,sv)=msaa_attachment(r,instance,physical,width,height,vk::Format::D32_SFLOAT_S8_UINT,
        vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,vk::ImageAspectFlags::STENCIL)?;
    let barriers=[
        vk::ImageMemoryBarrier2::default().dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
            .dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE).old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED).image(color).subresource_range(color_range()),
        vk::ImageMemoryBarrier2::default().dst_stage_mask(vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS|vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS)
            .dst_access_mask(vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_READ|vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED).new_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(stencil).subresource_range(color_range().aspect_mask(vk::ImageAspectFlags::DEPTH|vk::ImageAspectFlags::STENCIL)),
    ];
    let rect=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}};
    let scissor=vk::Rect2D{offset:vk::Offset2D{x:clip.x as i32,y:clip.y as i32},extent:vk::Extent2D{width:clip.width,height:clip.height}};
    let vp=[vk::Viewport{x:0.,y:0.,width:width as f32,height:height as f32,min_depth:0.,max_depth:1.}];
    let bg=background.to_le_bytes().map(|x|x as f32/255.0);
    let fg:Vec<u8>=foreground.to_le_bytes().iter().flat_map(|x|(*x as f32/255.0).to_ne_bytes()).collect();
    let ca=[vk::RenderingAttachmentInfo::default().image_view(cv).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .resolve_mode(vk::ResolveModeFlags::AVERAGE).resolve_image_view(resolve).resolve_image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::CLEAR).store_op(vk::AttachmentStoreOp::DONT_CARE)
        .clear_value(vk::ClearValue{color:vk::ClearColorValue{float32:bg}})];
    let sa=vk::RenderingAttachmentInfo::default().image_view(sv).image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::CLEAR).store_op(vk::AttachmentStoreOp::DONT_CARE)
        .clear_value(vk::ClearValue{depth_stencil:vk::ClearDepthStencilValue{depth:1.,stencil:0}});
    let info=vk::RenderingInfo::default().render_area(rect).layer_count(1).color_attachments(&ca).stencil_attachment(&sa);
    unsafe{
        let d=r.d;d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barriers));
        d.cmd_begin_rendering(cb,&info);
        d.cmd_set_viewport(cb,0,&vp);d.cmd_set_scissor(cb,0,&[scissor]);
        d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,write);
        // Keep native scissor and stencil; explicitly discard fragments
        // outside the rectangle before late stencil writes. Software
        // multisample scissor alone leaked one sample at top/left edges.
        let bounds:Vec<u8>=[clip.x as f32,clip.y as f32,(clip.x+clip.width) as f32,(clip.y+clip.height) as f32]
            .iter().flat_map(|x|x.to_ne_bytes()).collect();
        d.cmd_push_constants(cb,layout,vk::ShaderStageFlags::FRAGMENT,0,&bounds);d.cmd_draw(cb,3,1,0,0);
        d.cmd_set_scissor(cb,0,&[rect]);d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,paint);
        d.cmd_push_constants(cb,layout,vk::ShaderStageFlags::FRAGMENT,0,&fg);d.cmd_draw(cb,3,1,0,0);
        d.cmd_end_rendering(cb);
    }
    Ok(())
}

// V06I persistent graphics object. Temporary modules and the construction
// scope are destroyed immediately; pipeline/layout survive across batches.
pub(crate) struct PersistentGraphics{
    device:Device,pub(crate) pipeline:vk::Pipeline,pub(crate) layout:vk::PipelineLayout,pub(crate) format:vk::Format,
}
impl PersistentGraphics{
    pub(crate) fn new(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:Option<vk::PipelineCache>,vs:&[u32],ps:&[u32],format:vk::Format)->Result<Self>{
        check_graphics_fixture(instance,physical,vs,ps,false,false,false,false)?;
        let props=unsafe{instance.get_physical_device_memory_properties(physical)};
        let mut r=Resources::new(d,props,HeapLimits::new(vec![]),PlacementMode::Default);
        if let Some(cache)=cache{r.cache=cache;}
        let push=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT).offset(0).size(128)];
        let layout=r.layout(&[],&push)?;
        let pipeline=make_graphics_format(&mut r,layout,vs,ps,15,false,false,None,None,format)?;
        debug_assert_eq!(r.pipelines.last().copied(),Some(pipeline));
        debug_assert_eq!(r.layouts.last().copied(),Some(layout));
        r.pipelines.pop();r.layouts.pop();
        Ok(Self{device:d.clone(),pipeline,layout,format})
    }
}
impl Drop for PersistentGraphics{
    fn drop(&mut self){unsafe{self.device.destroy_pipeline(self.pipeline,None);self.device.destroy_pipeline_layout(self.layout,None);}}
}

// V06Q: persistent split-user-data compute pipeline. The guest supplies
// a checked virtual buffer range, never a Vulkan physical address.
pub(crate) const COMPUTE_ROOT_SLOTS:u32=256;

// The current persistent compute layout exposes only set 1,
// binding 0. Reject incompatible shader interfaces before
// constructing a Vulkan pipeline with an invalid layout.
fn require_persistent_compute_bindings(words:&[u32])->Result<()>{
    if words.len()<5||words[0]!=0x07230203{
        return Err("invalid SPIR-V header".into());
    }

    let mut i=5;

    while i<words.len(){
        let n=(words[i]>>16) as usize;
        let op=words[i]&0xffff;

        if n==0||n>words.len()-i{
            return Err("invalid SPIR-V instruction".into());
        }

        // Decoration groups require explicit reflection.
        if (73..=75).contains(&op){
            return Err("grouped shader decorations unsupported".into());
        }

        if op==71&&n>=3{
            let decoration=words[i+2];

            if decoration==33||decoration==34{
                if n!=4{
                    return Err("invalid descriptor decoration".into());
                }

                let value=words[i+3];
                let expected=if decoration==34{1}else{0};

                if value!=expected{
                    eprintln!(
                        "V07 SHADER_BINDING_REJECT target={} decoration={} value={} supported={}",
                        words[i+1],decoration,value,expected
                    );

                    return Err(
                        "persistent compute descriptor interface unsupported".into()
                    );
                }
            }
        }

        i+=n;
    }

    Ok(())
}

#[cfg(test)]
mod persistent_binding_tests{
    use super::*;

    #[test]
    fn supported_and_rejected_bindings(){
        let mut words=vec![
            0x07230203,0x00010500,0,8,0,
            (4<<16)|71,1,34,1,
            (4<<16)|71,1,33,0
        ];

        assert!(require_persistent_compute_bindings(&words).is_ok());

        words[8]=0;
        assert!(require_persistent_compute_bindings(&words).is_err());

        words[8]=1;
        words[12]=2;
        assert!(require_persistent_compute_bindings(&words).is_err());

        words[12]=0;
        words.pop();
        assert!(require_persistent_compute_bindings(&words).is_err());
    }
}

pub(crate) struct PersistentCompute{
    device:Device,pub(crate) pipeline:vk::Pipeline,pub(crate) layout:vk::PipelineLayout,
    pub(crate) set:vk::DescriptorSet,pool:vk::DescriptorPool,sets:Vec<vk::DescriptorSetLayout>,ubo:vk::Buffer,memory:vk::DeviceMemory,stride:u32,mapped:std::ptr::NonNull<u8>,pub(crate) inline:Option<crate::rootsig::InlineComputeLayout>,
}
// SAFETY: this object exclusively owns the mapped Vulkan allocation. The
// mapping is valid until Drop, can move across host threads, and is never
// exposed as a Rust reference. The provider registry serializes Store
// operations; Store retires the owning submission bank before writing dynamic slots.
// Do not implement Sync: mapped writes require exclusive host access.
unsafe impl Send for PersistentCompute {}
impl PersistentCompute{
    pub(crate) fn new(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:Option<vk::PipelineCache>,words:&[u32],inline:Option<crate::rootsig::InlineComputeLayout>)->Result<Self>{
        require_persistent_compute_bindings(words)?;
        let mut float=vk::PhysicalDeviceFloatControlsProperties::default();
        let props={let mut p=vk::PhysicalDeviceProperties2::default().push_next(&mut float);unsafe{instance.get_physical_device_properties2(physical,&mut p)};p.properties};
        if props.limits.max_push_constants_size<128||props.limits.max_compute_work_group_invocations<64||props.limits.max_compute_work_group_size[0]<64{return Err("compute profile limits".into());}
        let controls=translated_float_modes(words)?;
        let software=controls.is_empty()&&props.device_type==vk::PhysicalDeviceType::CPU&&std::env::var_os("WORMHOLE_REQUIRE_CPU").is_some();
        if !software&&(controls!=[(4459,16),(4461,32)]||float.shader_signed_zero_inf_nan_preserve_float32!=vk::TRUE||float.shader_denorm_preserve_float16!=vk::TRUE){return Err("compute float profile".into());}
        let mp=unsafe{instance.get_physical_device_memory_properties(physical)};
        let caps=mp.memory_heaps[..mp.memory_heap_count as usize].iter().map(|h|h.size.min(1024*1024)).collect();
        let mut r=Resources::new(d,mp,HeapLimits::new(caps),PlacementMode::Default);
        if let Some(cache)=cache{r.cache=cache;}
        let empty=unsafe{d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default(),None)?};r.set_layouts.push(empty);
        let bindings=[vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE)];
        let set_layout=unsafe{d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),None)?};r.set_layouts.push(set_layout);
        let stride=u32::try_from(props.limits.min_uniform_buffer_offset_alignment.max(16)).map_err(|_|"compute UBO alignment")?;
        let ubo_bytes=u64::from(stride)*u64::from(COMPUTE_ROOT_SLOTS);
        if ubo_bytes>1024*1024{return Err("compute batch UBO budget".into());}
        let ubo=r.staging_usage(ubo_bytes,vk::BufferUsageFlags::UNIFORM_BUFFER)?;
        let sizes=[vk::DescriptorPoolSize::default().ty(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).descriptor_count(1)];
        r.descriptor_pool=unsafe{d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),None)?};
        let set=unsafe{d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(r.descriptor_pool).set_layouts(&[set_layout]))?}[0];
        let info=[vk::DescriptorBufferInfo::default().buffer(ubo.handle).offset(0).range(16)];
        unsafe{d.update_descriptor_sets(&[vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).buffer_info(&info)],&[]);}
        let ranges=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::COMPUTE).offset(0).size(128)];
        let layout=r.layout(&[empty,set_layout],&ranges)?;
        let module=r.shader(words)?;
        let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
        let pipeline=r.save_pipeline(unsafe{d.create_compute_pipelines(r.cache,&[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)],None)})?;
        // Map only after every fallible Vulkan construction step succeeds.
        // staging_usage requires HOST_VISIBLE | HOST_COHERENT. Store drains
        // the owning bank before writing any dynamic UBO slot.
        let ptr=unsafe{d.map_memory(ubo.memory,0,ubo_bytes,vk::MemoryMapFlags::empty())?};
        let mapped=match std::ptr::NonNull::new(ptr.cast::<u8>()){
            Some(p)=>p,None=>{unsafe{d.unmap_memory(ubo.memory);}return Err("null compute UBO mapping".into());}
        };
        let pool=std::mem::replace(&mut r.descriptor_pool,vk::DescriptorPool::null());
        let sets=std::mem::take(&mut r.set_layouts);
        r.pipelines.pop();r.layouts.pop();r.buffers.retain(|&b|b!=ubo.handle);r.memory.retain(|&m|m!=ubo.memory);
        println!("V06 COMPUTE_UBO_MAP bytes={ubo_bytes} slots={COMPUTE_ROOT_SLOTS}");
        Ok(Self{device:d.clone(),pipeline,layout,set,pool,sets,ubo:ubo.handle,memory:ubo.memory,stride,mapped,inline})
    }
    pub(crate) fn bind_address(&mut self,slot:u32,address:u64)->Result<u32>{
        if slot>=COMPUTE_ROOT_SLOTS{return Err("compute batch slot".into());}
        let offset=self.stride.checked_mul(slot).ok_or("compute dynamic offset overflow")?;
        let mut data=[0u8;16];data[..8].copy_from_slice(&address.to_le_bytes());
        // Offset is checked against the banked allocation made at creation.
        // Coherent memory requires no explicit flush; queue submission and
        // the existing host-write dependency publish it to the device.
        unsafe{std::ptr::copy_nonoverlapping(data.as_ptr(),self.mapped.as_ptr().add(offset as usize),16);}
        Ok(offset)
    }
}
impl Drop for PersistentCompute{fn drop(&mut self){unsafe{
    self.device.destroy_pipeline(self.pipeline,None);self.device.destroy_pipeline_layout(self.layout,None);
    self.device.destroy_descriptor_pool(self.pool,None);
    for &layout in &self.sets{self.device.destroy_descriptor_set_layout(layout,None);}
    self.device.unmap_memory(self.memory);
    self.device.destroy_buffer(self.ubo,None);self.device.free_memory(self.memory,None);
}}}

// V07 retail root SRV raster profile. Unlike the fixture pipeline, this
// constructor has no synthetic push constants. The GPU resources remain
// isolated until the retail command encoder can supply real draw state.
#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub(crate) struct RetailRasterKey{
    pub color:u32,pub depth_stencil:u32,pub depth_clip:bool,pub mask:u32,
    // src, dst, op, src_alpha, dst_alpha, op_alpha. Disabled is None.
    pub blend:Option<[u32;6]>,
}
impl RetailRasterKey{
    pub(crate) fn legacy(color:u32,depth_stencil:u32)->Self{
        Self{color,depth_stencil,depth_clip:false,mask:15,blend:None}
    }
    fn target(self)->Result<crate::graphics_state::BlendTarget>{
        if self.mask&!15!=0{return Err("invalid retail write mask".into());}
        let [src,dst,op,src_alpha,dst_alpha,op_alpha]=self.blend.unwrap_or([2,1,1,2,1,1]);
        // The current draw encoder does not set blend constants or supply
        // a second fragment output; those require a separate binding contract.
        if self.blend.is_some()&&[src,dst,src_alpha,dst_alpha].iter().any(|n|*n>=14){
            return Err("unsupported dynamic or dual-source blend factor".into());
        }
        let target=crate::graphics_state::BlendTarget{enabled:self.blend.is_some(),src,dst,op,src_alpha,dst_alpha,op_alpha,write_mask:self.mask};
        let _=target.lower(false)?;
        Ok(target)
    }
    pub(crate) fn formats(self)->Result<(vk::Format,vk::Format)>{
        self.target()?;
        let integer=crate::retail_format::integer_color(self.color).is_some();
        if integer&&self.blend.is_some(){return Err("integer render target cannot enable blending".into());}
        let color=crate::retail_format::info(self.color).filter(|f|f.float_clear||integer)
            .ok_or("unsupported retail color format")?.typed.vk;
        let depth=match self.depth_stencil{
            0=>vk::Format::UNDEFINED,
            20=>vk::Format::D32_SFLOAT_S8_UINT,
            40=>vk::Format::D32_SFLOAT,
            45=>vk::Format::D24_UNORM_S8_UINT,
            55=>vk::Format::D16_UNORM,
            _=>return Err("unsupported retail depth/stencil format".into()),
        };
        Ok((color,depth))
    }
}
fn retail_srv_range(offset:u64,range:u64,size:u64,alignment:u64,limit:u64)->Result<()> {
    if alignment==0 || offset%alignment!=0 || offset%4!=0 || range==0 || range%4!=0 || range>limit ||
        offset.checked_add(range).is_none_or(|end|end>size){return Err("invalid retail root SRV range".into());}
    Ok(())
}
fn retail_root(root:&[u8])->Result<(u32,u32,u32)> {
    use crate::rootsig::Binding;
    let s=crate::containers::root_signature(root)?;
    // Admit the actual executable binding contract independently of the
    // DXBC envelope size, version and stage visibility encoding.
    if !s.explicit_graphics_flags() || !s.static_samplers.is_empty() || s.parameters.len()!=1 ||
        !matches!(s.parameters[0].visibility,0|1|5){
        return Err("unsupported retail raster root".into());
    }
    let Binding::Address{kind:3,register,space,flags:0}=s.parameters[0].binding else{
        return Err("unsupported retail raster root descriptor".into());
    };
    // Translator convention: SRV normalized binding is the register,
    // descriptor set is the register space. Match both against reflection.
    if space>=32||register>=1024{return Err("retail descriptor coordinate limit".into());}
    use crate::rootsig::{RegisterClass,BindingLocation};
    let visibility=match (s.parameters[0].visibility,s.stage_allowed(1),s.stage_allowed(5)){
        (0,true,true)=>0,(0|1,true,false)=>1,(0|5,false,true)=>5,
        (1,true,_)=>1,(5,_,true)=>5,_=>return Err("root address visibility denied".into()),
    };
    for stage in [1,5]{
        if (visibility==0||visibility==stage) &&
            s.resolve_register(RegisterClass::Srv,space,register,stage)?!=Some(BindingLocation::Address{parameter:0,flags:0}){
            return Err("retail stage register resolution failed".into());
        }
    }
    Ok((space,register,visibility))
}
// Check the small reflected resource contract before creating driver objects.
// The pinned local inputs must also pass spirv-val; this is not a full validator.
fn raster_inventory(words:&[u32],model:u32)->Result<crate::shader_reflection::Inventory>{
    let inventory=crate::shader_reflection::reflect_graphics(words,model)?;
    if inventory.push_constants{return Err("raster push constants need explicit ABI".into());}
    // Physical device features are independently checked at pipeline creation.
    // Admit known indexing capabilities structurally; check exact device
    // feature support before creating a native pipeline. Unsized arrays
    // require a finite root table extent or a separate heap-capacity ABI.
    let mut i=5;let mut runtime_capability=false;
    while i<words.len(){
        let n=(words[i]>>16) as usize;let op=words[i]&65535;
        if op==17&&(n!=2||!(matches!(words[i+1],1|28|29|30|31|49|5301|5302|5306|5307|5308|5309)||(model==4&&words[i+1]==5379))){
            return Err("unsupported raster capability".into());
        }
        if op==17&&words[i+1]==5302{runtime_capability=true;}
        i+=n;
    }
    if inventory.bindings.iter().any(|b|b.count==0)&&!runtime_capability{return Err("runtime descriptor array missing SPIR-V capability".into());}
    Ok(inventory)
}
// Capability numbers are SPIR-V core/descriptor-indexing enumerants.
// Device creation enables the same supported bits in the graphics profile.
fn indexing_capability_supported(cap:u32,core:&vk::PhysicalDeviceFeatures,f12:&vk::PhysicalDeviceVulkan12Features<'_>)->bool{
    let bit=match cap{
        28=>core.shader_uniform_buffer_array_dynamic_indexing,
        29=>core.shader_sampled_image_array_dynamic_indexing,
        30=>core.shader_storage_buffer_array_dynamic_indexing,
        31=>core.shader_storage_image_array_dynamic_indexing,
        49=>core.shader_storage_image_extended_formats,
        5301=>f12.shader_uniform_buffer_array_non_uniform_indexing|
            f12.shader_sampled_image_array_non_uniform_indexing|
            f12.shader_storage_buffer_array_non_uniform_indexing|
            f12.shader_storage_image_array_non_uniform_indexing,
        5302=>f12.runtime_descriptor_array,
        5306=>f12.shader_uniform_buffer_array_non_uniform_indexing,
        5307=>f12.shader_sampled_image_array_non_uniform_indexing,
        5308=>f12.shader_storage_buffer_array_non_uniform_indexing,
        5309=>f12.shader_storage_image_array_non_uniform_indexing,
        _=>return true,
    };
    bit==vk::TRUE
}
fn validate_raster_indexing(words:&[u32],model:u32,core:&vk::PhysicalDeviceFeatures,f12:&vk::PhysicalDeviceVulkan12Features<'_>)->Result<()>{
    raster_inventory(words,model)?;
    let mut i=5;
    while i<words.len(){
        let n=(words[i]>>16) as usize;
        if words[i]&65535==17&&!indexing_capability_supported(words[i+1],core,f12){
            return Err(format!("unsupported graphics descriptor indexing capability {}",words[i+1]).into());
        }
        i+=n;
    }
    Ok(())
}
fn retail_module(words:&[u32],model:u32,coordinate:Option<(u32,u32)>)->Result<bool>{
    let inventory=raster_inventory(words,model)?;
    if inventory.bindings.is_empty(){return Ok(false);}
    let (space,register)=coordinate.ok_or("retail root SRV stage visibility mismatch")?;
    let [b]=inventory.bindings.as_slice()else{return Err("retail descriptor count mismatch".into());};
    if b.set!=space||b.binding!=register||b.count!=1{
        return Err(if model==0{"retail vertex root SRV mismatch"}else{"retail fragment root SRV mismatch"}.into());
    }
    if b.kind!=crate::rootsig::DescriptorKind::ReadBuffer{return Err("retail root SRV missing read-only contract".into());}
    Ok(true)
}
// Logical-to-physical one-to-one coordinates remain the qualified root
// buffer ABI; the common reflector can inventory all resource classes.
fn reflect_root_buffers(words:&[u32],model:u32)->Result<Vec<crate::rootsig::DescriptorUse>>{
    use crate::rootsig::{DescriptorKind,DescriptorUse};
    let inventory=raster_inventory(words,model)?;
    if inventory.bindings.len()>64{return Err("raster descriptor count limit".into());}
    inventory.bindings.into_iter().map(|b|{
        if b.count!=1||!matches!(b.kind,DescriptorKind::ConstantBuffer|DescriptorKind::ReadBuffer){
            return Err("raster resource class requires table/array execution ABI".into());
        }
        Ok(DescriptorUse{stage:if model==0{1}else{5},kind:b.kind,space:b.set,register:b.binding,set:b.set,binding:b.binding})
    }).collect()
}

// Ownership is separate from PersistentGraphics, whose record_images path
// emits a fixture-only draw. All six variants share a compatible layout.
pub(crate) struct RetailRaster{
    device:Device,layout:vk::PipelineLayout,layouts:Vec<vk::DescriptorSetLayout>,
    plan:Vec<crate::rootsig::DescriptorBinding>,limits:vk::PhysicalDeviceLimits,
    set_index:u32,register:u32,
    pipelines:BTreeMap<RetailRasterKey,vk::Pipeline>,alignment:u64,max_range:u64,draw_pool:vk::DescriptorPool,
    pub(crate) input_spec:Option<crate::vertex_input::Spec>,pub(crate) input_layout:Option<crate::vertex_input::Layout>,
    pub(crate) depth_state:Option<crate::graphics_state::DepthStencil>,
    pub(crate) extra_colors:Vec<RetailRasterKey>,
    pub(crate) profile:crate::graphics_state::RasterProfile,
    pub(crate) sampled_shapes:BTreeMap<(u32,u32),crate::shader_reflection::ImageShape>,
    pub(crate) static_samplers:BTreeMap<usize,crate::retail_compute::NativeSampler>,
}
impl RetailRaster{
    pub(crate) fn new(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:Option<vk::PipelineCache>,root:&[u8],vs:&[u32],ps:&[u32])->Result<Self>{
        let keys:Vec<_>=[28,29,26].into_iter().flat_map(|color|[0,20].into_iter().map(move |dsv|RetailRasterKey::legacy(color,dsv))).collect();
        Self::new_with_keys(instance,physical,d,cache,root,vs,ps,&keys)
    }
    pub(crate) fn new_with_keys(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:Option<vk::PipelineCache>,root:&[u8],vs:&[u32],ps:&[u32],keys:&[RetailRasterKey])->Result<Self>{
        Self::new_with_input(instance,physical,d,cache,root,vs,ps,keys,None)
    }
    pub(crate) fn new_with_input(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:Option<vk::PipelineCache>,root:&[u8],vs:&[u32],ps:&[u32],keys:&[RetailRasterKey],input:Option<crate::vertex_input::Spec>)->Result<Self>{
        Self::new_with_state(instance,physical,d,cache,root,vs,ps,keys,input,None)
    }
    pub(crate) fn new_with_state(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:Option<vk::PipelineCache>,root:&[u8],vs:&[u32],ps:&[u32],keys:&[RetailRasterKey],input:Option<crate::vertex_input::Spec>,depth_state:Option<crate::graphics_state::DepthStencil>)->Result<Self>{
        Self::new_general(instance,physical,d,cache,root,vs,ps,keys,input,depth_state,vec![])
    }
    pub(crate) fn new_general(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:Option<vk::PipelineCache>,root:&[u8],vs:&[u32],ps:&[u32],keys:&[RetailRasterKey],input:Option<crate::vertex_input::Spec>,depth_state:Option<crate::graphics_state::DepthStencil>,extra_colors:Vec<RetailRasterKey>)->Result<Self>{
        Self::new_profile(instance,physical,d,cache,root,vs,ps,keys,input,depth_state,extra_colors,Default::default())
    }
    pub(crate) fn new_profile(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:Option<vk::PipelineCache>,root:&[u8],vs:&[u32],ps:&[u32],keys:&[RetailRasterKey],input:Option<crate::vertex_input::Spec>,depth_state:Option<crate::graphics_state::DepthStencil>,extra_colors:Vec<RetailRasterKey>,profile:crate::graphics_state::RasterProfile)->Result<Self>{
        let signature=crate::containers::root_signature(root)?;
        if input.is_some()&&signature.flags&1==0{return Err("root does not allow input assembly".into());}
        use crate::rootsig::Binding;
        // The general table route preserves the translator's explicit
        // space/register == set/binding convention. Cross-class collisions
        // are rejected by reflection and the root plan; no ordinal guessing.
        if !signature.static_samplers.is_empty()||signature.parameters.iter().any(|p|matches!(p.binding,Binding::Table(_)|Binding::Constants{..}|Binding::Address{kind:4,..})){
            use crate::rootsig::{DescriptorKind,DescriptorUse,BindingLocation};
            let mut uses=Vec::new();let mut shapes=BTreeMap::new();
            for (words,model,stage) in [(vs,0,1),(ps,4,5)]{
                for b in raster_inventory(words,model)?.bindings{
                    if !matches!(b.kind,DescriptorKind::ConstantBuffer|DescriptorKind::ReadBuffer|DescriptorKind::WriteBuffer|DescriptorKind::SampledImage|DescriptorKind::StorageImage|DescriptorKind::Sampler){
                        return Err("unsupported graphics table descriptor class or array".into());
                    }
                    if let Some(shape)=b.image{
                        if shape.dim!=1||shape.depth!=0||shape.arrayed||shape.multisampled{
                            return Err("graphics image requires non-depth 2D single-sample profile".into());
                        }
                        if b.kind==DescriptorKind::StorageImage{
                            let format=crate::retail_format::graphics_storage_format(shape.format,shape.sampled_type)
                                .ok_or("unsupported explicit graphics storage image format")?;
                            let features=unsafe{instance.get_physical_device_format_properties(physical,format)}.optimal_tiling_features;
                            if !features.contains(vk::FormatFeatureFlags::STORAGE_IMAGE){
                                return Err("physical graphics storage image format unavailable".into());
                            }
                        }else if shape.format!=0||!matches!(shape.sampled_type,1|2|3){
                            return Err("graphics sampled image scalar or format unsupported".into());
                        }
                        if shapes.insert((b.set,b.binding),shape).is_some_and(|old|old!=shape){return Err("graphics image shape mismatch across stages".into());}
                    }
                    if b.kind==DescriptorKind::ConstantBuffer{
                        if let Some(BindingLocation::Constants{words:extent,..})=signature.resolve_register(
                            crate::rootsig::RegisterClass::Cbv,b.set,b.binding,stage)?{
                            if b.count!=1||!crate::shader_reflection::packed_root_uniform(words,model,b.set,b.binding,extent){
                                return Err("graphics root constant uniform layout mismatch".into());
                            }
                        }
                    }
                    uses.push((DescriptorUse{stage,kind:b.kind,space:b.set,register:b.binding,set:b.set,binding:b.binding},b.count));
                }
            }
            let plan=crate::rootsig::graphics_descriptor_array_plan(&signature,&uses)?;
            let runtime_count=uses.iter().filter(|(_,count)|*count==0).count();
            if runtime_count>0{println!("V07 GRAPHICS_RUNTIME_DESCRIPTOR_PLAN bindings={runtime_count} elements={}",plan.len());}
            let limits=unsafe{instance.get_physical_device_properties(physical)}.limits;
            let mut samplers=BTreeMap::new();
            for binding in &plan{
                if binding.kind==DescriptorKind::StorageImage&&!matches!(binding.source,BindingLocation::Table{flags:0|1,..}){
                    return Err("graphics storage image requires explicit UAV table".into());
                }
                if binding.kind==DescriptorKind::WriteBuffer&&!matches!(binding.source,BindingLocation::Table{flags:0|1,..}|BindingLocation::Address{flags:0,..}){
                    return Err("graphics writable buffer requires explicit UAV source".into());
                }
                match binding.source{
                    BindingLocation::StaticSampler{index}=>{
                        if !samplers.contains_key(&index){
                            let words=*signature.static_samplers.get(index).ok_or("missing static sampler")?;
                            samplers.insert(index,crate::retail_compute::NativeSampler::graphics(d,words,&limits)?);
                        }
                    },
                    BindingLocation::Table{flags:0|1,..}=>{},
                    BindingLocation::Address{flags:0,..}=>{},
                    BindingLocation::Constants{..} if binding.kind==DescriptorKind::ConstantBuffer=>{},
                    _=>return Err("unsupported graphics descriptor source or flags".into()),
                }
            }
            let (set,register)=plan.first().map_or((0,0),|b|(b.set,b.binding));
            let mut raster=Self::new_with_plan(instance,physical,d,cache,vs,ps,keys,plan,set,register,input,depth_state,extra_colors,profile)?;
            raster.sampled_shapes=shapes;raster.static_samplers=samplers;
            return Ok(raster);
        }
        if signature.parameters.is_empty(){
            if !signature.explicit_graphics_flags()||!signature.static_samplers.is_empty()||
                !raster_inventory(vs,0)?.bindings.is_empty()||!raster_inventory(ps,4)?.bindings.is_empty(){
                return Err("descriptor-free raster root mismatch".into());
            }
            return Self::new_with_plan(instance,physical,d,cache,vs,ps,keys,vec![],0,0,input,depth_state,extra_colors,profile);
        }
        if signature.parameters.len()>1||signature.parameters.first().is_some_and(|p|matches!(p.binding,crate::rootsig::Binding::Address{kind:2,..})){
            use crate::rootsig::Binding;
            if !signature.explicit_graphics_flags()||!signature.static_samplers.is_empty()||signature.parameters.len()>32||
                signature.parameters.iter().any(|p|!matches!(p.binding,Binding::Address{kind:2|3,flags:0,..})){
                return Err("unsupported multi-root raster signature".into());
            }
            let mut uses=reflect_root_buffers(vs,0)?;uses.extend(reflect_root_buffers(ps,4)?);
            let plan=crate::rootsig::descriptor_plan(&signature,&uses)?;
            let first=plan.first().ok_or("empty multi-root raster plan")?;
            let (set_index,register)=(first.set,first.binding);
            return Self::new_with_plan(instance,physical,d,cache,vs,ps,keys,plan,set_index,register,input,depth_state,extra_colors,profile);
        }
        let (set_index,register,visibility)=retail_root(root)?;
        let coordinate=Some((set_index,register));
        let vertex=retail_module(vs,0,if visibility==0||visibility==1{coordinate}else{None})?;
        let fragment=retail_module(ps,4,if visibility==0||visibility==5{coordinate}else{None})?;
        if !vertex&&!fragment{return Err("retail root SRV not used by either stage".into());}
        use crate::rootsig::{DescriptorKind,DescriptorUse,BindingLocation};
        let uses:Vec<_>=[(1,vertex),(5,fragment)].into_iter().filter(|(_,used)|*used)
            .map(|(stage,_)|DescriptorUse{stage,kind:DescriptorKind::ReadBuffer,
                space:set_index,register,set:set_index,binding:register}).collect();
        let plan=crate::rootsig::descriptor_plan(&signature,&uses)?;
        let [binding]=plan.as_slice() else{return Err("retail draw requires exactly one resolved descriptor".into());};
        if binding.source!=(BindingLocation::Address{parameter:0,flags:0}){
            return Err("retail draw requires root SRV address".into());
        }
        Self::new_with_plan(instance,physical,d,cache,vs,ps,keys,plan,set_index,register,input,depth_state,extra_colors,profile)
    }
    fn new_with_plan(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:Option<vk::PipelineCache>,
        vs:&[u32],ps:&[u32],keys:&[RetailRasterKey],plan:Vec<crate::rootsig::DescriptorBinding>,set_index:u32,register:u32,input_spec:Option<crate::vertex_input::Spec>,depth_state:Option<crate::graphics_state::DepthStencil>,extra_colors:Vec<RetailRasterKey>,profile:crate::graphics_state::RasterProfile)->Result<Self>{
        let props=unsafe{instance.get_physical_device_properties(physical)};
        let input_layout=input_spec.as_ref().map(|spec|crate::vertex_input::Layout::from_spec(spec,&props.limits,|format|
            unsafe{instance.get_physical_device_format_properties(physical,format)}.buffer_features.contains(vk::FormatFeatureFlags::VERTEX_BUFFER))).transpose()?;
        let topology=input_spec.as_ref().map(|s|crate::vertex_input::topology(s.topology)).transpose()?.unwrap_or(vk::PrimitiveTopology::TRIANGLE_LIST);
        for key in keys{Self::link_colors(vs,ps,*key,&extra_colors,input_layout.as_ref())?;}
        let layout_bindings=crate::retail_vk_descriptor::graphics_layout_bindings(&plan,&props.limits)?;
        let mut f13=vk::PhysicalDeviceVulkan13Features::default();
        let mut f12=vk::PhysicalDeviceVulkan12Features::default();
        let mut features=vk::PhysicalDeviceFeatures2::default().push_next(&mut f13).push_next(&mut f12);
        unsafe{instance.get_physical_device_features2(physical,&mut features);}
        let core=features.features;
        validate_raster_indexing(vs,0,&core,&f12)?;
        validate_raster_indexing(ps,4,&core,&f12)?;
        for binding in &plan{
            if matches!(binding.kind,crate::rootsig::DescriptorKind::WriteBuffer|crate::rootsig::DescriptorKind::StorageImage)&&
                ((binding.stages&2!=0&&core.vertex_pipeline_stores_and_atomics!=vk::TRUE)||
                 (binding.stages&32!=0&&core.fragment_stores_and_atomics!=vk::TRUE)){
                return Err("graphics writable storage resource feature unavailable".into());
            }
        }
        if f13.shader_demote_to_helper_invocation!=vk::TRUE{return Err("retail demote feature unsupported".into());}
        if unsafe{instance.get_physical_device_features(physical)}.depth_clamp!=vk::TRUE{return Err("retail depth clamp feature unsupported".into());}
        let memory=unsafe{instance.get_physical_device_memory_properties(physical)};
        let mut r=Resources::new(d,memory,HeapLimits::new(vec![]),PlacementMode::Default);
        if let Some(cache)=cache{r.cache=cache;}
        let mut layouts=Vec::new();
        for bindings in &layout_bindings{
            let set=unsafe{d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(bindings),None)?};
            r.set_layouts.push(set);layouts.push(set);
        }
        let layout=r.layout(&layouts,&[])?;
        let vs=r.shader(vs)?;let ps=r.shader(ps)?;
        let stages=[vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vs).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(ps).name(c"main")];
        let mut pipelines=BTreeMap::new();
        for &key in keys{
            if pipelines.contains_key(&key){continue;}
            let pipeline=Self::create_variant_with_input(instance,physical,d,r.cache,layout,&stages,key,input_layout.as_ref(),topology,depth_state,&extra_colors,profile)?;
            r.pipelines.push(pipeline);pipelines.insert(key,pipeline);
        }
        let mut counts=BTreeMap::<i32,u32>::new();
        for bindings in &layout_bindings{for binding in bindings{
            *counts.entry(binding.descriptor_type.as_raw()).or_default()+=256*binding.descriptor_count;
        }}
        let sizes:Vec<_>=counts.into_iter().map(|(ty,count)|vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::from_raw(ty)).descriptor_count(count)).collect();
        let draw_pool=if layouts.is_empty(){vk::DescriptorPool::null()}else{
            unsafe{d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default()
                .max_sets(256*layouts.len() as u32).pool_sizes(&sizes),None)?}
        };
        // Transfer the long-lived Vulkan objects out of the temporary scope.
        r.pipelines.clear();r.layouts.clear();r.set_layouts.clear();
        Ok(Self{device:d.clone(),layout,layouts,plan,limits:props.limits,set_index,register,pipelines,alignment:props.limits.min_storage_buffer_offset_alignment,
            max_range:u64::from(props.limits.max_storage_buffer_range),draw_pool,input_spec,input_layout,depth_state,extra_colors,profile,sampled_shapes:BTreeMap::new(),static_samplers:BTreeMap::new()})
    }
    fn link_colors(vs:&[u32],ps:&[u32],key:RetailRasterKey,extra:&[RetailRasterKey],input:Option<&crate::vertex_input::Layout>)->Result<()>{
        let formats:Vec<_>=std::iter::once(key.color).chain(extra.iter().map(|k|k.color)).collect();
        Ok(crate::stage_interface::link_raster_attachments(vs,ps,&formats,input)?)
    }
    fn create_variant_with_input(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:vk::PipelineCache,layout:vk::PipelineLayout,stages:&[vk::PipelineShaderStageCreateInfo<'_>],key:RetailRasterKey,
        input:Option<&crate::vertex_input::Layout>,topology:vk::PrimitiveTopology,depth_state:Option<crate::graphics_state::DepthStencil>,extra_colors:&[RetailRasterKey],profile:crate::graphics_state::RasterProfile)->Result<vk::Pipeline>{
        use crate::graphics_state::{DepthStencil,StencilFace,PipelineDesc,PipelineFeatures};
        let (color_format,depth_format)=key.formats()?;
        let features=|format|unsafe{instance.get_physical_device_format_properties(physical,format)}.optimal_tiling_features;
        let required=vk::FormatFeatureFlags::COLOR_ATTACHMENT|if key.blend.is_some(){vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND}else{vk::FormatFeatureFlags::empty()};
        if !features(color_format).contains(required)||(key.depth_stencil!=0&&!features(depth_format).contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT)){
            return Err(format!("unsupported retail attachment capabilities {key:?}").into());
        }
        let raster=profile.raster(key.depth_clip);
        let face=StencilFace{fail:1,depth_fail:1,pass:1,compare:8};
        let depth=depth_state.unwrap_or(DepthStencil{depth_test:false,depth_write:false,depth_compare:8,stencil_test:false,
            front:face,back:face,read_mask:255,write_mask:255});
        let stencil_format=if matches!(depth_format,vk::Format::D32_SFLOAT_S8_UINT|vk::Format::D24_UNORM_S8_UINT){depth_format}else{vk::Format::UNDEFINED};
        let caps=unsafe{instance.get_physical_device_properties(physical)}.limits;
        if extra_colors.len()>=8||1+extra_colors.len()>caps.max_color_attachments as usize{return Err("color attachment count exceeds device".into());}
        let mut targets=vec![key.target()?];let mask=[profile.0[1]];let mut formats=vec![color_format];
        for &extra in extra_colors{
            if extra.depth_stencil!=0||extra.depth_clip!=key.depth_clip{return Err("invalid auxiliary color state".into());}
            let (format,_)=extra.formats()?;
            let required=vk::FormatFeatureFlags::COLOR_ATTACHMENT|if extra.blend.is_some(){vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND}else{vk::FormatFeatureFlags::empty()};
            if !features(format).contains(required){return Err("auxiliary color format features".into());}
            targets.push(extra.target()?);formats.push(format);
        }
        let samples=vk::SampleCountFlags::from_raw(profile.samples());
        let device_features=unsafe{instance.get_physical_device_features(physical)};
        if !caps.framebuffer_color_sample_counts.contains(samples)||
            (depth_format!=vk::Format::UNDEFINED&&!caps.framebuffer_depth_sample_counts.contains(samples))||
            (stencil_format!=vk::Format::UNDEFINED&&!caps.framebuffer_stencil_sample_counts.contains(samples)){
            return Err("unsupported framebuffer sample count".into());
        }
        // Query exact format/usage sample-count support, not only the
        // device-wide framebuffer sample masks.
        for format in formats.iter().copied().chain((depth_format!=vk::Format::UNDEFINED).then_some(depth_format)){
            let usage=if format==depth_format{vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT}else{vk::ImageUsageFlags::COLOR_ATTACHMENT};
            let props=unsafe{instance.get_physical_device_image_format_properties(physical,format,vk::ImageType::TYPE_2D,vk::ImageTiling::OPTIMAL,usage,vk::ImageCreateFlags::empty())}?;
            if !props.sample_counts.contains(samples){return Err("attachment format sample count unsupported".into());}
        }
        let independent=targets.windows(2).any(|p|p[0]!=p[1]);
        let independent_enabled=unsafe{instance.get_physical_device_features(physical)}.independent_blend==vk::TRUE;
        if independent&&!independent_enabled{return Err("independent blending unavailable".into());}
        let bindings=input.map_or(&[][..],|v|v.bindings.as_slice());
        let attributes=input.map_or(&[][..],|v|v.attributes.as_slice());
        let request=PipelineDesc{stages,bindings,attributes,
            topology,primitive_restart:false,raster,depth,
            blend:&targets,independent_blend:independent,logic:None,samples,
            sample_mask:&mask,alpha_to_coverage:profile.0[2]!=0,color:&formats,depth_format,stencil_format,layout};
        let pipeline=unsafe{request.create(d,cache,PipelineFeatures{depth_clamp:true,independent_blend:independent_enabled,wireframe:device_features.fill_mode_non_solid==vk::TRUE,bias_clamp:device_features.depth_bias_clamp==vk::TRUE,..Default::default()})}?;
        println!("V07 RETAIL_DEPTH_PROFILE depth_clip={} depth_clamp={}",u32::from(key.depth_clip),u32::from(!key.depth_clip));
        println!("V07 RETAIL_PIPELINE_CREATED color={} dsv={} mask={} blend={}",key.color,key.depth_stencil,key.mask,key.blend.is_some());
        Ok(pipeline)
    }
    pub(crate) fn ensure_variant(&mut self,instance:&Instance,physical:vk::PhysicalDevice,cache:Option<vk::PipelineCache>,vs:&[u32],ps:&[u32],key:RetailRasterKey)->Result<()>{
        Self::link_colors(vs,ps,key,&self.extra_colors,self.input_layout.as_ref())?;
        if self.pipelines.contains_key(&key){return Ok(());}
        if self.pipelines.len()>=256{return Err("retail state variant limit".into());}
        let d=&self.device;
        let memory=unsafe{instance.get_physical_device_memory_properties(physical)};
        let mut r=Resources::new(d,memory,HeapLimits::new(vec![]),PlacementMode::Default);
        if let Some(cache)=cache{r.cache=cache;}
        let vs=r.shader(vs)?;let ps=r.shader(ps)?;
        let stages=[vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vs).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(ps).name(c"main")];
        let topology=self.input_spec.as_ref().map(|s|crate::vertex_input::topology(s.topology)).transpose()?.unwrap_or(vk::PrimitiveTopology::TRIANGLE_LIST);
        let pipeline=Self::create_variant_with_input(instance,physical,d,r.cache,self.layout,&stages,key,self.input_layout.as_ref(),topology,self.depth_state,&self.extra_colors,self.profile)?;
        self.pipelines.insert(key,pipeline);Ok(())
    }
    // Store drains its timeline before calling this. The descriptor sets
    // remain alive through all submitted draws, including an error/timeout.
    pub(crate) fn root_bindings(&self)->&[crate::rootsig::DescriptorBinding]{&self.plan}
    pub(crate) fn reset_draw_pool(&self)->Result<()> {
        if self.draw_pool!=vk::DescriptorPool::null(){
            unsafe{self.device.reset_descriptor_pool(self.draw_pool,vk::DescriptorPoolResetFlags::empty())?;}
        }
        Ok(())
    }
    pub(crate) fn draw_snapshot(&self,key:RetailRasterKey,buffer:vk::Buffer,offset:u64,range:u64,size:u64)->Result<(vk::Pipeline,vk::PipelineLayout,vk::DescriptorSet,u32)> {
        if self.plan.len()!=1||self.plan[0].kind!=crate::rootsig::DescriptorKind::ReadBuffer{
            return Err("single-resource draw protocol cannot encode this layout".into());
        }
        retail_srv_range(offset,range,size,self.alignment,self.max_range)?;
        let (pipeline,layout,sets)=self.draw_snapshot_views(key,|_|Some(crate::retail_vk_descriptor::GraphicsView::Buffer{
            buffer,offset,bytes:range,buffer_bytes:size,usage:vk::BufferUsageFlags::STORAGE_BUFFER}))?;
        Ok((pipeline,layout,sets[self.set_index as usize],self.set_index))
    }
    pub(crate) fn draw_snapshot_views(&self,key:RetailRasterKey,mut resolve:impl FnMut(&crate::rootsig::DescriptorBinding)
        ->Option<crate::retail_vk_descriptor::GraphicsView>)->Result<(vk::Pipeline,vk::PipelineLayout,Vec<vk::DescriptorSet>)>{
        let pipeline=*self.pipelines.get(&key).ok_or("unknown retail raster key")?;
        let sets=if self.plan.is_empty(){vec![]}else{
            unsafe{crate::retail_vk_descriptor::graphics_snapshot(&self.device,self.draw_pool,&self.layouts,&self.plan,&self.limits,|binding|{
                if let crate::rootsig::BindingLocation::StaticSampler{index}=binding.source{
                    self.static_samplers.get(&index).map(|s|crate::retail_vk_descriptor::GraphicsView::Sampler(s.handle))
                }else{resolve(binding)}
            })?}
        };
        Ok((pipeline,self.layout,sets))
    }
    pub(crate) fn record_draw(d:&Device,cb:vk::CommandBuffer,view:vk::ImageView,width:u32,height:u32,pipeline:vk::Pipeline,layout:vk::PipelineLayout,set:vk::DescriptorSet,set_index:u32,count:u32,first:u32,initialized:bool){
        Self::record_draw_sets(d,cb,view,width,height,pipeline,layout,&[set],set_index,count,first,initialized);
    }
    pub(crate) fn record_draw_sets(d:&Device,cb:vk::CommandBuffer,view:vk::ImageView,width:u32,height:u32,
        pipeline:vk::Pipeline,layout:vk::PipelineLayout,sets:&[vk::DescriptorSet],set_index:u32,count:u32,first:u32,initialized:bool){
        Self::record_draw_instances(d,cb,view,width,height,pipeline,layout,sets,set_index,count,first,1,initialized);
    }
    pub(crate) fn record_draw_instances(d:&Device,cb:vk::CommandBuffer,view:vk::ImageView,width:u32,height:u32,
        pipeline:vk::Pipeline,layout:vk::PipelineLayout,sets:&[vk::DescriptorSet],set_index:u32,count:u32,first:u32,instances:u32,initialized:bool){
        let rect=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}};
        // DXC used no invert-y switch. Negative viewport converts D3D clip Y.
        let vp=[vk::Viewport{x:0.,y:height as f32,width:width as f32,height:-(height as f32),min_depth:0.,max_depth:1.}];
        let attachments=[vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(if initialized{vk::AttachmentLoadOp::LOAD}else{vk::AttachmentLoadOp::DONT_CARE}).store_op(vk::AttachmentStoreOp::STORE)];
        unsafe{
            d.cmd_begin_rendering(cb,&vk::RenderingInfo::default().render_area(rect).layer_count(1).color_attachments(&attachments));
            d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,pipeline);
            d.cmd_set_viewport(cb,0,&vp);d.cmd_set_scissor(cb,0,&[rect]);
            if !sets.is_empty(){d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::GRAPHICS,layout,set_index,sets,&[]);}
            d.cmd_draw(cb,count,instances,first,0);d.cmd_end_rendering(cb);
        }
    }
    pub(crate) fn record_input_draw(d:&Device,cb:vk::CommandBuffer,colors:&[(vk::ImageView,bool)],width:u32,height:u32,
        pipeline:vk::Pipeline,layout:vk::PipelineLayout,sets:&[vk::DescriptorSet],
        buffers:&[(u32,vk::Buffer,u64)],index:Option<(vk::Buffer,u64,vk::IndexType,i32)>,
        count:u32,instances:u32,first:u32,first_instance:u32,
        depth:Option<(vk::ImageView,bool,Option<u32>)>,dynamic:Option<(vk::Viewport,vk::Rect2D)>){
        let rect=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}};
        let (viewport,scissor)=dynamic.unwrap_or((vk::Viewport{x:0.,y:height as f32,width:width as f32,height:-(height as f32),min_depth:0.,max_depth:1.},rect));
        let vp=[viewport];
        let attachments:Vec<_>=colors.iter().map(|&(view,initialized)|vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(if initialized{vk::AttachmentLoadOp::LOAD}else{vk::AttachmentLoadOp::DONT_CARE}).store_op(vk::AttachmentStoreOp::STORE)).collect();
        unsafe{
            let depth_attachment=depth.map(|(view,_,_)|vk::RenderingAttachmentInfo::default().image_view(view)
                .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL).load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE));
            let mut rendering=vk::RenderingInfo::default().render_area(rect).layer_count(1).color_attachments(&attachments);
            if let Some(ref a)=depth_attachment{
                rendering=rendering.depth_attachment(a);
                if depth.is_some_and(|(_,stencil,_)|stencil){rendering=rendering.stencil_attachment(a);}
            }
            d.cmd_begin_rendering(cb,&rendering);
            d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,pipeline);
            if let Some((_,_,Some(reference)))=depth{d.cmd_set_stencil_reference(cb,vk::StencilFaceFlags::FRONT_AND_BACK,reference);}
            d.cmd_set_viewport(cb,0,&vp);d.cmd_set_scissor(cb,0,&[scissor]);
            if !sets.is_empty(){d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::GRAPHICS,layout,0,sets,&[]);}
            for &(slot,buffer,offset) in buffers{d.cmd_bind_vertex_buffers(cb,slot,&[buffer],&[offset]);}
            if let Some((buffer,offset,ty,base))=index{
                d.cmd_bind_index_buffer(cb,buffer,offset,ty);d.cmd_draw_indexed(cb,count,instances,first,base,first_instance);
            }else{d.cmd_draw(cb,count,instances,first,first_instance);}
            d.cmd_end_rendering(cb);
        }
    }
    // The caller must retain the actual STORAGE_BUFFER allocation until this
    // immutable descriptor snapshot and every referencing submission retire.
    fn snapshot(&self,r:&mut Resources<'_>,buffer:&Buffer,offset:u64,range:u64)->Result<vk::DescriptorSet>{
        retail_srv_range(offset,range,buffer.size,self.alignment,self.max_range)?;
        let sizes=[vk::DescriptorPoolSize::default().ty(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1)];
        let pool=unsafe{self.device.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),None)?};
        r.extra_pools.push(pool);
        if self.plan.len()!=1{return Err("single-resource descriptor control requires one binding".into());}
        let layouts=[self.layouts[self.set_index as usize]];
        let set=unsafe{self.device.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts))?}[0];
        let data=[vk::DescriptorBufferInfo::default().buffer(buffer.handle).offset(offset).range(range)];
        let writes=[vk::WriteDescriptorSet::default().dst_set(set).dst_binding(self.register).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&data)];
        unsafe{self.device.update_descriptor_sets(&writes,&[]);}
        Ok(set)
    }
}
impl Drop for RetailRaster{
    fn drop(&mut self){unsafe{
        if self.draw_pool!=vk::DescriptorPool::null(){self.device.destroy_descriptor_pool(self.draw_pool,None);}
        for p in self.pipelines.values(){self.device.destroy_pipeline(*p,None);}
        self.device.destroy_pipeline_layout(self.layout,None);
        for &set in &self.layouts{self.device.destroy_descriptor_set_layout(set,None);}
    }}
}

/// The bindless pipeline shares the normalized retail PSO state and command
/// recorder, rather than the synthetic fixed-state graphics pipeline.
/// This route consumes explicit native heap snapshots; callers must prove
/// original metadata, pointer relocation, synchronization and draw ownership.
pub(crate) struct BindlessRetailRaster{
    device:Device,pipeline:vk::Pipeline,
    pub(crate) layout:std::sync::Arc<crate::retail_vk_descriptor::GraphicsHeapLayout>,
    pub(crate) color_formats:Vec<vk::Format>,
    pub(crate) depth_format:vk::Format,
    pub(crate) depth_state:Option<crate::graphics_state::DepthStencil>,
    pub(crate) samples:u32,
    pub(crate) input_layout:Option<crate::vertex_input::Layout>,
}
impl BindlessRetailRaster{
    pub(crate) fn belongs_to_device(&self,device:&Device)->bool{
        self.device.handle()==device.handle()
    }
    /// Modules must be independently translated, lowered and linked; every
    /// compiler descriptor coordinate is checked against the actual layout.
    pub(crate) fn new(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,cache:Option<vk::PipelineCache>,
        vs:&[u32],ps:&[u32],heap:&crate::descriptor::GraphicsHeapPlan,key:RetailRasterKey,
        input:Option<&crate::vertex_input::Spec>,depth:Option<crate::graphics_state::DepthStencil>,
        extra:&[RetailRasterKey],profile:crate::graphics_state::RasterProfile)->Result<Self>{
        use crate::rootsig::DescriptorKind;
        let vi=crate::shader_reflection::reflect_graphics(vs,0)?;
        let fi=crate::shader_reflection::reflect_graphics(ps,4)?;
        if vi.push_constants||vi.bindings.len()>2||
            vi.bindings.iter().any(|b|!matches!((b.set,b.binding,b.kind,b.count),
                (1,1,DescriptorKind::ReadBuffer,1)|(1,2,DescriptorKind::ConstantBuffer,1))){
            return Err("split graphics vertex descriptor contract".into());
        }
        let mut banks=std::collections::BTreeSet::new();
        for b in &fi.bindings{
            match (b.set,b.binding,b.kind,b.count){
                (0,1,DescriptorKind::Sampler,n) if n==0||n==heap.sampler_count=>{},
                (0,2,DescriptorKind::ReadBuffer,1)=>{},
                (1,0,DescriptorKind::ConstantBuffer,1)=>{},
                (0,16..=21,DescriptorKind::SampledImage,n) if n==0||n==heap.image_count=>{
                    let shape=b.image.ok_or("missing bindless image shape")?;
                    let bank=crate::shader_reflection::SampledBank{binding:b.binding,arrayed:shape.arrayed,scalar:shape.sampled_type};
                    if shape.dim!=1||shape.depth!=0||shape.multisampled||shape.format!=0||
                        !heap.banks.contains(&bank)||!banks.insert(bank){return Err("bindless sampled bank mismatch".into());}
                },
                _=>return Err("unexpected split graphics fragment resource".into()),
            }
        }
        // Fragment argument resources may be absent after normalization
        // or in the original resource-free stage. The layout remains a
        // compatible superset. Every declared sampled bank must still
        // match the actual typed heap exactly.
        if banks.len()!=heap.banks.len(){return Err("incomplete bindless graphics heap contract".into());}
        // Validate the transformed modules, including pointer storage class
        // changes, before letting any driver parse them.
        crate::programs::validate_runtime_graphics_spirv(vs)?;
        crate::programs::validate_runtime_graphics_spirv(ps)?;
        let mut f12=vk::PhysicalDeviceVulkan12Features::default();
        let mut f13=vk::PhysicalDeviceVulkan13Features::default();
        let mut features=vk::PhysicalDeviceFeatures2::default().push_next(&mut f12).push_next(&mut f13);
        unsafe{instance.get_physical_device_features2(physical,&mut features);}
        let core=features.features;
        for words in [vs,ps]{
            let mut i=5;
            while i<words.len(){
                let n=(words[i]>>16) as usize;
                if words[i]&65535==17{
                    let cap=words[i+1];
                    if !indexing_capability_supported(cap,&core,&f12)||
                        (cap==5347&&f12.buffer_device_address!=vk::TRUE)||
                        (cap==11&&core.shader_int64!=vk::TRUE)||
                        (cap==5379&&f13.shader_demote_to_helper_invocation!=vk::TRUE){
                        return Err(format!("bindless graphics capability unavailable {cap}").into());
                    }
                }
                i+=n;
            }
        }
        let props=unsafe{instance.get_physical_device_properties(physical)};
        let input_layout=input.map(|s|crate::vertex_input::Layout::from_spec(s,&props.limits,|format|
            unsafe{instance.get_physical_device_format_properties(physical,format)}.buffer_features.contains(vk::FormatFeatureFlags::VERTEX_BUFFER))).transpose()?;
        let topology=input.map(|s|crate::vertex_input::topology(s.topology)).transpose()?.unwrap_or(vk::PrimitiveTopology::TRIANGLE_LIST);
        RetailRaster::link_colors(vs,ps,key,extra,input_layout.as_ref())?;
        let layout=unsafe{crate::retail_vk_descriptor::GraphicsHeapLayout::new_split(d,heap,&props.limits)?};
        let memory=unsafe{instance.get_physical_device_memory_properties(physical)};
        let mut r=Resources::new(d,memory,HeapLimits::new(vec![]),PlacementMode::Default);
        if let Some(cache)=cache{r.cache=cache;}
        let vs=r.shader(vs)?;let ps=r.shader(ps)?;
        let stages=[vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vs).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(ps).name(c"main")];
        let (color,depth_format)=key.formats()?;
        let mut color_formats=vec![color];
        for k in extra{color_formats.push(k.formats()?.0);}
        let pipeline=RetailRaster::create_variant_with_input(instance,physical,d,r.cache,layout.pipeline_layout(),&stages,
            key,input_layout.as_ref(),topology,depth,extra,profile)?;
        Ok(Self{device:d.clone(),pipeline,layout,color_formats,depth_format,depth_state:depth,samples:profile.samples(),input_layout})
    }
    /// Safety: caller owns and transitions the attachments, validates input
    /// fetches and retains this pipeline and batch through the GPU ticket.
    pub(crate) unsafe fn record<T:?Sized>(&self,cb:vk::CommandBuffer,
        batch:&crate::retail_vk_descriptor::GraphicsHeapBatch<T>,
        colors:&[(vk::ImageView,bool)],width:u32,height:u32,
        buffers:&[(u32,vk::Buffer,u64)],index:Option<(vk::Buffer,u64,vk::IndexType,i32)>,
        count:u32,instances:u32,first:u32,first_instance:u32,
        depth:Option<(vk::ImageView,bool,Option<u32>)>,dynamic:Option<(vk::Viewport,vk::Rect2D)>)->Result<()>{
        if !batch.belongs_to(&self.layout)||colors.is_empty()||width==0||height==0||count==0||instances==0{
            return Err("bindless graphics draw/layout mismatch".into());
        }
        unsafe{batch.bind(cb);}
        RetailRaster::record_input_draw(&self.device,cb,colors,width,height,self.pipeline,self.layout.pipeline_layout(),
            &[],buffers,index,count,instances,first,first_instance,depth,dynamic);
        Ok(())
    }
}
impl Drop for BindlessRetailRaster{
    fn drop(&mut self){unsafe{self.device.destroy_pipeline(self.pipeline,None);}}
}

// Physical acceptance of the actual translated modules and all six PSOs.
// Do not draw with invented title buffer contents. The command recorder and
// actual guest virtual-address resolution are a separate integration gate.
pub(crate) fn qualify_retail_raster(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,family:u32,root:&[u8],vs:&[u32],ps:&[u32])->Result<()> {
    let raster=RetailRaster::new(instance,physical,d,None,root,vs,ps)?;
    let memory=unsafe{instance.get_physical_device_memory_properties(physical)};
    let caps=memory.memory_heaps[..memory.memory_heap_count as usize].iter().map(|h|h.size.min(1024*1024)).collect(); let mut r=Resources::new(d,memory,HeapLimits::new(caps),PlacementMode::Default);
    let alignment=raster.alignment.max(4);
    let size=alignment.checked_add(64).ok_or("root buffer size overflow")?;
    let buffer=r.staging_usage(size,vk::BufferUsageFlags::STORAGE_BUFFER)?;
    let set=raster.snapshot(&mut r,&buffer,alignment,64)?;
    if raster.snapshot(&mut r,&buffer,alignment,68).is_ok() || raster.snapshot(&mut r,&buffer,alignment+1,4).is_ok(){return Err("root SRV negative control accepted".into());}
    let pool=unsafe{d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family),None)?};r.command_pool=pool;
    let cb=unsafe{d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1))?}[0];
    unsafe{
        d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default())?;
        for p in raster.pipelines.values(){
            d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,*p);
            d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::GRAPHICS,raster.layout,raster.set_index,&[set],&[]);
        }
        d.end_command_buffer(cb)?;
    }
    println!("V07 RETAIL_DESCRIPTOR_RECORD_PASS set={} binding={} variants={} draw=0",raster.set_index,raster.register,raster.pipelines.len());
    Ok(())
}
/// Synthetic, byte-exact rendering control. Never run this oracle against
/// retail title shaders: the provided modules must implement its documented
/// position/color contract. Uses the same pipeline and draw methods as Store.
pub(crate) fn qualify_general_raster(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,family:u32,queue:vk::Queue,
    root:&[u8],vs:&[u32],ps:&[u32],ps2:&[u32])->Result<()> {
    let base=RetailRasterKey::legacy(28,0);
    let mut families=[
        RetailRaster::new_with_keys(instance,physical,d,None,root,vs,ps,&[base])?,
        RetailRaster::new_with_keys(instance,physical,d,None,root,vs,ps2,&[base])?,
    ];
    let clear=[0,0,255,255];let red=[255,0,0,255];let magenta=[255,0,255,255];let green=[0,255,0,255];
    let cases=[
        (0,base,0f32,red),
        (0,RetailRasterKey{mask:0,..base},0.,clear),
        (0,RetailRasterKey{mask:1,..base},0.,magenta),
        (0,RetailRasterKey{blend:Some([2,2,1,2,1,1]),..base},0.,magenta),
        (0,RetailRasterKey{depth_clip:true,..base},2.,clear),
        (0,base,2.,red),
        (1,base,0.,green),
    ];
    let memory=unsafe{instance.get_physical_device_memory_properties(physical)};
    let caps=memory.memory_heaps[..memory.memory_heap_count as usize].iter().map(|h|h.size.min(1024*1024)).collect();
    let mut r=Resources::new(d,memory,HeapLimits::new(caps),PlacementMode::Default);
    let command_pool=unsafe{d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family)
        .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),None)?};r.command_pool=command_pool;
    let cb=unsafe{d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(command_pool)
        .level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1))?}[0];
    let width=8;let height=8;let readback=r.staging(u64::from(width*height*4))?;
    let root_buffer=r.staging_usage(64,vk::BufferUsageFlags::STORAGE_BUFFER)?;
    let uniform=r.staging_usage(16,vk::BufferUsageFlags::UNIFORM_BUFFER)?;
    unsafe{
        let ptr=d.map_memory(uniform.memory,0,16,vk::MemoryMapFlags::empty())?;
        let tint:[f32;4]=[-1.,1.,0.,0.];
        std::ptr::copy_nonoverlapping(tint.as_ptr().cast::<u8>(),ptr.cast::<u8>(),16);
        d.unmap_memory(uniform.memory);
    }
    let (image,view)=r.color_image(width,height)?;
    let rect=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width,height}};
    let mut previous_layout=vk::ImageLayout::UNDEFINED;
    for (index,(family_index,key,z,expected)) in cases.into_iter().enumerate(){
        let raster=&mut families[family_index];
        let fragment=if family_index==0{ps}else{ps2};
        raster.ensure_variant(instance,physical,None,vs,fragment,key)?;
        raster.reset_draw_pool()?;
        use crate::rootsig::DescriptorKind;
        use crate::retail_vk_descriptor::GraphicsView;
        let (pipeline,layout,sets,set_index)=if raster.plan.len()==1{
            let (pipeline,layout,set,set_index)=raster.draw_snapshot(key,root_buffer.handle,0,64,64)?;
            (pipeline,layout,vec![set],set_index)
        }else{
            let buffer=|b:&Buffer,usage|GraphicsView::Buffer{buffer:b.handle,offset:0,bytes:b.size,buffer_bytes:b.size,usage};
            let srv=buffer(&root_buffer,vk::BufferUsageFlags::STORAGE_BUFFER);
            let cbv=buffer(&uniform,vk::BufferUsageFlags::UNIFORM_BUFFER);
            if raster.draw_snapshot_views(key,|b| (b.kind==DescriptorKind::ReadBuffer).then_some(srv)).is_ok(){
                return Err("missing mixed resource was accepted".into());
            }
            let (pipeline,layout,sets)=raster.draw_snapshot_views(key,|b|match b.kind{
                DescriptorKind::ReadBuffer=>Some(srv),DescriptorKind::ConstantBuffer=>Some(cbv),_=>None,
            })?;
            println!("V07 MIXED_RASTER_SNAPSHOT bindings={} sets={} missing_rejected=1",raster.plan.len(),sets.len());
            (pipeline,layout,sets,0)
        };
        let words:[f32;16]=[-1.,-1.,z,1.,3.,-1.,z,1.,-1.,3.,z,1.,1.,0.,0.,1.];
        unsafe{
            let ptr=d.map_memory(root_buffer.memory,0,64,vk::MemoryMapFlags::empty())?;
            std::ptr::copy_nonoverlapping(words.as_ptr().cast::<u8>(),ptr.cast::<u8>(),64);
            d.unmap_memory(root_buffer.memory);
            d.reset_command_buffer(cb,vk::CommandBufferResetFlags::empty())?;
            d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
        }
        let to_color=[vk::ImageMemoryBarrier2::default()
            .src_stage_mask(if previous_layout==vk::ImageLayout::UNDEFINED{vk::PipelineStageFlags2::NONE}else{vk::PipelineStageFlags2::COPY})
            .src_access_mask(if previous_layout==vk::ImageLayout::UNDEFINED{vk::AccessFlags2::NONE}else{vk::AccessFlags2::TRANSFER_READ})
            .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT).dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
            .old_layout(previous_layout).new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image).subresource_range(color_range())];
        let attachment=[vk::RenderingAttachmentInfo::default().image_view(view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL).load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE).clear_value(vk::ClearValue{color:vk::ClearColorValue{float32:[0.,0.,1.,1.]}})];
        unsafe{
            d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&to_color));
            d.cmd_begin_rendering(cb,&vk::RenderingInfo::default().render_area(rect).layer_count(1).color_attachments(&attachment));
            d.cmd_end_rendering(cb);
        }
        global_barrier(d,cb);
        RetailRaster::record_draw_sets(d,cb,view,width,height,pipeline,layout,&sets,set_index,3,0,true);
        let to_copy=[vk::ImageMemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
            .src_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE).dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_READ).old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED).image(image).subresource_range(color_range())];
        let copy=[vk::BufferImageCopy::default().image_subresource(vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1)).image_extent(vk::Extent3D{width,height,depth:1})];
        unsafe{
            d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&to_copy));
            d.cmd_copy_image_to_buffer(cb,image,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,readback.handle,&copy);
        }
        global_barrier(d,cb);
        unsafe{
            d.end_command_buffer(cb)?;
            let commands=[cb];let submits=[vk::SubmitInfo::default().command_buffers(&commands)];
            r.submitted=true;d.queue_submit(queue,&submits,vk::Fence::null())?;d.queue_wait_idle(queue)?;r.submitted=false;
        }
        previous_layout=vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
        let actual=unsafe{
            let p=d.map_memory(readback.memory,0,readback.size,vk::MemoryMapFlags::empty())?;
            let result=std::slice::from_raw_parts(p.cast::<u8>(),readback.size as usize).to_vec();
            d.unmap_memory(readback.memory);result
        };
        if let Some((pixel,got))=actual.chunks_exact(4).enumerate().find(|(_,p)|*p!=expected){
            return Err(format!("general raster readback mismatch case={index} pixel={pixel} got={got:?} expected={expected:?}").into());
        }
        println!("V07 GENERAL_RASTER_DRAW PASS case={index} family={family_index} mask={} clip={} blend={} pixels=64",key.mask,key.depth_clip,key.blend.is_some());
    }
    println!("V07 GENERAL_RASTER_BINDINGS set={} binding={}",families[0].set_index,families[0].register);
    println!("V07 GENERAL_RASTER CONTROL PASS families=2 draws=7 pixels=448");
    Ok(())
}

/// Exercise the same native pipeline state builder with real vertex and
/// instance-rate bindings and an indexed draw. No guest ABI is inferred.
pub(crate) fn qualify_vertex_input(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,family:u32,queue:vk::Queue,
    vs:&[u32],ps:&[u32])->Result<()>{
    use crate::vertex_input::{Layout,Binding,Attribute,View,Draw};
    if !raster_inventory(vs,0)?.bindings.is_empty()||!raster_inventory(ps,4)?.bindings.is_empty(){return Err("unexpected vertex control descriptors".into());}
    let props=unsafe{instance.get_physical_device_properties(physical)};
    let bs=[Binding{slot:0,stride:12,per_instance:false},Binding{slot:1,stride:8,per_instance:true}];
    let attrs=[Attribute{location:0,slot:0,offset:0,dxgi:16},Attribute{location:1,slot:0,offset:8,dxgi:28},
        Attribute{location:2,slot:1,offset:0,dxgi:16}];
    let support=|format|unsafe{instance.get_physical_device_format_properties(physical,format)}.buffer_features.contains(vk::FormatFeatureFlags::VERTEX_BUFFER);
    let input=Layout::new(&bs,&attrs,&props.limits,support)?;
    crate::stage_interface::link_raster_vertex_attachment(vs,ps,28,Some(&input))?;
    let wrong_attrs=[Attribute{dxgi:17,..attrs[0]},attrs[1],attrs[2]];
    let wrong=Layout::new(&bs,&wrong_attrs,&props.limits,|_|true)?;
    if crate::stage_interface::link_raster_vertex_attachment(vs,ps,28,Some(&wrong)).is_ok()||
        crate::stage_interface::link_raster_attachment(vs,ps,28).is_ok(){return Err("vertex input linkage negative accepted".into());}
    let views=[View{slot:0,offset:12,bytes:48,buffer_bytes:60},View{slot:1,offset:8,bytes:16,buffer_bytes:24}];
    let draw=Draw{first_vertex:0,vertices:4,first_instance:0,instances:2};
    let ranges=input.ranges(&views,draw)?;
    if ranges[&0]!=(12,60)||ranges[&1]!=(8,24)||input.ranges(&[View{bytes:47,..views[0]},views[1]],draw).is_ok(){
        return Err("vertex range contract".into());
    }
    let memory=unsafe{instance.get_physical_device_memory_properties(physical)};
    let caps=memory.memory_heaps[..memory.memory_heap_count as usize].iter().map(|h|h.size.min(1024*1024)).collect();
    let mut r=Resources::new(d,memory,HeapLimits::new(caps),PlacementMode::Default);
    let layout=r.layout(&[],&[])?;
    let vs=r.shader(vs)?;let ps=r.shader(ps)?;
    let stages=[vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vs).name(c"main"),
        vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(ps).name(c"main")];
    let pipeline=RetailRaster::create_variant_with_input(instance,physical,d,r.cache,layout,&stages,
        RetailRasterKey::legacy(28,0),Some(&input),crate::vertex_input::topology(4)?,None,&[],Default::default())?;
    r.pipelines.push(pipeline);
    let v=r.staging_usage(60,vk::BufferUsageFlags::VERTEX_BUFFER)?;
    let i=r.staging_usage(24,vk::BufferUsageFlags::VERTEX_BUFFER)?;
    let indices=r.staging_usage(16,vk::BufferUsageFlags::INDEX_BUFFER)?;
    let readback=r.staging(256)?;let (image,view)=r.color_image(8,8)?;
    let mut vertices=vec![0u8;12];
    for (x,y) in [(-1f32,-1f32),(0.,-1.),(-1.,1.),(0.,1.)]{
        vertices.extend(x.to_le_bytes());vertices.extend(y.to_le_bytes());vertices.extend([255,0,0,255]);
    }
    let mut offsets=vec![0u8;8];
    for f in [0f32,0.,1.,0.]{offsets.extend(f.to_le_bytes());}
    let index_bytes=[99u16,99,0,1,2,2,1,3].into_iter().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    for (b,data) in [(v,&vertices),(i,&offsets),(indices,&index_bytes)]{
        unsafe{let p=d.map_memory(b.memory,0,b.size,vk::MemoryMapFlags::empty())?;
            std::ptr::copy_nonoverlapping(data.as_ptr(),p.cast::<u8>(),data.len());d.unmap_memory(b.memory);}
    }
    let pool=unsafe{d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family),None)?};r.command_pool=pool;
    let cb=unsafe{d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool)
        .level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1))?}[0];
    let rect=vk::Rect2D{offset:vk::Offset2D{x:0,y:0},extent:vk::Extent2D{width:8,height:8}};
    let viewport=[vk::Viewport{x:0.,y:8.,width:8.,height:-8.,min_depth:0.,max_depth:1.}];
    let color=[vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::CLEAR).store_op(vk::AttachmentStoreOp::STORE)
        .clear_value(vk::ClearValue{color:vk::ClearColorValue{float32:[0.,0.,1.,1.]}})];
    let to_color=[vk::ImageMemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::NONE)
        .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT).dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
        .old_layout(vk::ImageLayout::UNDEFINED).new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED).image(image).subresource_range(color_range())];
    let to_copy=[vk::ImageMemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
        .src_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE).dst_stage_mask(vk::PipelineStageFlags2::COPY)
        .dst_access_mask(vk::AccessFlags2::TRANSFER_READ).old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL).src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED).image(image).subresource_range(color_range())];
    let copy=[vk::BufferImageCopy::default().image_subresource(vk::ImageSubresourceLayers::default()
        .aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1)).image_extent(vk::Extent3D{width:8,height:8,depth:1})];
    unsafe{
        d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default())?;
        d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&to_color));
        d.cmd_begin_rendering(cb,&vk::RenderingInfo::default().render_area(rect).layer_count(1).color_attachments(&color));
        d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::GRAPHICS,pipeline);
        d.cmd_set_viewport(cb,0,&viewport);d.cmd_set_scissor(cb,0,&[rect]);
        d.cmd_bind_vertex_buffers(cb,0,&[v.handle,i.handle],&[views[0].offset,views[1].offset]);
        d.cmd_bind_index_buffer(cb,indices.handle,4,vk::IndexType::UINT16);
        d.cmd_draw_indexed(cb,6,2,0,0,0);
        d.cmd_end_rendering(cb);
        d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&to_copy));
        d.cmd_copy_image_to_buffer(cb,image,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,readback.handle,&copy);
    }
    global_barrier(d,cb);
    unsafe{
        d.end_command_buffer(cb)?;
        let commands=[cb];let submits=[vk::SubmitInfo::default().command_buffers(&commands)];
        r.submitted=true;d.queue_submit(queue,&submits,vk::Fence::null())?;d.queue_wait_idle(queue)?;r.submitted=false;
        let p=d.map_memory(readback.memory,0,256,vk::MemoryMapFlags::empty())?;
        let valid=std::slice::from_raw_parts(p.cast::<u8>(),256).chunks_exact(4).enumerate()
            .all(|(index,rgba)|rgba==if index%8<4{[255,0,0,255]}else{[0,255,0,255]});
        d.unmap_memory(readback.memory);
        if !valid{return Err("vertex/indexed control pixel mismatch".into());}
    }
    println!("P1 VERTEX_INPUT_WIRE PASS draws=1 instances=2 pixels=64 negatives=3");
    Ok(())
}

#[cfg(test)]
mod retail_raster_tests{
    use super::*;
    #[test]fn descriptor_indexing_feature_admission_is_class_specific(){
        let core=vk::PhysicalDeviceFeatures::default().shader_uniform_buffer_array_dynamic_indexing(true)
            .shader_storage_buffer_array_dynamic_indexing(true);
        let f12=vk::PhysicalDeviceVulkan12Features::default().shader_sampled_image_array_non_uniform_indexing(true);
        for (cap,want) in [(1,true),(28,true),(29,false),(30,true),(31,false),(5301,true),
            (5306,false),(5307,true),(5308,false),(5309,false)]{
            assert_eq!(indexing_capability_supported(cap,&core,&f12),want,"capability {cap}");
        }
        let mut w=vec![0x07230203,0x00010300,0,16,0, (2<<16)|17,1,
            (3<<16)|14,0,1,(5<<16)|15,4,1,u32::from_le_bytes(*b"main"),0];
        w.extend([(2<<16)|17,28]);
        assert!(validate_raster_indexing(&w,4,&core,&f12).is_ok());
        w.extend([(2<<16)|17,29]);
        assert!(validate_raster_indexing(&w,4,&core,&f12).is_err());
        w.pop();w.push(5302);
        assert!(raster_inventory(&w,4).is_ok());
        assert!(validate_raster_indexing(&w,4,&core,&f12).is_err());
        let f12=f12.runtime_descriptor_array(true);
        assert!(validate_raster_indexing(&w,4,&core,&f12).is_ok());
    }
    #[test]fn retail_keys_are_distinct_and_exact(){
        let keys:BTreeSet<_>=[26,28,29].into_iter().flat_map(|color|[0,20].into_iter().map(move |depth_stencil|RetailRasterKey::legacy(color,depth_stencil))).collect();
        assert_eq!(keys.len(),6);for key in keys{assert!(key.formats().is_ok());}
        assert!(RetailRasterKey::legacy(61,0).formats().is_ok());
        for color in [17,18,42,43]{
            let key=RetailRasterKey::legacy(color,0);
            assert!(key.formats().is_ok());
            assert!(RetailRasterKey{blend:Some([5,6,1,2,1,1]),..key}.formats().is_err());
        }
        assert_eq!(RetailRasterKey::legacy(28,40).formats().unwrap().1,vk::Format::D32_SFLOAT);
        assert_eq!(RetailRasterKey::legacy(28,45).formats().unwrap().1,vk::Format::D24_UNORM_S8_UINT);
        assert_eq!(RetailRasterKey::legacy(28,55).formats().unwrap().1,vk::Format::D16_UNORM);
        assert!(RetailRasterKey::legacy(28,41).formats().is_err());
        let base=RetailRasterKey::legacy(28,0);
        let mut keys=BTreeSet::new();
        for clip in [false,true]{for mask in 0..16{for blend in [None,Some([5,6,1,2,1,1])]{
            let key=RetailRasterKey{depth_clip:clip,mask,blend,..base};
            assert!(key.formats().is_ok());assert!(keys.insert(key));
        }}}
        assert_eq!(keys.len(),64);
        assert!(RetailRasterKey{mask:16,..base}.formats().is_err());
        assert!(RetailRasterKey{blend:Some([14,1,1,2,1,1]),..base}.formats().is_err());
    }
    #[test]fn retail_srv_stage_and_access_contract(){
        fn op(w:&mut Vec<u32>,code:u32,args:&[u32]){
            w.push((((args.len()+1) as u32)<<16)|code);w.extend(args);
        }
        for model in [0,4]{
            let mut w=vec![0x07230203,0x00010300,0,16,0];
            op(&mut w,17,&[1]);op(&mut w,15,&[model,1,u32::from_le_bytes(*b"main"),0]);
            // Reflection requires one memory model even for a descriptor-free
            // structural fixture. The old fixture predated that requirement.
            assert!(retail_module(&w,model,None).is_err());
            op(&mut w,14,&[0,1]);
            assert!(!retail_module(&w,model,None).unwrap());
            op(&mut w,21,&[5,32,0]);
            op(&mut w,30,&[2,5,5]);op(&mut w,32,&[3,12,2]);op(&mut w,59,&[3,4,12]);
            op(&mut w,71,&[4,33,7]);op(&mut w,71,&[4,34,1]);
            assert!(retail_module(&w,model,Some((1,7))).is_err());
            op(&mut w,71,&[2,2]); // Block, required for StorageBuffer.
            assert!(retail_module(&w,model,Some((1,7))).is_err());
            op(&mut w,72,&[2,0,24]);
            assert!(retail_module(&w,model,Some((1,7))).is_err());
            let mut variable=w.clone();op(&mut variable,71,&[4,24]);
            assert!(retail_module(&variable,model,Some((1,7))).unwrap());
            op(&mut w,72,&[2,1,24]);
            assert!(retail_module(&w,model,Some((1,7))).unwrap());
            assert!(retail_module(&w,model,Some((1,8))).is_err());
            assert!(retail_module(&w,model,None).is_err());
        }
    }
    #[test]fn retail_root_buffer_ranges(){
        assert!(retail_srv_range(256,64,320,256,1024).is_ok());
        for (off,n,size,align,limit) in [(256,68,320,256,1024),(257,4,320,256,1024),(0,0,320,256,1024),
            (0,64,320,0,1024),(0,64,320,256,32),(u64::MAX-3,8,u64::MAX,4,1024)]{
            assert!(retail_srv_range(off,n,size,align,limit).is_err());
        }
    }
}

/// Synthetic native descriptor execution control. The original guest
/// root-data ABI is not inferred from these independently authored shaders.
#[cfg(test)]
pub(crate) fn qualify_graphics_heap_native(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,
    family:u32,queue:vk::Queue)->Result<()>{
    qualify_graphics_heap_mode(instance,physical,d,family,queue,false)?;
    qualify_graphics_heap_mode(instance,physical,d,family,queue,true)
}
#[cfg(test)]
fn qualify_graphics_heap_mode(instance:&Instance,physical:vk::PhysicalDevice,d:&Device,
    family:u32,queue:vk::Queue,split:bool)->Result<()>{
    use crate::{descriptor::{GraphicsHeapPlan,GraphicsHeapLimits},shader_reflection::SampledBank,
        retail_vk_descriptor::{GraphicsHeapLayout,GraphicsView,HeapResolved,HeapSource}};
    use std::{io::Write,process::{Command,Stdio},sync::Arc};
    fn compile(stage:&str,source:&[u8])->Result<Vec<u32>>{
        let mut child=Command::new("glslc").args([format!("-fshader-stage={stage}"),"--target-env=vulkan1.2".into(),"-o".into(),"-".into(),"-".into()])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        child.stdin.take().ok_or("missing compiler stdin")?.write_all(source)?;
        let out=child.wait_with_output()?;
        if !out.status.success(){return Err("graphics heap control compiler".into());}
        Ok(ash::util::read_spv(&mut std::io::Cursor::new(out.stdout))?)
    }
    let vs=compile("vertex",if split{br#"#version 450
layout(push_constant,std430) uniform Words {uint words[32];} vpc;
layout(set=1,binding=0,std140) uniform Tail {uint lo;uint hi;uint codeLo;uint codeHi;} vtail;
layout(location=0) flat out float alpha;
void main(){vec2 xy=vec2((gl_VertexIndex<<1)&2,gl_VertexIndex&2);
gl_Position=vec4(xy*2.0-1.0,0.0,1.0);
alpha=float(vpc.words[0]+vtail.lo)/255.0;}
"#}else{br#"#version 450
void main(){vec2 xy=vec2((gl_VertexIndex<<1)&2,gl_VertexIndex&2);
gl_Position=vec4(xy*2.0-1.0,0.0,1.0);}
"#})?;
    let vs=if split{
        let reads=crate::shader_reflection::graphics_argument_reads(&vs,0)?;
        if reads.mask&(1|(1u64<<32))!=(1|(1u64<<32)){return Err("vertex argument inventory control".into());}
        let lowered=crate::shader_reflection::lower_split_vertex_arguments(&vs)?;
        let mut validator=Command::new("spirv-val").args(["--target-env","vulkan1.2","-"])
            .stdin(Stdio::piped()).spawn()?;
        let bytes:Vec<_>=lowered.iter().flat_map(|w|w.to_le_bytes()).collect();
        validator.stdin.take().ok_or("missing validator stdin")?.write_all(&bytes)?;
        if !validator.wait()?.success(){return Err("split vertex independent validation failed".into());}
        lowered
    }else{vs};
    let source=r#"#version 450
layout(set=0,binding=16) uniform texture2D images[2];
layout(set=0,binding=1) uniform sampler samplers[2];
layout(set=0,binding=2,std430) readonly buffer Lookup {uint words[];} table;
layout(set=1,binding=0,std140) uniform Tail {uvec4 words;} tail;
layout(push_constant,std430) uniform Push {uint words[32];} pc;
layout(location=0) out vec4 color;
uint lookup(uint key[8]){
uint h=2166136261u;
for(int j=0;j<8;j++)h=(h^key[j])*16777619u;
uint idx=0u;
for(uint j=0u;j<8u;j++){uint at=1u+((h+j)&table.words[0])*10u;bool same=true;
for(uint k=0u;k<8u;k++)same=same&&(key[k]==table.words[at+k]);
if(same){idx=table.words[at+8u];break;}}
return idx;
}
void main(){
uint idx=lookup(uint[8](1u,2u,3u,4u,0u,0u,0u,0u));
uint smp=lookup(uint[8](146u,0u,603979776u,0u,0xffffffffu,0xffffffffu,0xffffffffu,0xffffffffu));
float red=(idx==1u&&smp==1u)?textureLod(sampler2D(images[1],samplers[1]),vec2(1.5),0.0).r:0.0;
color=vec4(red,float(pc.words[0])/255.0,float(tail.words.x)/255.0,1.0);}
"#;
    let ps_source=if split{source.replace("layout(location=0) out vec4 color;","layout(location=0) flat in float alpha;\nlayout(location=0) out vec4 color;")
        .replace("float(tail.words.x)/255.0,1.0","float(tail.words.x)/255.0,alpha")}else{source.to_owned()};
    let ps=compile("fragment",ps_source.as_bytes())?;
    let reads=crate::shader_reflection::graphics_argument_reads(&ps,4)?;
    // Literal/ID collisions can conservatively enlarge this mask; the
    // real GLSL control must at least retain both independently used words.
    if reads.mask&(1|(1u64<<32))!=(1|(1u64<<32)){return Err("fragment argument inventory control".into());}
    let limits=unsafe{instance.get_physical_device_properties(physical)}.limits;
    let memory=unsafe{instance.get_physical_device_memory_properties(physical)};
    let caps=memory.memory_heaps[..memory.memory_heap_count as usize].iter().map(|h|h.size.min(4*1024*1024)).collect();
    let mut r=Resources::new(d,memory,HeapLimits::new(caps),PlacementMode::Default);
    let bank=SampledBank{binding:16,arrayed:false,scalar:1};
    let key=[1,2,3,4,0,0,0,0];let sampler_key=[146,0,(1<<26)|(1<<29),0];
    let plan=GraphicsHeapPlan::new(&[bank],&[(key,bank)],&[sampler_key],
        GraphicsHeapLimits{per_bank:2,total_sampled:2,samplers:2})?;
    let bindless=if split{Some(BindlessRetailRaster::new(instance,physical,d,None,&vs,&ps,&plan,
        RetailRasterKey{depth_clip:true,..RetailRasterKey::legacy(28,0)},None,None,&[],Default::default())?)}else{None};
    let layout=if let Some(b)=&bindless{b.layout.clone()}else{unsafe{GraphicsHeapLayout::new(d,&plan,&limits)?}};
    let pipeline=if split{vk::Pipeline::null()}else{make_graphics_modules(&mut r,layout.pipeline_layout(),&vs,&ps,15,false)?};
    let lookup_data=plan.lookup.bytes();
    let lookup=r.staging_usage(lookup_data.len() as u64,vk::BufferUsageFlags::STORAGE_BUFFER)?;
    let tails=[r.staging_usage(16,vk::BufferUsageFlags::UNIFORM_BUFFER)?,
        r.staging_usage(16,vk::BufferUsageFlags::UNIFORM_BUFFER)?];
    let vertex_words=if split{Some([r.staging_usage(128,vk::BufferUsageFlags::STORAGE_BUFFER)?,
        r.staging_usage(128,vk::BufferUsageFlags::STORAGE_BUFFER)?])}else{None};
    let vertex_tails=if split{Some([r.staging_usage(16,vk::BufferUsageFlags::UNIFORM_BUFFER)?,
        r.staging_usage(16,vk::BufferUsageFlags::UNIFORM_BUFFER)?])}else{None};
    let readback=r.staging(128)?;
    let upload=|buffer:&Buffer,data:&[u8]|->Result<()>{
        unsafe{let ptr=d.map_memory(buffer.memory,0,data.len() as u64,vk::MemoryMapFlags::empty())?;
            std::ptr::copy_nonoverlapping(data.as_ptr(),ptr.cast::<u8>(),data.len());d.unmap_memory(buffer.memory);}
        Ok(())
    };
    upload(&lookup,&lookup_data)?;
    for (tail,value) in tails.iter().zip([32u32,224]) {
        let bytes:Vec<_>=[value,0,0,0].into_iter().flat_map(u32::to_le_bytes).collect();upload(tail,&bytes)?;
    }
    if let (Some(words),Some(tails))=(&vertex_words,&vertex_tails){
        for i in 0..2{
            let mut payload=crate::rootsig::GraphicsAbiPayload{push:[0;32],tail:[0;4]};
            payload.push[0]=[17,35][i];payload.tail[0]=[79,125][i];
            upload(&words[i],&payload.push_bytes())?;upload(&tails[i],&payload.tail_bytes())?;
        }
    }
    let sources=make_persistent_images(&mut r,instance,physical,
        &BTreeMap::from([(1,ImageDesc::new(1,1,1,1)?),(2,ImageDesc::new(1,1,1,1)?)]),&BTreeSet::from([1,2]))?;
    let mut views=Vec::new();
    for id in [1,2]{views.push(persistent_view(&mut r,sources[&id],Subresource{id,mip:0,layer:0},Format::Rgba8)?);}
    let physical_sampler=crate::retail_compute::NativeSampler::from_physical_graphics(d,sampler_key,false,&limits)?;
    let sampler=physical_sampler.handle;
    assert!(!physical_sampler.linear);
    assert!(crate::retail_compute::NativeSampler::from_physical_graphics(d,[146,0,0,0],false,&limits).is_err());
    let targets=[r.color_image(4,4)?,r.color_image(4,4)?];
    let mut batches=Vec::new();
    // In this synchronous fixture Resources owns every native handle for
    // both batches through queue idle. Production must supply real pins.
    for (i,green) in [64u32,192].into_iter().enumerate(){
        let mut push=[0u32;32];push[0]=green;
        let resolve=|source|->Option<HeapResolved<()>>{
            let view=match source{
                HeapSource::Image{bank:b,key:k} if b==bank=>GraphicsView::Image{
                    view:if k==Some(key){views[1]}else if k.is_none(){views[0]}else{return None;},
                    layout:vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,usage:vk::ImageUsageFlags::SAMPLED},
                HeapSource::Sampler{key:k} if k.is_none()||k==Some(sampler_key)=>GraphicsView::Sampler(sampler),
                HeapSource::Lookup=>GraphicsView::Buffer{buffer:lookup.handle,offset:0,bytes:lookup.size,
                    buffer_bytes:lookup.size,usage:vk::BufferUsageFlags::STORAGE_BUFFER},
                HeapSource::UniformTail=>GraphicsView::Buffer{buffer:tails[i].handle,offset:0,bytes:16,
                    buffer_bytes:16,usage:vk::BufferUsageFlags::UNIFORM_BUFFER},
                HeapSource::VertexWords=>GraphicsView::Buffer{buffer:vertex_words.as_ref()?[i].handle,
                    offset:0,bytes:128,buffer_bytes:128,usage:vk::BufferUsageFlags::STORAGE_BUFFER},
                HeapSource::VertexTail=>GraphicsView::Buffer{buffer:vertex_tails.as_ref()?[i].handle,
                    offset:0,bytes:16,buffer_bytes:16,usage:vk::BufferUsageFlags::UNIFORM_BUFFER},
                _=>return None,
            };
            Some(HeapResolved{view,pin:Arc::new(())})
        };
        assert!(unsafe{layout.allocate(&plan,push,|s|if matches!(s,HeapSource::Image{key:None,..}){None}else{resolve(s)})}.is_err());
        batches.push(unsafe{layout.allocate(&plan,push,resolve)?});
    }
    r.command_pool=unsafe{d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family),None)?};
    let cb=unsafe{d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(r.command_pool)
        .level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1))?}[0];
    unsafe{d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default())?;}
    global_barrier(d,cb);
    for id in [1,2]{
        let sub=Subresource{id,mip:0,layer:0};
        transition_subresource(d,cb,sources[&id],sub,State::Undefined,State::TransferDst);
        unsafe{d.cmd_clear_color_image(cb,sources[&id],vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &vk::ClearColorValue{float32:[if id==2{1.0}else{0.0},0.,0.,1.]},&[sub_range(sub)]);}
        transition_subresource(d,cb,sources[&id],sub,State::TransferDst,State::Sampled);
    }
    let sub=Subresource{id:0,mip:0,layer:0};
    for (i,((image,view),batch)) in targets.into_iter().zip(&batches).enumerate(){
        transition_subresource(d,cb,image,sub,State::Undefined,State::Color);
        if let Some(b)=&bindless{
            unsafe{b.record(cb,batch,&[(view,false)],4,4,&[],None,3,1,0,0,None,None)?;}
        }else{
            unsafe{batch.bind(cb);}
            draw_persistent_view(d,cb,view,pipeline,layout.pipeline_layout(),4,4,
                DrawRect{x:0,y:0,width:4,height:4},&[],false,false,false,true);
        }
        transition_subresource(d,cb,image,sub,State::Color,State::TransferSrc);
        let copy=[vk::BufferImageCopy::default().buffer_offset(i as u64*64)
            .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1))
            .image_extent(vk::Extent3D{width:4,height:4,depth:1})];
        unsafe{d.cmd_copy_image_to_buffer(cb,image,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,readback.handle,&copy);}
    }
    global_barrier(d,cb);
    unsafe{
        d.end_command_buffer(cb)?;
        let commands=[cb];let submits=[vk::SubmitInfo::default().command_buffers(&commands)];
        r.submitted=true;
        let submission=d.queue_submit(queue,&submits,vk::Fence::null()).and_then(|_|d.queue_wait_idle(queue));
        if let Err(e)=submission{let _=d.device_wait_idle();return Err(e.into());}
        r.submitted=false;
        let ptr=d.map_memory(readback.memory,0,128,vk::MemoryMapFlags::empty())?;
        let valid=std::slice::from_raw_parts(ptr.cast::<u8>(),128).chunks_exact(4).enumerate()
            .all(|(i,p)|p==if i<16{[255,64,32,if split{96}else{255}]}else{[255,192,224,if split{160}else{255}]});
        d.unmap_memory(readback.memory);
        if !valid{return Err("graphics heap native readback mismatch".into());}
    }
    if split{
        println!("V07 GRAPHICS_BINDLESS_RETAIL_RECORDER PASS draws=2 pixels=32 normalized_pso=1");
        println!("V07 GRAPHICS_PHYSICAL_SAMPLER PASS lookup=1 decoded=1 clamp_sampling=1 invalid_rejected=1");
        println!("V07 GRAPHICS_VERTEX_LOWERING PASS independent_spirv_validation=1 pixel_readback=1");
        println!("V07 GRAPHICS_HEAP_SPLIT PASS draws=2 pixels=32 independent_stage_words=1 independent_stage_tail=1");
    }
    else{println!("V07 GRAPHICS_HEAP_NATIVE PASS draws=2 pixels=32 lookup=1 immutable_push_tail=1 missing_rejected=2");}
    Ok(())
}

// Synthetic compute qualification only. The production writer boundary lives
// in persistent.rs. No guest shader module or untrusted descriptor is accepted.
#[cfg(test)]
pub(crate) struct DepthPlaneWriteControl<'a>{
    resources:Resources<'a>,
    layout:vk::PipelineLayout,
    pipeline:vk::Pipeline,
    set:vk::DescriptorSet,
    push:[u8;8],
    groups:u32,
}
#[cfg(test)]
impl<'a> DepthPlaneWriteControl<'a>{
    pub(crate) fn new(d:&'a Device,props:vk::PhysicalDeviceMemoryProperties,
        limits:&vk::PhysicalDeviceLimits,words:&[u32],buffer:vk::Buffer,bytes:u64,count:u32,pattern:u32)->Result<Self>{
        let groups=count.div_ceil(64);
        if buffer==vk::Buffer::null()||count==0||bytes%4!=0||
            u64::from(count)*4>bytes||bytes>u64::from(limits.max_storage_buffer_range)||
            limits.max_compute_work_group_invocations<64||limits.max_compute_work_group_size[0]<64||
            groups>limits.max_compute_work_group_count[0]{return Err("depth storage control limits".into());}
        let mut r=Resources::new(d,props,HeapLimits::new(vec![]),PlacementMode::Staged);
        let bindings=[vk::DescriptorSetLayoutBinding::default().binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::COMPUTE)];
        let set_layout=unsafe{d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),None)?};
        r.set_layouts.push(set_layout);
        let sizes=[vk::DescriptorPoolSize::default().ty(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1)];
        r.descriptor_pool=unsafe{d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),None)?};
        let ls=[set_layout];
        let set=unsafe{d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(r.descriptor_pool).set_layouts(&ls))?}[0];
        let bi=[vk::DescriptorBufferInfo::default().buffer(buffer).offset(0).range(bytes)];
        let writes=[vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&bi)];
        unsafe{d.update_descriptor_sets(&writes,&[]);}
        let ranges=[vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::COMPUTE).offset(0).size(8)];
        let layout=r.layout(&ls,&ranges)?;
        let module=r.shader(words)?;
        let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
        let infos=[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)];
        let pipeline=r.save_pipeline(unsafe{d.create_compute_pipelines(vk::PipelineCache::null(),&infos,None)})?;
        let mut push=[0;8];push[..4].copy_from_slice(&count.to_le_bytes());push[4..].copy_from_slice(&pattern.to_le_bytes());
        Ok(Self{resources:r,layout,pipeline,set,push,groups})
    }
    pub(crate) fn record(&mut self,d:&Device,cb:vk::CommandBuffer){
        // Even a failed submit retains the descriptor and pipeline until
        // Resources observes device idle at destruction.
        self.resources.submitted=true;
        unsafe{
            d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,self.pipeline);
            d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::COMPUTE,self.layout,0,&[self.set],&[]);
            d.cmd_push_constants(cb,self.layout,vk::ShaderStageFlags::COMPUTE,0,&self.push);
            d.cmd_dispatch(cb,self.groups,1,1);
        }
    }
}
