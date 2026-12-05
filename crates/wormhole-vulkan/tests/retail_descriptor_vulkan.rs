// SPDX-License-Identifier: GPL-3.0-only
//! Real software-Vulkan dispatch with four descriptor classes and array layers.
//! No title binaries or captured shader modules are used.
use ash::{vk,Device,Entry,Instance};
use std::ffi::c_void;
use std::sync::{Arc,atomic::{AtomicUsize,Ordering}};
use wormhole_vulkan::retail_descriptor::{Binding,Dimension,Kind,Plan,Requirement,Resource,Shape,Source,View};
use wormhole_vulkan::retail_vk_descriptor::{Layout,NativeView,Resolved};

unsafe extern "system" fn debug(
    severity:vk::DebugUtilsMessageSeverityFlagsEXT,
    _:vk::DebugUtilsMessageTypeFlagsEXT,
    data:*const vk::DebugUtilsMessengerCallbackDataEXT<'_>,user:*mut c_void
)->vk::Bool32 {
    if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        unsafe { &*user.cast::<AtomicUsize>() }.fetch_add(1,Ordering::Relaxed);
        if !data.is_null() && !unsafe { (*data).p_message }.is_null() {
            eprintln!("retail descriptor validation: {:?}",unsafe { std::ffi::CStr::from_ptr((*data).p_message) });
        }
    }
    vk::FALSE
}
fn range(layer:u32,layers:u32)->vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR)
        .base_mip_level(0).level_count(1).base_array_layer(layer).layer_count(layers)
}
fn memory_type(props:&vk::PhysicalDeviceMemoryProperties,bits:u32,flags:vk::MemoryPropertyFlags)->u32 {
    (0..props.memory_type_count).find(|&i|bits&(1<<i)!=0 &&
        props.memory_types[i as usize].property_flags.contains(flags)).expect("memory type")
}
unsafe fn buffer(d:&Device,p:&vk::PhysicalDeviceMemoryProperties,size:u64,usage:vk::BufferUsageFlags)
    ->(vk::Buffer,vk::DeviceMemory) {
    let b=d.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE),None).unwrap();
    let r=d.get_buffer_memory_requirements(b);
    let m=d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(r.size)
        .memory_type_index(memory_type(p,r.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE|vk::MemoryPropertyFlags::HOST_COHERENT)),None).unwrap();
    d.bind_buffer_memory(b,m,0).unwrap();
    (b,m)
}
struct Resources {
    d:Device, image:vk::Image, imem:vk::DeviceMemory,
    input:vk::ImageView, output:vk::ImageView, sampler:vk::Sampler,
    uniform:vk::Buffer, umem:vk::DeviceMemory, read:vk::Buffer, rmem:vk::DeviceMemory,
}
impl Drop for Resources {
    fn drop(&mut self) { unsafe {
        self.d.destroy_sampler(self.sampler,None);
        self.d.destroy_image_view(self.input,None);
        self.d.destroy_image_view(self.output,None);
        self.d.destroy_image(self.image,None);
        self.d.free_memory(self.imem,None);
        self.d.destroy_buffer(self.uniform,None);
        self.d.free_memory(self.umem,None);
        self.d.destroy_buffer(self.read,None);
        self.d.free_memory(self.rmem,None);
    }}
}
unsafe fn transition(d:&Device,cb:vk::CommandBuffer,image:vk::Image,r:vk::ImageSubresourceRange,
    old:vk::ImageLayout,new:vk::ImageLayout,src:vk::PipelineStageFlags,dst:vk::PipelineStageFlags,
    src_access:vk::AccessFlags,dst_access:vk::AccessFlags) {
    let b=vk::ImageMemoryBarrier::default().image(image).subresource_range(r)
        .old_layout(old).new_layout(new).src_access_mask(src_access).dst_access_mask(dst_access)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
    d.cmd_pipeline_barrier(cb,src,dst,vk::DependencyFlags::empty(),&[],&[],&[b]);
}
fn id(id:u64)->Resource { Resource{id,generation:1} }
fn source(byte_offset:u32)->Source { Source::Table{root_parameter:0,byte_offset} }
fn binding(kind:Kind,register:u32)->Binding { Binding{set:1,register,kind} }

