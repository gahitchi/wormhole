// SPDX-License-Identifier: GPL-3.0-only
//! Bounded native acceleration-structure construction on caller-owned Vulkan
//! buffers. No guest shader substitution, traversal or cooked BVH support.
use ash::{vk,Device,Instance};
use std::ffi::CStr;
use crate::persistent::Error;
type Result<T> = std::result::Result<T,Error>;
const MAX_PRIMITIVES:u32=1<<20;
const MAX_BYTES:u64=1024*1024*1024;
fn align(n:u64,a:u64)->Result<u64>{
    if !a.is_power_of_two(){return Err(Error::Invalid);}
    Ok(n.checked_add(a-1).ok_or(Error::Limit)?&!(a-1))
}
pub(crate) fn vertex_bytes(count:u32,stride:u64)->Result<u64>{
    if count==0||count>MAX_PRIMITIVES||!(12..=2048).contains(&stride)||stride%4!=0{return Err(Error::Invalid);}
    (u64::from(count)*3-1).checked_mul(stride).and_then(|v|v.checked_add(12)).filter(|&v|v<=MAX_BYTES).ok_or(Error::Limit)
}
pub(crate) fn available(instance:&Instance,physical:vk::PhysicalDevice)->std::result::Result<bool,vk::Result>{
    let extensions=unsafe{instance.enumerate_device_extension_properties(physical)?};
    for name in [ash::khr::acceleration_structure::NAME,ash::khr::deferred_host_operations::NAME]{
        if !extensions.iter().any(|e|unsafe{CStr::from_ptr(e.extension_name.as_ptr())}==name){return Ok(false);}
    }
    let mut as_feature=vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
    let mut bda=vk::PhysicalDeviceBufferDeviceAddressFeatures::default();
    {let mut f=vk::PhysicalDeviceFeatures2::default().push_next(&mut as_feature).push_next(&mut bda);
     unsafe{instance.get_physical_device_features2(physical,&mut f);}}
    let format=unsafe{instance.get_physical_device_format_properties(physical,vk::Format::R32G32B32_SFLOAT)};
    Ok(as_feature.acceleration_structure==vk::TRUE&&bda.buffer_device_address==vk::TRUE&&
       format.buffer_features.contains(vk::FormatFeatureFlags::ACCELERATION_STRUCTURE_VERTEX_BUFFER_KHR))
}
#[derive(Clone,Copy)]
pub(crate) struct Sizes{pub result:u64,pub scratch:u64,raw_result:u64,raw_scratch:u64}
#[derive(Clone,Copy)]
pub(crate) struct Range{pub buffer:vk::Buffer,pub address:u64,pub bytes:u64}
#[derive(Clone)]
pub(crate) struct NativeBuilder{loader:ash::khr::acceleration_structure::Device,alignment:u64,max_primitives:u64}
pub(crate) struct NativeBlas{loader:ash::khr::acceleration_structure::Device,handle:vk::AccelerationStructureKHR}
impl Drop for NativeBlas{fn drop(&mut self){unsafe{self.loader.destroy_acceleration_structure(self.handle,None);}}}
struct Query{device:Device,pool:vk::QueryPool}
impl Drop for Query{fn drop(&mut self){unsafe{self.device.destroy_query_pool(self.pool,None);}}}
pub(crate) struct Prepared{blas:NativeBlas,query:Query,vertex:u64,scratch:u64,count:u32,stride:u64,sizes:Sizes}
fn geometry(vertex:u64,count:u32,stride:u64)->vk::AccelerationStructureGeometryKHR<'static>{
    geometry_profile(vertex,count,stride,true)
}
fn geometry_profile(vertex:u64,count:u32,stride:u64,opaque:bool)->vk::AccelerationStructureGeometryKHR<'static>{
    let triangles=vk::AccelerationStructureGeometryTrianglesDataKHR::default()
        .vertex_format(vk::Format::R32G32B32_SFLOAT)
        .vertex_data(vk::DeviceOrHostAddressConstKHR{device_address:vertex})
        .vertex_stride(stride).max_vertex(count*3-1).index_type(vk::IndexType::NONE_KHR);
    vk::AccelerationStructureGeometryKHR::default().geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .geometry(vk::AccelerationStructureGeometryDataKHR{triangles}).flags(if opaque{vk::GeometryFlagsKHR::OPAQUE}else{vk::GeometryFlagsKHR::empty()})
}
fn info<'a>(g:&'a [vk::AccelerationStructureGeometryKHR<'a>])->vk::AccelerationStructureBuildGeometryInfoKHR<'a>{
    vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE|vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD).geometries(g)
}
impl NativeBuilder{
    pub(crate) fn new(instance:&Instance,physical:vk::PhysicalDevice,device:&Device)->Result<Self>{
        if !available(instance,physical)?{return Err(Error::Invalid);}
        let mut p=vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
        {let mut props=vk::PhysicalDeviceProperties2::default().push_next(&mut p);
         unsafe{instance.get_physical_device_properties2(physical,&mut props);}}
        let alignment=u64::from(p.min_acceleration_structure_scratch_offset_alignment);
        if !alignment.is_power_of_two()||p.max_geometry_count==0||p.max_primitive_count==0{return Err(Error::Backend);}
        println!("V07 NATIVE_AS_CAPS scratch_alignment={alignment} max_primitives={}",p.max_primitive_count);
        Ok(Self{loader:ash::khr::acceleration_structure::Device::new(instance,device),alignment,max_primitives:p.max_primitive_count})
    }
    pub(crate) fn sizes(&self,count:u32,stride:u64)->Result<Sizes>{
        self.sizes_for(count,stride,6,true)
    }
    pub(crate) fn sizes_for(&self,count:u32,stride:u64,flags:u32,opaque:bool)->Result<Sizes>{
        vertex_bytes(count,stride)?;
        // Static BLAS only. Update, serialization and nonstandard flags are rejected.
        if flags&!30!=0||flags&12==12{return Err(Error::Invalid);}
        if u64::from(count)>self.max_primitives{return Err(Error::Limit);}
        let mut native=vk::BuildAccelerationStructureFlagsKHR::empty();
        if flags&2!=0{native|=vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION;}
        if flags&4!=0{native|=vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE;}
        if flags&8!=0{native|=vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_BUILD;}
        if flags&16!=0{native|=vk::BuildAccelerationStructureFlagsKHR::LOW_MEMORY;}
        let g=[geometry_profile(0,count,stride,opaque)];let b=info(&g).flags(native);
        let mut sizes=vk::AccelerationStructureBuildSizesInfoKHR::default();
        unsafe{self.loader.get_acceleration_structure_build_sizes(vk::AccelerationStructureBuildTypeKHR::DEVICE,&b,&[count],&mut sizes);}
        let raw_result=sizes.acceleration_structure_size;let raw_scratch=sizes.build_scratch_size;
        if raw_result==0||raw_scratch==0{return Err(Error::Backend);}
        let result=align(raw_result,256)?;
        let scratch=align(raw_scratch.checked_add(self.alignment-1).ok_or(Error::Limit)?,4)?;
        if result>MAX_BYTES||scratch>MAX_BYTES{return Err(Error::Limit);}
        Ok(Sizes{result,scratch,raw_result,raw_scratch})
    }
    pub(crate) fn prepare(&self,device:&Device,v:Range,r:Range,s:Range,count:u32,stride:u64,sizes:Sizes)->Result<Prepared>{
        // The sizes are derived internally from precisely the same profile.
        if v.buffer==r.buffer||v.buffer==s.buffer||r.buffer==s.buffer||
           v.address==0||v.address%4!=0||vertex_bytes(count,stride)?>v.bytes||
           r.bytes<sizes.result||s.bytes<sizes.scratch||s.address==0{return Err(Error::Invalid);}
        let scratch=align(s.address,self.alignment)?;
        if scratch.checked_sub(s.address).and_then(|n|n.checked_add(sizes.raw_scratch)).is_none_or(|n|n>s.bytes){return Err(Error::Invalid);}
        let create=vk::AccelerationStructureCreateInfoKHR::default().buffer(r.buffer).offset(0).size(sizes.raw_result).ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL);
        let handle=unsafe{self.loader.create_acceleration_structure(&create,None)?};
        let blas=NativeBlas{loader:self.loader.clone(),handle};
        let pool=unsafe{device.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR).query_count(1),None)?};
        Ok(Prepared{blas,query:Query{device:device.clone(),pool},vertex:v.address,scratch,count,stride,sizes})
    }
}
impl Prepared{
    pub(crate) fn record(&self,d:&Device,cb:vk::CommandBuffer){
        let g=[geometry(self.vertex,self.count,self.stride)];
        let b=info(&g).dst_acceleration_structure(self.blas.handle).scratch_data(vk::DeviceOrHostAddressKHR{device_address:self.scratch});
        let ranges=[vk::AccelerationStructureBuildRangeInfoKHR{primitive_count:self.count,primitive_offset:0,first_vertex:0,transform_offset:0}];
        unsafe{
            d.cmd_reset_query_pool(cb,self.query.pool,0,1);
            self.blas.loader.cmd_build_acceleration_structures(cb,&[b],&[&ranges]);
            let barrier=[vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_BUILD_KHR)
                .src_access_mask(vk::AccessFlags2::ACCELERATION_STRUCTURE_WRITE_KHR)
                .dst_stage_mask(vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_BUILD_KHR)
                .dst_access_mask(vk::AccessFlags2::ACCELERATION_STRUCTURE_READ_KHR)];
            d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barrier));
            self.blas.loader.cmd_write_acceleration_structures_properties(cb,&[self.blas.handle],vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR,self.query.pool,0);
        }
    }
    // Called only after the actual persistent queue timeline has retired.
    pub(crate) fn finish(self,d:&Device)->Result<(NativeBlas,u64)>{
        let mut size=[0u64;1];
        unsafe{d.get_query_pool_results(self.query.pool,0,&mut size,vk::QueryResultFlags::TYPE_64)?;}
        let address=unsafe{self.blas.loader.get_acceleration_structure_device_address(&vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(self.blas.handle))};
        if address==0||size[0]==0||size[0]>self.sizes.result{return Err(Error::Backend);}
        Ok((self.blas,size[0]))
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn checked_geometry_bounds(){
        assert_eq!(vertex_bytes(1,12).unwrap(),36);
        assert_eq!(vertex_bytes(2,16).unwrap(),92);
        assert!(vertex_bytes(0,12).is_err());assert!(vertex_bytes(1,8).is_err());
        assert!(vertex_bytes(1,13).is_err());assert!(vertex_bytes(u32::MAX,12).is_err());
        assert_eq!(align(257,256).unwrap(),512);assert!(align(u64::MAX,256).is_err());
    }
}
