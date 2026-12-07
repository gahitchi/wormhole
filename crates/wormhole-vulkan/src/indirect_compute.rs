// SPDX-License-Identifier: GPL-3.0-only
//! GPU-side validation of an entire bounded indirect compute batch.
//! The private buffer is populated by transfer commands, never guest VA.
use ash::{vk,Device};
use crate::persistent::Error;
type Result<T>=std::result::Result<T,Error>;
pub(crate) const MAX:u32=64;
pub(crate) const INPUT:u64=12;
pub(crate) const OUTPUT:u64=INPUT+12*MAX as u64;
pub(crate) const BYTES:u64=OUTPUT+12*MAX as u64;

// A straight-line, one-invocation SPIR-V 1.3 sanitizer. The first pass
// computes a batch-wide invalid flag; the second writes every output
// record. Inactive records and *all* records of a rejected batch become
// zero dispatches. Only the three physical workgroup limits are specialized.
// No external compiler or guest-supplied shader enters this path.
fn shader(limits:[u32;3])->Vec<u32>{
    struct Emit{w:Vec<u32>,next:u32}
    impl Emit{
        fn id(&mut self)->u32{let id=self.next;self.next+=1;id}
        fn op(&mut self,code:u32,args:&[u32]){
            self.w.push(((args.len() as u32+1)<<16)|code);self.w.extend_from_slice(args);
        }
        fn value(&mut self,code:u32,ty:u32,args:&[u32])->u32{
            let id=self.id();let mut operands=vec![ty,id];operands.extend_from_slice(args);
            self.op(code,&operands);id
        }
        fn ptr(&mut self,index:u32,constants:&[u32])->u32{
            self.value(65,7,&[8,constants[0],constants[index as usize]])
        }
        fn load(&mut self,index:u32,constants:&[u32])->u32{
            let ptr=self.ptr(index,constants);self.value(61,2,&[ptr])
        }
        fn store(&mut self,index:u32,value:u32,constants:&[u32]){
            let ptr=self.ptr(index,constants);self.op(62,&[ptr,value]);
        }
    }
    // void=1, uint=2, bool=3, array=4, block=5, block pointer=6,
    // uint pointer=7, SSBO=8, function type=9, main=10.
    let mut e=Emit{w:vec![0x07230203,0x00010300,0,0,0],next:11};
    e.op(17,&[1]);e.op(14,&[0,1]);
    e.op(15,&[5,10,0x6e69616d,0]);
    e.op(16,&[10,17,1,1,1]);
    e.op(71,&[4,6,4]);e.op(71,&[5,2]);e.op(72,&[5,0,35,0]);
    e.op(71,&[8,34,0]);e.op(71,&[8,33,0]);
    e.op(19,&[1]);e.op(21,&[2,32,0]);e.op(20,&[3]);
    e.op(29,&[4,2]);e.op(30,&[5,4]);
    e.op(32,&[6,12,5]);e.op(32,&[7,12,2]);e.op(33,&[9,1]);
    let constants:Vec<_>=(0..BYTES as u32/4).map(|n|e.value(43,2,&[n])).collect();
    let bounds=limits.map(|n|e.value(43,2,&[n]));
    let false_id=e.value(42,3,&[]);
    e.op(59,&[6,8,12]);
    e.op(54,&[1,10,0,9]);let label=e.id();e.op(248,&[label]);
    let count=e.load(0,&constants);let max=e.load(1,&constants);
    let mut invalid=false_id;let mut any_work=false_id;let mut records=Vec::new();
    for i in 0..MAX{
        let ix=constants[i as usize];
        let a=e.value(176,3,&[ix,count]);
        let b=e.value(176,3,&[ix,max]);
        let active=e.value(167,3,&[a,b]);
        let mut bad=false_id;let mut work=active;let mut groups=[0;3];
        for j in 0..3{
            groups[j]=e.load(INPUT as u32/4+3*i+j as u32,&constants);
            let above=e.value(172,3,&[groups[j],bounds[j]]);
            bad=e.value(166,3,&[bad,above]);
            let nonzero=e.value(171,3,&[groups[j],constants[0]]);
            work=e.value(167,3,&[work,nonzero]);
        }
        bad=e.value(167,3,&[active,bad]);
        invalid=e.value(166,3,&[invalid,bad]);
        any_work=e.value(166,3,&[any_work,work]);
        records.push((work,groups));
    }
    let valid_status=e.value(169,2,&[any_work,constants[2],constants[0]]);
    let status=e.value(169,2,&[invalid,constants[1],valid_status]);
    e.store(2,status,&constants);
    let valid=e.value(168,3,&[invalid]);
    for (i,(active,groups)) in records.into_iter().enumerate(){
        let execute=e.value(167,3,&[active,valid]);
        for (j,group) in groups.into_iter().enumerate(){
            let out=e.value(169,2,&[execute,group,constants[0]]);
            e.store(OUTPUT as u32/4+3*i as u32+j as u32,out,&constants);
        }
    }
    e.op(253,&[]);e.op(56,&[]);e.w[3]=e.next;e.w
}

