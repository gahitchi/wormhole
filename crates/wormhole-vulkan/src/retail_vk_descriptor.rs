// SPDX-License-Identifier: GPL-3.0-only
//! Native Vulkan descriptor materialization for the retail compute contract.
//! No global descriptor pool, mutable live set or dummy-resource fallback.
use ash::{vk, Device};
use std::sync::Arc;
use crate::retail_descriptor::{self as rd, Binding, Kind, Limits, Plan, Source, View};

#[derive(Debug)]
pub enum Error { Contract(rd::Error), DeviceLimit, NativeView, Vulkan(vk::Result) }
impl From<rd::Error> for Error { fn from(e:rd::Error)->Self { Self::Contract(e) } }
impl From<vk::Result> for Error { fn from(e:vk::Result)->Self { Self::Vulkan(e) } }
type Result<T> = std::result::Result<T,Error>;

const KINDS: [Kind;4] = [Kind::SampledImage,Kind::StorageImage,Kind::UniformBuffer,Kind::Sampler];
fn ty(kind:Kind)->vk::DescriptorType {
    match kind {
        Kind::SampledImage=>vk::DescriptorType::SAMPLED_IMAGE,
        Kind::StorageImage=>vk::DescriptorType::STORAGE_IMAGE,
        Kind::UniformBuffer=>vk::DescriptorType::UNIFORM_BUFFER,
        Kind::Sampler=>vk::DescriptorType::SAMPLER,
    }
}
#[derive(Debug)]
struct Counts { sets:[[u32;4];2], total:[u32;4] }
impl Counts {
    fn new(plan:&Plan, l:&vk::PhysicalDeviceLimits)->Result<Self> {
        let mut c=Self{sets:[[0;4];2],total:[0;4]};
        for req in plan.requirements() {
            let b=req.binding;
            b.vk_binding()?;
            c.sets[b.set as usize][b.kind as usize]+=1;
            c.total[b.kind as usize]+=1;
        }
        let stage=[l.max_per_stage_descriptor_sampled_images,l.max_per_stage_descriptor_storage_images,
            l.max_per_stage_descriptor_uniform_buffers,l.max_per_stage_descriptor_samplers];
        let layout=[l.max_descriptor_set_sampled_images,l.max_descriptor_set_storage_images,
            l.max_descriptor_set_uniform_buffers,l.max_descriptor_set_samplers];
        if l.max_bound_descriptor_sets<2 || c.total.iter().sum::<u32>()>l.max_per_stage_resources
            || (0..4).any(|i|c.total[i]>stage[i]||c.total[i]>layout[i]) {
            return Err(Error::DeviceLimit);
        }
        Ok(c)
    }
}

