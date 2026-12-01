// SPDX-License-Identifier: GPL-3.0-only
//! Physical lifetime qualification, separate from the batch-only executor.
//! A host-signaled timeline gate keeps the first GPU submission pending.
use ash::{vk,Device,Instance};
use std::error::Error;
use wormhole_vulkan::recycle::Arena;
type Result<T>=std::result::Result<T,Box<dyn Error>>;
const SIZE:u64=256;
const TIMEOUT:u64=10_000_000_000;

pub struct Receipt{pub offset:u64,pub bytes:u64}
struct Guard<'a>{
    d:&'a Device,
    buffers:Vec<vk::Buffer>,
    memory:vk::DeviceMemory,
    pool:vk::CommandPool,
    gate:vk::Semaphore,
    blocked:bool,
    submitted:bool,
}
impl Guard<'_>{
    fn buffer(&mut self)->Result<(vk::Buffer,vk::MemoryRequirements)>{
        let info=vk::BufferCreateInfo::default().size(SIZE).usage(vk::BufferUsageFlags::TRANSFER_DST)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let b=unsafe{self.d.create_buffer(&info,None)?};
        self.buffers.push(b);
        let mut dedicated=vk::MemoryDedicatedRequirements::default();
        let req={
            let mut out=vk::MemoryRequirements2::default().push_next(&mut dedicated);
            unsafe{self.d.get_buffer_memory_requirements2(&vk::BufferMemoryRequirementsInfo2::default().buffer(b),&mut out);}
            out.memory_requirements
        };
        if dedicated.requires_dedicated_allocation==vk::TRUE{return Err("recycle fixture requires shareable buffers".into());}
        Ok((b,req))
    }
    fn destroy(&mut self,b:vk::Buffer){
        if let Some(i)=self.buffers.iter().position(|&x|x==b){
            self.buffers.swap_remove(i);
            unsafe{self.d.destroy_buffer(b,None);}
        }
    }
    fn unblock(&mut self)->Result<()>{
        if self.blocked{
            unsafe{self.d.signal_semaphore(&vk::SemaphoreSignalInfo::default().semaphore(self.gate).value(1))?;}
            self.blocked=false;
        }
        Ok(())
    }
}
impl Drop for Guard<'_>{
    fn drop(&mut self){
        // Never wait on an intentionally blocked submission without releasing it.
        let _=self.unblock();
        unsafe{
            if self.submitted{let _=self.d.device_wait_idle();}
            if self.pool!=vk::CommandPool::null(){self.d.destroy_command_pool(self.pool,None);}
            for &b in &self.buffers{self.d.destroy_buffer(b,None);}
            if self.memory!=vk::DeviceMemory::null(){self.d.free_memory(self.memory,None);}
            if self.gate!=vk::Semaphore::null(){self.d.destroy_semaphore(self.gate,None);}
        }
    }
}
fn record(d:&Device,cb:vk::CommandBuffer,items:&[(vk::Buffer,u32)],reuse:bool)->Result<()>{
    unsafe{
        d.begin_command_buffer(cb,&vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
        if reuse{
            // The new VkBuffer aliases previously written VkDeviceMemory.
            // Use a global memory dependency, not a buffer barrier on the new handle.
            let alias=[vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
            d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&alias));
        }
        for &(b,value) in items{d.cmd_fill_buffer(cb,b,0,SIZE,value);}
        let barriers=[vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ)];
        d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barriers));
        d.end_command_buffer(cb)?;
    }
    Ok(())
}
fn submit(d:&Device,queue:vk::Queue,cb:vk::CommandBuffer,wait_sem:vk::Semaphore,wait_value:u64,
          timeline:vk::Semaphore,signal_value:u64)->Result<()>{
    let waits=[vk::SemaphoreSubmitInfo::default().semaphore(wait_sem).value(wait_value).stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
    let signals=[vk::SemaphoreSubmitInfo::default().semaphore(timeline).value(signal_value).stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
    let cmds=[vk::CommandBufferSubmitInfo::default().command_buffer(cb)];
    let infos=[vk::SubmitInfo2::default().wait_semaphore_infos(&waits).signal_semaphore_infos(&signals).command_buffer_infos(&cmds)];
    unsafe{d.queue_submit2(queue,&infos,vk::Fence::null())?;}
    Ok(())
}
fn wait(d:&Device,timeline:vk::Semaphore,value:u64)->Result<u64>{
    let sems=[timeline];let values=[value];
    unsafe{
        d.wait_semaphores(&vk::SemaphoreWaitInfo::default().semaphores(&sems).values(&values),TIMEOUT)?;
        Ok(d.get_semaphore_counter_value(timeline)?)
    }
}
fn compatible(req:vk::MemoryRequirements,slot:u64,index:u32,offset:u64)->bool{
    req.alignment!=0 && offset%req.alignment==0 && req.size<=slot && req.memory_type_bits&(1u32<<index)!=0
}
pub fn run(instance:&Instance,d:&Device,physical:vk::PhysicalDevice,family:u32,queue:vk::Queue,timeline:vk::Semaphore)->Result<Receipt>{
    let mut g=Guard{d,buffers:vec![],memory:vk::DeviceMemory::null(),pool:vk::CommandPool::null(),gate:vk::Semaphore::null(),blocked:false,submitted:false};
    let (a,ra)=g.buffer()?;let (b,rb)=g.buffer()?;
    if !ra.alignment.is_power_of_two(){return Err("invalid Vulkan alignment".into());}
    let slot=ra.size.checked_add(ra.alignment-1).ok_or("slot overflow")? & !(ra.alignment-1);
    let bytes=slot.checked_mul(2).ok_or("block overflow")?;
    if bytes>1024*1024 || ra.size<SIZE{return Err("unexpected fixture memory requirements".into());}
    let mp=unsafe{instance.get_physical_device_memory_properties(physical)};
    let flags=vk::MemoryPropertyFlags::HOST_VISIBLE|vk::MemoryPropertyFlags::HOST_COHERENT;
    let index=(0..mp.memory_type_count).find(|&i|{
        mp.memory_types[i as usize].property_flags.contains(flags) &&
        compatible(ra,slot,i,0) && compatible(rb,slot,i,slot) &&
        mp.memory_heaps[mp.memory_types[i as usize].heap_index as usize].size>=bytes
    }).ok_or("no compatible coherent recycle memory type")?;
    g.memory=unsafe{d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(index),None)?};
    let mut arena=Arena::new(bytes)?;
    let aa=arena.allocate(slot,ra.alignment)?;let bb=arena.allocate(slot,ra.alignment)?;
    unsafe{d.bind_buffer_memory(a,g.memory,aa.offset)?;d.bind_buffer_memory(b,g.memory,bb.offset)?;}
    g.pool=unsafe{d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family),None)?};
    let cb=unsafe{d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(g.pool)
        .level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(2))?};
    let mut kind=vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE).initial_value(0);
    g.gate=unsafe{d.create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut kind),None)?};
    let initial=unsafe{d.get_semaphore_counter_value(timeline)?};
    let first=initial.checked_add(1).ok_or("timeline overflow")?;
    let second=first.checked_add(1).ok_or("timeline overflow")?;
    record(d,cb[0],&[(a,0x11111111),(b,0x22222222)],false)?;
    submit(d,queue,cb[0],g.gate,1,timeline,first)?;
    g.blocked=true;g.submitted=true;
    arena.retire(aa.id,first)?;
    let observed=unsafe{d.get_semaphore_counter_value(timeline)?};
    if observed!=initial || arena.collect(observed,|_|{} )?!=0 || arena.allocate(slot,ra.alignment).is_ok(){
        return Err("premature retirement or timeline gate failure".into());
    }
    if arena.resolve(aa.id).is_ok(){return Err("retired handle resolved".into());}
    println!("V02_RECYCLE_PENDING observed={observed} retire_after={first} free_range_rejected=true");
    g.unblock()?;
    let completed=wait(d,timeline,first)?;
    if completed!=first{return Err("unexpected first timeline".into());}
    // Free the buffer before recycling its physical range. The other buffer stays live.
    if arena.collect(completed,|r|{if r.id==aa.id{g.destroy(a);}})?!=1{return Err("retirement collection mismatch".into());}
    let (c,rc)=g.buffer()?;
    let cc=arena.allocate(slot,ra.alignment)?;
    if cc.offset!=aa.offset || cc.id==aa.id || arena.resolve(aa.id).is_ok() || arena.resolve(bb.id)?!=bb
        || !compatible(rc,slot,index,cc.offset){
        return Err("reuse generation, offset or compatibility failure".into());
    }
    unsafe{d.bind_buffer_memory(c,g.memory,cc.offset)?;}
    record(d,cb[1],&[(c,0x33333333)],true)?;
    submit(d,queue,cb[1],timeline,first,timeline,second)?;
    if wait(d,timeline,second)?!=second{return Err("unexpected final timeline".into());}
    let ptr=unsafe{d.map_memory(g.memory,0,bytes,vk::MemoryMapFlags::empty())?};
    let check=unsafe{
        let all=std::slice::from_raw_parts(ptr.cast::<u8>(),bytes as usize);
        all[cc.offset as usize..(cc.offset+SIZE) as usize].iter().all(|&x|x==0x33) &&
        all[bb.offset as usize..(bb.offset+SIZE) as usize].iter().all(|&x|x==0x22)
    };
    unsafe{d.unmap_memory(g.memory);}
    if !check{return Err("recycle guard or output mismatch".into());}
    println!("V02_RECYCLE_COMPLETED timeline={second} old_generation={} new_generation={} offset={}",aa.id,cc.id,cc.offset);
    Ok(Receipt{offset:cc.offset,bytes})
}
