// SPDX-License-Identifier: GPL-3.0-only
//! V06C: bounded persistent coherent buffers on one Vulkan device.
//! The buffer API is independent of the batch-local V04 fixture handles.
use ash::{vk,Device,Instance};
use std::collections::BTreeMap;
pub(crate) const MAX_BYTES:u64=16*1024*1024;
const MAX_ALLOCATED:u64=64*1024*1024;
#[derive(Debug)]
pub(crate) enum Error{Invalid,Limit,Backend}
type Result<T>=std::result::Result<T,Error>;
impl From<vk::Result> for Error{fn from(e:vk::Result)->Self{eprintln!("V06C Vulkan error: {e:?}");Self::Backend}}
struct Buffer{handle:vk::Buffer,memory:vk::DeviceMemory,size:u64,allocated:u64}
pub(crate) struct Store{
    device:Device,props:vk::PhysicalDeviceMemoryProperties,
    queue:vk::Queue,timeline:vk::Semaphore,pool:vk::CommandPool,cb:vk::CommandBuffer,
    live:BTreeMap<u64,Buffer>,next:u64,logical:u64,allocated:u64,max_count:usize,
}
impl Store{
    pub(crate) fn new(instance:&Instance,device:&Device,physical:vk::PhysicalDevice,family:u32,queue:vk::Queue,timeline:vk::Semaphore)->Result<Self>{
        let props=unsafe{instance.get_physical_device_memory_properties(physical)};
        let max_count=unsafe{instance.get_physical_device_properties(physical)}.limits.max_memory_allocation_count.min(64) as usize;
        let pool=unsafe{device.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family).flags(vk::CommandPoolCreateFlags::TRANSIENT),None)?};
        let cb=match unsafe{device.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1))}{
            Ok(v)=>v[0],Err(e)=>{unsafe{device.destroy_command_pool(pool,None)};return Err(e.into());}
        };
        Ok(Self{device:device.clone(),props,queue,timeline,pool,cb,live:BTreeMap::new(),next:1,logical:0,allocated:0,max_count})
    }
    pub(crate) fn create(&mut self,size:u64)->Result<u64>{
        if size==0||size%4!=0{return Err(Error::Invalid);}
        if size>MAX_BYTES||self.logical.checked_add(size).ok_or(Error::Limit)?>MAX_BYTES||self.live.len()>=self.max_count{return Err(Error::Limit);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let d=&self.device;
        let handle=unsafe{d.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(vk::BufferUsageFlags::TRANSFER_SRC|vk::BufferUsageFlags::TRANSFER_DST).sharing_mode(vk::SharingMode::EXCLUSIVE),None)?};
        let mut memory=vk::DeviceMemory::null();
        let result=(||->Result<u64>{
            let mut dedicated=vk::MemoryDedicatedRequirements::default();
            let req={
                let mut out=vk::MemoryRequirements2::default().push_next(&mut dedicated);
                unsafe{d.get_buffer_memory_requirements2(&vk::BufferMemoryRequirementsInfo2::default().buffer(handle),&mut out);}
                out.memory_requirements
            };
            if self.allocated.checked_add(req.size).ok_or(Error::Limit)?>MAX_ALLOCATED{return Err(Error::Limit);}
            let flags=vk::MemoryPropertyFlags::HOST_VISIBLE|vk::MemoryPropertyFlags::HOST_COHERENT;
            let ty=(0..self.props.memory_type_count).find(|&i|req.memory_type_bits&(1<<i)!=0&&self.props.memory_types[i as usize].property_flags.contains(flags)).ok_or(Error::Backend)?;
            let mut dedicated_info=vk::MemoryDedicatedAllocateInfo::default().buffer(handle);
            let mut alloc=vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty);
            if dedicated.requires_dedicated_allocation==vk::TRUE{alloc=alloc.push_next(&mut dedicated_info);}
            memory=unsafe{d.allocate_memory(&alloc,None)?};
            unsafe{
                d.bind_buffer_memory(handle,memory,0)?;
                let ptr=d.map_memory(memory,0,vk::WHOLE_SIZE,vk::MemoryMapFlags::empty())?;
                std::ptr::write_bytes(ptr.cast::<u8>(),0,size as usize);
                d.unmap_memory(memory);
            }
            Ok(req.size)
        })();
        let allocated=match result{Ok(n)=>n,Err(e)=>{unsafe{d.destroy_buffer(handle,None);if memory!=vk::DeviceMemory::null(){d.free_memory(memory,None);}}return Err(e);}};
        self.live.insert(id,Buffer{handle,memory,size,allocated});
        self.next=next;self.logical+=size;self.allocated+=allocated;Ok(id)
    }
    fn range(&self,id:u64,offset:u64,size:u64)->Result<&Buffer>{
        let b=self.live.get(&id).ok_or(Error::Invalid)?;
        if size==0||offset.checked_add(size).ok_or(Error::Invalid)?>b.size{return Err(Error::Invalid);}
        Ok(b)
    }
    pub(crate) fn write(&mut self,id:u64,offset:u64,data:&[u8])->Result<()>{
        let b=self.range(id,offset,data.len() as u64)?;
        unsafe{
            let ptr=self.device.map_memory(b.memory,0,vk::WHOLE_SIZE,vk::MemoryMapFlags::empty())?;
            std::ptr::copy_nonoverlapping(data.as_ptr(),ptr.cast::<u8>().add(offset as usize),data.len());
            self.device.unmap_memory(b.memory);
        }
        Ok(())
    }
    pub(crate) fn read(&self,id:u64,offset:u64,size:usize)->Result<Vec<u8>>{
        let b=self.range(id,offset,size as u64)?;
        let mut data=vec![0u8;size];
        unsafe{
            let ptr=self.device.map_memory(b.memory,0,vk::WHOLE_SIZE,vk::MemoryMapFlags::empty())?;
            std::ptr::copy_nonoverlapping(ptr.cast::<u8>().add(offset as usize),data.as_mut_ptr(),size);
            self.device.unmap_memory(b.memory);
        }
        Ok(data)
    }
    fn submit(&mut self,record:impl FnOnce(&Device,vk::CommandBuffer))->Result<()>{
        let d=&self.device;let cb=self.cb;
        unsafe{
            d.reset_command_pool(self.pool,vk::CommandPoolResetFlags::empty())?;
            d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            let barriers=[vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS|vk::PipelineStageFlags2::HOST)
                .src_access_mask(vk::AccessFlags2::MEMORY_WRITE|vk::AccessFlags2::HOST_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)];
            d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
            record(d,cb);
            let barriers=[vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::HOST|vk::PipelineStageFlags2::ALL_COMMANDS)
                .dst_access_mask(vk::AccessFlags2::HOST_READ|vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE)];
            d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
            d.end_command_buffer(cb)?;
            let current=d.get_semaphore_counter_value(self.timeline)?;
            let next=current.checked_add(1).ok_or(Error::Backend)?;
            let commands=[vk::CommandBufferSubmitInfo::default().command_buffer(cb)];
            let waits=[vk::SemaphoreSubmitInfo::default().semaphore(self.timeline).value(current).stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
            let signals=[vk::SemaphoreSubmitInfo::default().semaphore(self.timeline).value(next).stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
            d.queue_submit2(self.queue,&[vk::SubmitInfo2::default().command_buffer_infos(&commands).wait_semaphore_infos(&waits).signal_semaphore_infos(&signals)],vk::Fence::null())?;
            d.wait_semaphores(&vk::SemaphoreWaitInfo::default().semaphores(&[self.timeline]).values(&[next]),30_000_000_000)?;
            if d.get_semaphore_counter_value(self.timeline)?!=next{return Err(Error::Backend);}
        }
        Ok(())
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
        if items.is_empty()||items.len()>4096{return Err(Error::Invalid);}
        let mut native=Vec::with_capacity(items.len());
        for &[src,so,dst,doff,size] in items{
            if so%4!=0||doff%4!=0||size%4!=0{return Err(Error::Invalid);}
            let a=self.range(src,so,size)?.handle;let b=self.range(dst,doff,size)?.handle;
            if src==dst&&so<doff+size&&doff<so+size{return Err(Error::Invalid);}
            native.push((a,b,vk::BufferCopy::default().src_offset(so).dst_offset(doff).size(size)));
        }
        // Only overlapping ranges with at least one write need a dependency.
        // Track the outstanding copies since the last barrier; bounded at 4096.
        let overlap=|a:u64,an:u64,b:u64,bn:u64|a<b+bn&&b<a+an;
        let mut first=0;
        self.submit(|d,cb|unsafe{
            for (i,&(src,dst,region)) in native.iter().enumerate(){
                let hazard=native[first..i].iter().any(|&(ps,pd,pr)|
                    (pd==src&&overlap(pr.dst_offset,pr.size,region.src_offset,region.size))||
                    (pd==dst&&overlap(pr.dst_offset,pr.size,region.dst_offset,region.size))||
                    (ps==dst&&overlap(pr.src_offset,pr.size,region.dst_offset,region.size)));
                if hazard{
                    let barriers=[vk::MemoryBarrier2::default()
                        .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                        .src_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)
                        .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                        .dst_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)];
                    d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
                    first=i;
                }
                d.cmd_copy_buffer(cb,src,dst,&[region]);
            }
        })?;
        println!("V06C COPY_BATCH count={} submissions=1",native.len());
        Ok(())
    }
    pub(crate) fn destroy(&mut self,id:u64)->Result<()>{
        let b=self.live.remove(&id).ok_or(Error::Invalid)?;
        unsafe{self.device.destroy_buffer(b.handle,None);self.device.free_memory(b.memory,None);}
        self.logical-=b.size;self.allocated-=b.allocated;Ok(())
    }
}
impl Drop for Store{
    fn drop(&mut self){
        unsafe{
            let _=self.device.device_wait_idle();
            self.device.destroy_command_pool(self.pool,None);
            for b in self.live.values(){self.device.destroy_buffer(b.handle,None);self.device.free_memory(b.memory,None);}
        }
    }
}