/// Materialize canonical graphics descriptor declarations into Vulkan layout
/// bindings, with aggregate and per-stage limits checked before driver calls.
/// Only VS/PS are enabled by the current graphics pipeline profile.
pub(crate) fn graphics_layout_bindings(plan:&[crate::rootsig::DescriptorBinding],l:&vk::PhysicalDeviceLimits)
    ->std::result::Result<Vec<Vec<vk::DescriptorSetLayoutBinding<'static>>>,String>{
    use crate::rootsig::DescriptorKind::*;
    let set_count=plan.iter().map(|b|b.set).max().map_or(0,|n|n.saturating_add(1));
    if set_count>32||set_count>l.max_bound_descriptor_sets||plan.len()>128{
        return Err("graphics descriptor set limit".into());
    }
    let mut sets=vec![Vec::new();set_count as usize];
    let mut total=[0u32;5];let mut stage=[[0u32;5];2];
    let mut seen=std::collections::BTreeMap::<(u32,u32),(u32,u32,crate::rootsig::DescriptorKind)>::new();
    for b in plan{
        if b.stages==0||b.stages&!((1<<1)|(1<<5))!=0{
            return Err("invalid graphics descriptor stages or duplicate binding".into());
        }
        let (i,ty)=match b.kind{
            ConstantBuffer=>(0,vk::DescriptorType::UNIFORM_BUFFER),
            ReadBuffer|WriteBuffer=>(1,vk::DescriptorType::STORAGE_BUFFER),
            SampledImage=>(2,vk::DescriptorType::SAMPLED_IMAGE),
            StorageImage=>(3,vk::DescriptorType::STORAGE_IMAGE),
            Sampler=>(4,vk::DescriptorType::SAMPLER),
        };
        total[i]+=1;
        let mut flags=vk::ShaderStageFlags::empty();
        for (index,bit,flag) in [(0,1<<1,vk::ShaderStageFlags::VERTEX),(1,1<<5,vk::ShaderStageFlags::FRAGMENT)]{
            if b.stages&bit!=0{stage[index][i]+=1;flags|=flag;}
        }
        let entry=seen.entry((b.set,b.binding)).or_insert((0,b.stages,b.kind));
        if entry.0!=b.array_element||entry.1!=b.stages||entry.2!=b.kind{return Err("invalid graphics descriptor array layout".into());}
        if b.array_element==0{
            sets[b.set as usize].push(vk::DescriptorSetLayoutBinding::default().binding(b.binding)
                .descriptor_type(ty).descriptor_count(1).stage_flags(flags));
        }else{
            let layout=sets[b.set as usize].iter_mut().find(|x|x.binding==b.binding).ok_or("missing descriptor array base")?;
            layout.descriptor_count+=1;
        }
        entry.0+=1;
    }
    let max_total=[l.max_descriptor_set_uniform_buffers,l.max_descriptor_set_storage_buffers,
        l.max_descriptor_set_sampled_images,l.max_descriptor_set_storage_images,l.max_descriptor_set_samplers];
    let max_stage=[l.max_per_stage_descriptor_uniform_buffers,l.max_per_stage_descriptor_storage_buffers,
        l.max_per_stage_descriptor_sampled_images,l.max_per_stage_descriptor_storage_images,l.max_per_stage_descriptor_samplers];
    if (0..5).any(|i|total[i]>max_total[i])||stage.iter().any(|s|
        (0..5).any(|i|s[i]>max_stage[i])||s[..4].iter().sum::<u32>()>l.max_per_stage_resources){
        return Err("graphics descriptor device limits".into());
    }
    for set in &mut sets{set.sort_by_key(|b|b.binding);}
    Ok(sets)
}

#[cfg(test)]
mod graphics_layout_tests{
    use super::*;
    use crate::rootsig::{DescriptorBinding,DescriptorKind,BindingLocation};
    fn binding(set:u32,binding:u32,kind:DescriptorKind,stages:u32)->DescriptorBinding{
        DescriptorBinding{set,binding,kind,array_element:0,space:set,register:binding,
            source:BindingLocation::Address{parameter:0,flags:0},stages}
    }
    #[test]fn graphics_layout_counts_array_elements(){
        use DescriptorKind::*;
        let mut l=vk::PhysicalDeviceLimits::default();
        l.max_bound_descriptor_sets=1;l.max_per_stage_resources=2;
        l.max_descriptor_set_sampled_images=2;l.max_per_stage_descriptor_sampled_images=2;
        let base=binding(0,3,SampledImage,1<<5);
        let element=DescriptorBinding{array_element:1,register:4,..base};
        let plan=[base,element];
        let sets=graphics_layout_bindings(&plan,&l).unwrap();
        assert_eq!(sets[0].len(),1);assert_eq!(sets[0][0].descriptor_count,2);
        assert!(graphics_layout_bindings(&[base,base],&l).is_err());
        assert!(graphics_layout_bindings(&[base,DescriptorBinding{array_element:2,..element}],&l).is_err());
        l.max_per_stage_descriptor_sampled_images=1;
        assert!(graphics_layout_bindings(&plan,&l).is_err());
    }
    #[test]fn graphics_layout_sparse_sets_and_shared_counts(){
        use DescriptorKind::*;
        let mut l=vk::PhysicalDeviceLimits::default();
        l.max_bound_descriptor_sets=4;l.max_per_stage_resources=2;
        l.max_descriptor_set_storage_buffers=2;l.max_per_stage_descriptor_storage_buffers=2;
        l.max_descriptor_set_uniform_buffers=1;l.max_per_stage_descriptor_uniform_buffers=1;
        let p=[binding(3,8,ReadBuffer,(1<<1)|(1<<5)),binding(1,7,ConstantBuffer,1<<1),
            binding(3,9,WriteBuffer,1<<5)];
        let sets=graphics_layout_bindings(&p,&l).unwrap();
        assert_eq!(sets.len(),4);assert!(sets[0].is_empty()&&sets[2].is_empty());
        assert_eq!(sets[3][0].stage_flags,vk::ShaderStageFlags::VERTEX|vk::ShaderStageFlags::FRAGMENT);
        assert_eq!(sets[1][0].descriptor_type,vk::DescriptorType::UNIFORM_BUFFER);
        l.max_per_stage_descriptor_storage_buffers=1;
        assert!(graphics_layout_bindings(&p,&l).is_err());
        l.max_per_stage_descriptor_storage_buffers=2;l.max_per_stage_resources=1;
        assert!(graphics_layout_bindings(&p,&l).is_err());
        l.max_per_stage_resources=2;l.max_descriptor_set_storage_buffers=1;
        assert!(graphics_layout_bindings(&p,&l).is_err());
        l.max_descriptor_set_storage_buffers=2;l.max_bound_descriptor_sets=3;
        assert!(graphics_layout_bindings(&p,&l).is_err());
    }
}