#[test]
#[ignore = "requires software Vulkan ICD, validation layer and compiled fixture"]
fn retail_descriptor_dispatch_readback() { unsafe {
    let path=std::env::var("WORMHOLE_RETAIL_DESCRIPTOR_TEST_SPV").expect("compiled fixture path");
    let bytes=std::fs::read(path).unwrap();
    assert_eq!(bytes.len()%4,0);
    let words:Vec<u32>=bytes.chunks_exact(4).map(|w|u32::from_le_bytes(w.try_into().unwrap())).collect();
    let entry=Entry::load().expect("Vulkan loader");
    let errors=AtomicUsize::new(0);
    let layers=[c"VK_LAYER_KHRONOS_validation".as_ptr()];
    let extensions=[ash::ext::debug_utils::NAME.as_ptr()];
    let app=vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_1);
    let mut debug_info=vk::DebugUtilsMessengerCreateInfoEXT::default()
        .message_severity(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR)
        .message_type(vk::DebugUtilsMessageTypeFlagsEXT::GENERAL|vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION|vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE)
        .pfn_user_callback(Some(debug)).user_data((&errors as *const AtomicUsize).cast_mut().cast());
    let instance:Instance=entry.create_instance(&vk::InstanceCreateInfo::default()
        .application_info(&app).enabled_layer_names(&layers).enabled_extension_names(&extensions)
        .push_next(&mut debug_info),None).unwrap();
    let debug_loader=ash::ext::debug_utils::Instance::new(&entry,&instance);
    let messenger=debug_loader.create_debug_utils_messenger(&debug_info,None).unwrap();
    let physical=instance.enumerate_physical_devices().unwrap().into_iter()
        .find(|&p|instance.get_physical_device_properties(p).device_type==vk::PhysicalDeviceType::CPU)
        .expect("software Vulkan CPU device");
    let props=instance.get_physical_device_properties(physical);
    let mem=instance.get_physical_device_memory_properties(physical);
    let family=instance.get_physical_device_queue_family_properties(physical).iter()
        .position(|q|q.queue_count>0 && q.queue_flags.contains(vk::QueueFlags::COMPUTE)).unwrap() as u32;
    let priorities=[1.0];
    let queues=[vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&priorities)];
    let d=instance.create_device(physical,&vk::DeviceCreateInfo::default().queue_create_infos(&queues),None).unwrap();
    let q=d.get_device_queue(family,0);
    let base=props.limits.min_uniform_buffer_offset_alignment.max(16);
    let (uniform,umem)=buffer(&d,&mem,base+16,vk::BufferUsageFlags::UNIFORM_BUFFER);
    let mapped=d.map_memory(umem,0,base+16,vk::MemoryMapFlags::empty()).unwrap().cast::<u8>();
    let constants=[0.25f32,0.5,0.75,1.0];
    std::ptr::copy_nonoverlapping(constants.as_ptr().cast::<u8>(),mapped.add(base as usize),16);
    d.unmap_memory(umem);
    let (read,rmem)=buffer(&d,&mem,256,vk::BufferUsageFlags::TRANSFER_DST);
    let format=vk::Format::R32G32B32A32_SFLOAT;
    let image=d.create_image(&vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D)
        .format(format).extent(vk::Extent3D{width:4,height:4,depth:1}).mip_levels(1).array_layers(2)
        .samples(vk::SampleCountFlags::TYPE_1).tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::SAMPLED|vk::ImageUsageFlags::STORAGE|
            vk::ImageUsageFlags::TRANSFER_DST|vk::ImageUsageFlags::TRANSFER_SRC)
        .sharing_mode(vk::SharingMode::EXCLUSIVE).initial_layout(vk::ImageLayout::UNDEFINED),None).unwrap();
    let req=d.get_image_memory_requirements(image);
    let imem=d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size)
        .memory_type_index(memory_type(&mem,req.memory_type_bits,vk::MemoryPropertyFlags::DEVICE_LOCAL)),None).unwrap();
    d.bind_image_memory(image,imem,0).unwrap();
    let view=|layer| d.create_image_view(&vk::ImageViewCreateInfo::default().image(image)
        .view_type(vk::ImageViewType::TYPE_2D_ARRAY).format(format)
        .subresource_range(range(layer,1)),None).unwrap();
    let input=view(0);
    let output=view(1);
    let sampler=d.create_sampler(&vk::SamplerCreateInfo::default().mag_filter(vk::Filter::NEAREST)
        .min_filter(vk::Filter::NEAREST).mipmap_mode(vk::SamplerMipmapMode::NEAREST)
        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
        .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE).max_lod(0.0),None).unwrap();
    let pins=Arc::new(Resources{d:d.clone(),image,imem,input,output,sampler,uniform,umem,read,rmem});
    let sampler_source=Source::StaticSampler{space:1,register:3};
    let plan=Plan::new(vec![
        Requirement{binding:binding(Kind::SampledImage,266),source:source(0),
            shape:Shape::Image{dimension:Dimension::D2,arrayed:true,storage_format:None}},
        Requirement{binding:binding(Kind::StorageImage,27),source:source(32),
            shape:Shape::Image{dimension:Dimension::D2,arrayed:true,storage_format:Some(format.as_raw() as u32)}},
        Requirement{binding:binding(Kind::UniformBuffer,27),source:source(96),shape:Shape::Uniform},
        Requirement{binding:binding(Kind::Sampler,3),source:sampler_source,shape:Shape::Sampler},
    ]).unwrap();
    let layout=Layout::new(&d,plan,&props.limits).unwrap();
    let image_view=|layer,writable|View::Image{resource:id(1),dimension:Dimension::D2,writable,arrayed:true,
        format:format.as_raw() as u32,first_mip:0,mips:1,total_mips:1,
        first_layer:layer,layers:1,total_layers:2};
    let batch=layout.allocate(1,|s|{
        let (view,native)=match s {
            Source::Table{byte_offset:0,..}=>(image_view(0,false),NativeView::Image(input)),
            Source::Table{byte_offset:32,..}=>(image_view(1,true),NativeView::Image(output)),
            Source::Table{byte_offset:96,..}=>(View::Uniform{resource:id(2),offset:0,bytes:16,resource_bytes:16},
                NativeView::Uniform{buffer:uniform,base,buffer_bytes:base+16}),
            Source::StaticSampler{..}=>(View::Sampler{resource:id(3)},NativeView::Sampler(sampler)),
            _=>return None,
        };
        Some(Resolved{view,native,pin:Arc::clone(&pins)})
    }).unwrap();
    assert_eq!(batch.snapshot().writes().len(),4);
    let module=d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words),None).unwrap();
    let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE)
        .module(module).name(c"main");
    let pipeline=d.create_compute_pipelines(vk::PipelineCache::null(),
        &[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout.pipeline_layout())],None).unwrap()[0];
    d.destroy_shader_module(module,None);
    let pool=d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family),None).unwrap();
    let cb=d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default()
        .command_pool(pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1)).unwrap()[0];
    d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default()
        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).unwrap();
    transition(&d,cb,image,range(0,2),vk::ImageLayout::UNDEFINED,vk::ImageLayout::GENERAL,
        vk::PipelineStageFlags::TOP_OF_PIPE,vk::PipelineStageFlags::TRANSFER,
        vk::AccessFlags::empty(),vk::AccessFlags::TRANSFER_WRITE);
    d.cmd_clear_color_image(cb,image,vk::ImageLayout::GENERAL,
        &vk::ClearColorValue{float32:[0.125,0.25,0.125,0.0]},&[range(0,1)]);
    transition(&d,cb,image,range(0,2),vk::ImageLayout::GENERAL,vk::ImageLayout::GENERAL,
        vk::PipelineStageFlags::TRANSFER,vk::PipelineStageFlags::COMPUTE_SHADER,
        vk::AccessFlags::TRANSFER_WRITE,vk::AccessFlags::SHADER_READ|vk::AccessFlags::SHADER_WRITE);
    d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,pipeline);
    batch.bind(cb);
    d.cmd_dispatch(cb,1,1,1);
    transition(&d,cb,image,range(1,1),vk::ImageLayout::GENERAL,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        vk::PipelineStageFlags::COMPUTE_SHADER,vk::PipelineStageFlags::TRANSFER,
        vk::AccessFlags::SHADER_WRITE,vk::AccessFlags::TRANSFER_READ);
    let copy=vk::BufferImageCopy::default()
        .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR)
            .mip_level(0).base_array_layer(1).layer_count(1))
        .image_extent(vk::Extent3D{width:4,height:4,depth:1});
    d.cmd_copy_image_to_buffer(cb,image,vk::ImageLayout::TRANSFER_SRC_OPTIMAL,read,&[copy]);
    let barrier=vk::BufferMemoryBarrier::default().buffer(read).offset(0).size(256)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE).dst_access_mask(vk::AccessFlags::HOST_READ);
    d.cmd_pipeline_barrier(cb,vk::PipelineStageFlags::TRANSFER,vk::PipelineStageFlags::HOST,
        vk::DependencyFlags::empty(),&[],&[barrier],&[]);
    d.end_command_buffer(cb).unwrap();
    drop(pins); // the descriptor batch owns the last external resource pins
    let buffers=[cb];
    d.queue_submit(q,&[vk::SubmitInfo::default().command_buffers(&buffers)],vk::Fence::null()).unwrap();
    d.queue_wait_idle(q).unwrap();
    let mapped=d.map_memory(rmem,0,256,vk::MemoryMapFlags::empty()).unwrap().cast::<f32>();
    let actual=std::slice::from_raw_parts(mapped,64).to_vec();
    d.unmap_memory(rmem);
    d.destroy_command_pool(pool,None);
    d.destroy_pipeline(pipeline,None);
    drop(layout);
    drop(batch);
    d.destroy_device(None);
    debug_loader.destroy_debug_utils_messenger(messenger,None);
    instance.destroy_instance(None);
    for pixel in actual.chunks_exact(4) {
        assert_eq!(pixel,&[0.375,0.75,0.875,1.0]);
    }
    assert_eq!(errors.load(Ordering::Relaxed),0,"Vulkan validation errors");
    println!("V07_DESCRIPTOR_DISPATCH_READBACK=PASS pixels=16 classes=4");
}}