// One persistent descriptor set. Its binding changes only after the
// preceding synchronous submission retires. Partial construction is RAII.
pub(crate) struct Sanitizer{
    device:Device,set_layout:vk::DescriptorSetLayout,layout:vk::PipelineLayout,
    pool:vk::DescriptorPool,set:vk::DescriptorSet,pipeline:vk::Pipeline,
}
impl Sanitizer{
    pub(crate) fn new(device:&Device,limits:[u32;3])->Result<Self>{
        let mut s=Self{device:device.clone(),set_layout:vk::DescriptorSetLayout::null(),
            layout:vk::PipelineLayout::null(),pool:vk::DescriptorPool::null(),
            set:vk::DescriptorSet::null(),pipeline:vk::Pipeline::null()};
        unsafe{
            let binding=[vk::DescriptorSetLayoutBinding::default().binding(0)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)];
            s.set_layout=device.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&binding),None)?;
            let sets=[s.set_layout];
            s.layout=device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sets),None)?;
            let sizes=[vk::DescriptorPoolSize::default().ty(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1)];
            s.pool=device.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),None)?;
            s.set=device.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(s.pool).set_layouts(&sets))?[0];
            let words=shader(limits);
            let module=device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words),None)?;
            let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
            let info=[vk::ComputePipelineCreateInfo::default().layout(s.layout).stage(stage)];
            let result=device.create_compute_pipelines(vk::PipelineCache::null(),&info,None);
            device.destroy_shader_module(module,None);
            match result{
                Ok(p)=>s.pipeline=p[0],
                Err((partial,e))=>{for p in partial{if p!=vk::Pipeline::null(){device.destroy_pipeline(p,None);}}return Err(e.into());}
            }
        }
        Ok(s)
    }
    pub(crate) unsafe fn bind_buffer(&self,buffer:vk::Buffer){
        let info=[vk::DescriptorBufferInfo::default().buffer(buffer).offset(0).range(BYTES)];
        let write=[vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&info)];
        unsafe{self.device.update_descriptor_sets(&write,&[]);}
    }
    pub(crate) fn handles(&self)->(vk::Pipeline,vk::PipelineLayout,vk::DescriptorSet){
        (self.pipeline,self.layout,self.set)
    }
}
impl Drop for Sanitizer{
    fn drop(&mut self){unsafe{
        if self.pipeline!=vk::Pipeline::null(){self.device.destroy_pipeline(self.pipeline,None);}
        if self.pool!=vk::DescriptorPool::null(){self.device.destroy_descriptor_pool(self.pool,None);}
        if self.layout!=vk::PipelineLayout::null(){self.device.destroy_pipeline_layout(self.layout,None);}
        if self.set_layout!=vk::DescriptorSetLayout::null(){self.device.destroy_descriptor_set_layout(self.set_layout,None);}
    }}
}