/// A resolved native resource. The owner must retain the actual allocation,
/// view and sampler through every submission referencing the descriptor set.
#[derive(Clone,Copy,Debug)]
pub(crate) enum GraphicsView {
    Buffer { buffer:vk::Buffer, offset:u64, bytes:u64, buffer_bytes:u64, usage:vk::BufferUsageFlags },
    Image { view:vk::ImageView, layout:vk::ImageLayout, usage:vk::ImageUsageFlags },
    Sampler(vk::Sampler),
}
fn graphics_payload(kind:crate::rootsig::DescriptorKind,view:GraphicsView,l:&vk::PhysicalDeviceLimits)
    ->std::result::Result<(vk::DescriptorType,Payload),String>{
    use crate::rootsig::DescriptorKind::*;
    match (kind,view){
        (ConstantBuffer|ReadBuffer|WriteBuffer,GraphicsView::Buffer{buffer,offset,bytes,buffer_bytes,usage})=>{
            let (ty,align,max,required)=if kind==ConstantBuffer{
                (vk::DescriptorType::UNIFORM_BUFFER,l.min_uniform_buffer_offset_alignment.max(1),
                    u64::from(l.max_uniform_buffer_range),vk::BufferUsageFlags::UNIFORM_BUFFER)
            }else{
                (vk::DescriptorType::STORAGE_BUFFER,l.min_storage_buffer_offset_alignment.max(1),
                    u64::from(l.max_storage_buffer_range),vk::BufferUsageFlags::STORAGE_BUFFER)
            };
            if buffer==vk::Buffer::null()||!usage.contains(required)||offset%align!=0||bytes==0||bytes>max||
                offset.checked_add(bytes).is_none_or(|end|end>buffer_bytes){
                return Err("invalid graphics buffer descriptor range or usage".into());
            }
            Ok((ty,Payload::Buffer(vk::DescriptorBufferInfo::default().buffer(buffer).offset(offset).range(bytes))))
        },
        (SampledImage|StorageImage,GraphicsView::Image{view,layout,usage})=>{
            let (ty,required)=if kind==SampledImage{
                (vk::DescriptorType::SAMPLED_IMAGE,vk::ImageUsageFlags::SAMPLED)
            }else{(vk::DescriptorType::STORAGE_IMAGE,vk::ImageUsageFlags::STORAGE)};
            if view==vk::ImageView::null()||!usage.contains(required)||
                !(layout==vk::ImageLayout::GENERAL||(kind==SampledImage&&layout==vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)){
                return Err("invalid graphics image descriptor layout or usage".into());
            }
            Ok((ty,Payload::Image(vk::DescriptorImageInfo::default().image_view(view).image_layout(layout))))
        },
        (Sampler,GraphicsView::Sampler(sampler)) if sampler!=vk::Sampler::null()=>
            Ok((vk::DescriptorType::SAMPLER,Payload::Image(vk::DescriptorImageInfo::default().sampler(sampler)))),
        _=>Err("graphics descriptor kind mismatch".into()),
    }
}
/// Allocate a complete, immutable draw snapshot. The caller owns the pool and
/// must not reset/destroy it while any referencing submission is pending.
/// All resources are resolved and checked before any Vulkan allocation.
pub(crate) unsafe fn graphics_snapshot(device:&Device,pool:vk::DescriptorPool,
    layouts:&[vk::DescriptorSetLayout],plan:&[crate::rootsig::DescriptorBinding],
    limits:&vk::PhysicalDeviceLimits,
    mut resolve:impl FnMut(&crate::rootsig::DescriptorBinding)->Option<GraphicsView>)
    ->std::result::Result<Vec<vk::DescriptorSet>,Box<dyn std::error::Error>>{
    if plan.is_empty()||layouts.is_empty(){return Err("empty graphics snapshot".into());}
    let mut payloads=Vec::with_capacity(plan.len());
    for b in plan{
        if b.set as usize>=layouts.len(){return Err("graphics snapshot set outside layout".into());}
        let view=resolve(b).ok_or("missing graphics descriptor")?;
        payloads.push(graphics_payload(b.kind,view,limits)?);
    }
    let sets=unsafe{device.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(pool).set_layouts(layouts))?};
    let writes:Vec<_>=plan.iter().zip(&payloads).map(|(b,(ty,p))|{
        let w=vk::WriteDescriptorSet::default().dst_set(sets[b.set as usize])
            .dst_binding(b.binding).dst_array_element(b.array_element).descriptor_type(*ty);
        match p{Payload::Buffer(info)=>w.buffer_info(std::slice::from_ref(info)),
            Payload::Image(info)=>w.image_info(std::slice::from_ref(info))}
    }).collect();
    unsafe{device.update_descriptor_sets(&writes,&[])};
    Ok(sets)
}

#[cfg(test)]
mod graphics_payload_tests{
    use super::*;
    use ash::vk::Handle;
    use crate::rootsig::DescriptorKind::*;
    #[test]fn graphics_buffer_bounds_and_classes(){
        let l=vk::PhysicalDeviceLimits{min_uniform_buffer_offset_alignment:256,
            min_storage_buffer_offset_alignment:16,max_uniform_buffer_range:256,max_storage_buffer_range:1024,..Default::default()};
        let view=|offset,bytes,usage|GraphicsView::Buffer{buffer:vk::Buffer::from_raw(1),offset,bytes,buffer_bytes:1024,usage};
        let u=vk::BufferUsageFlags::UNIFORM_BUFFER;let s=vk::BufferUsageFlags::STORAGE_BUFFER;
        assert!(graphics_payload(ConstantBuffer,view(256,128,u),&l).is_ok());
        assert!(graphics_payload(ReadBuffer,view(16,128,s),&l).is_ok());
        assert!(graphics_payload(WriteBuffer,view(16,128,s),&l).is_ok());
        for v in [view(16,128,u),view(256,257,u),view(1024,1,u),view(256,0,u),view(256,128,s)]{
            assert!(graphics_payload(ConstantBuffer,v,&l).is_err());
        }
    }
    #[test]fn graphics_image_and_sampler_contract(){
        let l=vk::PhysicalDeviceLimits::default();
        let image=|layout,usage|GraphicsView::Image{view:vk::ImageView::from_raw(1),layout,usage};
        let general=vk::ImageLayout::GENERAL;let read=vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
        assert!(graphics_payload(SampledImage,image(read,vk::ImageUsageFlags::SAMPLED),&l).is_ok());
        assert!(graphics_payload(StorageImage,image(general,vk::ImageUsageFlags::STORAGE),&l).is_ok());
        assert!(graphics_payload(StorageImage,image(read,vk::ImageUsageFlags::STORAGE),&l).is_err());
        assert!(graphics_payload(Sampler,GraphicsView::Sampler(vk::Sampler::from_raw(1)),&l).is_ok());
        assert!(graphics_payload(Sampler,GraphicsView::Sampler(vk::Sampler::null()),&l).is_err());
    }
}

/// The native buffer offset is relative to the actual VkBuffer, not its memory
/// allocation. For a suballocation, base is the offset of the logical resource.
#[derive(Clone,Copy,Debug)]
pub enum NativeView {
    Image(vk::ImageView),
    Uniform { buffer:vk::Buffer, base:u64, buffer_bytes:u64 },
    Sampler(vk::Sampler),
}
pub struct Resolved<T:?Sized> { pub view:View, pub native:NativeView, pub pin:Arc<T> }

#[derive(Clone,Copy,Debug)]
enum Payload {
    Image(vk::DescriptorImageInfo),
    Buffer(vk::DescriptorBufferInfo),
}
fn payload(binding:Binding, view:View, native:NativeView, limits:Limits)->Result<Payload> {
    match (binding.kind,view,native) {
        (Kind::SampledImage|Kind::StorageImage,View::Image{..},NativeView::Image(image))
            if image!=vk::ImageView::null() =>
            Ok(Payload::Image(vk::DescriptorImageInfo::default()
                .image_view(image).image_layout(vk::ImageLayout::GENERAL))),
        (Kind::Sampler,View::Sampler{..},NativeView::Sampler(sampler))
            if sampler!=vk::Sampler::null() =>
            Ok(Payload::Image(vk::DescriptorImageInfo::default().sampler(sampler))),
        (Kind::UniformBuffer,View::Uniform{offset,bytes,resource_bytes,..},
            NativeView::Uniform{buffer,base,buffer_bytes}) if buffer!=vk::Buffer::null() => {
            let offset=base.checked_add(offset).ok_or(Error::NativeView)?;
            if base.checked_add(resource_bytes).is_none_or(|end|end>buffer_bytes)
                || offset.checked_add(bytes).is_none_or(|end|end>buffer_bytes)
                || offset%limits.uniform_alignment!=0 { return Err(Error::NativeView); }
            Ok(Payload::Buffer(vk::DescriptorBufferInfo::default()
                .buffer(buffer).offset(offset).range(bytes)))
        },
        _=>Err(Error::NativeView),
    }
}

/// Owns the two set layouts and compute pipeline layout. Empty set zero/one
/// is intentional: it preserves the shader's reflected register spaces.
pub struct Layout {
    device:Device, plan:Plan, sets:[vk::DescriptorSetLayout;2],
    pipeline:vk::PipelineLayout, counts:Counts, limits:Limits, group_limit:[u32;3],
}
impl Layout {
    /// # Safety
    /// device must remain valid until this object and all retained
    /// batches are dropped. The cloned ash handle does not own the logical device.
    /// The session must drain and release all batches before destroying the device.
    /// limits must describe that device's physical adapter.
    /// This profile supports no push constants or descriptor arrays.
    pub unsafe fn new(device:&Device,plan:Plan,l:&vk::PhysicalDeviceLimits)->Result<Arc<Self>> {
        let counts=Counts::new(&plan,l)?;
        let limits=Limits{uniform_alignment:l.min_uniform_buffer_offset_alignment.max(1),
            max_uniform_range:u64::from(l.max_uniform_buffer_range)};
        let mut sets=[vk::DescriptorSetLayout::null();2];
        for i in 0..2 {
            let bindings:Vec<_>=plan.requirements().iter().filter(|r|r.binding.set==i as u32)
                .map(|r|vk::DescriptorSetLayoutBinding::default()
                    .binding(r.binding.vk_binding().expect("validated plan"))
                    .descriptor_type(ty(r.binding.kind)).descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)).collect();
            match unsafe { device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),None) } {
                Ok(set)=>sets[i]=set,
                Err(e)=>{
                    for &set in &sets[..i] { unsafe { device.destroy_descriptor_set_layout(set,None) }; }
                    return Err(e.into());
                }
            }
        }
        let pipeline=match unsafe { device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default().set_layouts(&sets),None) } {
            Ok(p)=>p,
            Err(e)=>{
                for set in sets { unsafe { device.destroy_descriptor_set_layout(set,None) }; }
                return Err(e.into());
            }
        };
        Ok(Arc::new(Self{device:device.clone(),plan,sets,pipeline,counts,limits,group_limit:l.max_compute_work_group_count}))
    }
    pub fn pipeline_layout(&self)->vk::PipelineLayout { self.pipeline }

    /// All resources must be resolved from one session-locked heap snapshot.
    /// # Safety
    /// native handles must refer to the exact described resources on
    /// this device with compatible usages and valid views. The Arc must retain
    /// their real lifetime, including underlying memory. Caller is responsible
    /// for image GENERAL transitions and synchronization before access.
    pub unsafe fn allocate<T:?Sized>(self:&Arc<Self>,epoch:u64,
        mut resolve:impl FnMut(Source)->Option<Resolved<T>>)->Result<Batch<T>> {
        let mut resolved=Vec::with_capacity(self.plan.requirements().len());
        let snapshot=self.plan.snapshot(epoch,self.limits,|source|{
            let r=resolve(source)?;
            let view=r.view;
            resolved.push(r);
            Some(view)
        })?;
        let mut payloads=Vec::with_capacity(resolved.len());
        for ((r,req),w) in resolved.iter().zip(self.plan.requirements()).zip(snapshot.writes()) {
            if r.view!=w.view { return Err(Error::NativeView); }
            payloads.push(payload(req.binding,w.view,r.native,self.limits)?);
        }
        let sizes:Vec<_>=KINDS.iter().filter_map(|&kind|{
            let count=self.counts.total[kind as usize];
            (count!=0).then(||vk::DescriptorPoolSize::default().ty(ty(kind)).descriptor_count(count))
        }).collect();
        let pool=unsafe { self.device.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default().max_sets(2).pool_sizes(&sizes),None) }?;
        let sets=match unsafe { self.device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&self.sets)) } {
            Ok(s) if s.len()==2=>s,
            Ok(_)=>{
                unsafe { self.device.destroy_descriptor_pool(pool,None) };
                return Err(Error::NativeView);
            },
            Err(e)=>{
                unsafe { self.device.destroy_descriptor_pool(pool,None) };
                return Err(e.into());
            }
        };
        let writes:Vec<_>=snapshot.writes().iter().zip(self.plan.requirements()).zip(&payloads)
            .map(|((w,req),p)|{
                let write=vk::WriteDescriptorSet::default().dst_set(sets[w.set as usize])
                    .dst_binding(w.binding).descriptor_type(ty(req.binding.kind));
                match p {
                    Payload::Image(info)=>write.image_info(std::slice::from_ref(info)),
                    Payload::Buffer(info)=>write.buffer_info(std::slice::from_ref(info)),
                }
            }).collect();
        unsafe { self.device.update_descriptor_sets(&writes,&[]) };
        Ok(Batch{layout:Arc::clone(self),pool,sets:[sets[0],sets[1]],snapshot,
            _pins:resolved.into_iter().map(|r|r.pin).collect()})
    }
}
impl Drop for Layout {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_pipeline_layout(self.pipeline,None);
            for set in self.sets { self.device.destroy_descriptor_set_layout(set,None); }
        }
    }
}

/// One immutable descriptor batch, retained with its resources until GPU
/// completion. No pool recycling until the batch is actually retired.
pub struct Batch<T:?Sized> {
    layout:Arc<Layout>, pool:vk::DescriptorPool, sets:[vk::DescriptorSet;2],
    snapshot:rd::Snapshot, _pins:Vec<Arc<T>>,
}
impl<T:?Sized> Batch<T> {
    pub fn snapshot(&self)->&rd::Snapshot { &self.snapshot }
    /// Record a compute dispatch with this immutable descriptor snapshot.
    /// # Safety
    /// the caller owns the recording command buffer, has transitioned
    /// the images, and retains the compatible pipeline and batch to completion.
    pub unsafe fn dispatch(&self,cb:vk::CommandBuffer,pipeline:vk::Pipeline,groups:[u32;3])->Result<()> {
        if pipeline==vk::Pipeline::null() || groups.iter().zip(self.layout.group_limit).any(|(&n,max)|n==0||n>max) {
            return Err(Error::DeviceLimit);
        }
        unsafe {
            self.layout.device.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,pipeline);
            self.bind(cb);
            self.layout.device.cmd_dispatch(cb,groups[0],groups[1],groups[2]);
        }
        Ok(())
    }
    /// # Safety
    /// cb must be recording on this device with a compatible bound
    /// compute pipeline. Caller must retain batch until all GPU uses complete.
    pub unsafe fn bind(&self,cb:vk::CommandBuffer) {
        unsafe { self.layout.device.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::COMPUTE,
            self.layout.pipeline,0,&self.sets,&[]) };
    }
}
impl<T:?Sized> Drop for Batch<T> {
    fn drop(&mut self) {
        unsafe { self.layout.device.destroy_descriptor_pool(self.pool,None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash::vk::Handle;
    use rd::{Requirement,Resource,Shape};
    fn binding(kind:Kind,register:u32)->Binding { Binding{set:1,kind,register} }
    fn plan()->Plan {
        Plan::new(vec![
            Requirement{binding:binding(Kind::UniformBuffer,27),
                source:Source::Table{root_parameter:0,byte_offset:96},shape:Shape::Uniform},
            Requirement{binding:binding(Kind::StorageImage,27),
                source:Source::Table{root_parameter:0,byte_offset:32},
                shape:Shape::Image{dimension:rd::Dimension::D2,arrayed:false,storage_format:Some(109)}},
        ]).unwrap()
    }
    fn limits()->vk::PhysicalDeviceLimits {
        vk::PhysicalDeviceLimits {
            max_bound_descriptor_sets:2,max_per_stage_resources:2,
            max_per_stage_descriptor_uniform_buffers:1,max_per_stage_descriptor_storage_images:1,
            max_descriptor_set_uniform_buffers:1,max_descriptor_set_storage_images:1,
            ..Default::default()
        }
    }
    #[test] fn descriptor_limits_and_empty_set() {
        let mut l=limits();
        let c=Counts::new(&plan(),&l).unwrap();
        assert_eq!(c.sets,[[0;4],[0,1,1,0]]);
        l.max_per_stage_resources=1;
        assert!(matches!(Counts::new(&plan(),&l),Err(Error::DeviceLimit)));
        l=limits();l.max_bound_descriptor_sets=1;
        assert!(matches!(Counts::new(&plan(),&l),Err(Error::DeviceLimit)));
        l=limits();l.max_descriptor_set_storage_images=0;
        assert!(matches!(Counts::new(&plan(),&l),Err(Error::DeviceLimit)));
    }
    #[test] fn native_uniform_range_uses_suballocation_base() {
        let view=View::Uniform{resource:Resource{id:1,generation:1},offset:256,bytes:128,
            resource_bytes:1024};
        let l=Limits{uniform_alignment:256,max_uniform_range:1024};
        let native=NativeView::Uniform{buffer:vk::Buffer::from_raw(1),base:512,buffer_bytes:2048};
        let p=payload(binding(Kind::UniformBuffer,27),view,native,l).unwrap();
        match p { Payload::Buffer(b)=>assert_eq!((b.offset,b.range),(768,128)),_=>panic!() }
        for (base,buffer_bytes) in [(1,2048),(512,1024),(u64::MAX-255,u64::MAX)] {
            let n=NativeView::Uniform{buffer:vk::Buffer::from_raw(1),base,buffer_bytes};
            assert!(matches!(payload(binding(Kind::UniformBuffer,27),view,n,l),Err(Error::NativeView)));
        }
        assert!(matches!(payload(binding(Kind::UniformBuffer,27),view,
            NativeView::Sampler(vk::Sampler::from_raw(2)),l),Err(Error::NativeView)));
    }
}
