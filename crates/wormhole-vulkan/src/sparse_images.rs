// SPDX-License-Identifier: GPL-3.0-only
//! Native sparse 2D color backing. Explicit ownership and transfers only;
//! descriptor execution and opaque mip-tail backing are not yet admitted.
use super::*;

#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub(super) struct Tile { pub mip:u32,pub layer:u32,pub x:u32,pub y:u32 }
#[derive(Clone,Copy)]
struct Geometry { width:u32,height:u32,layers:u32,mips:u32,tail:u32,gran:vk::Extent3D,block:u32,element:u32 }
impl Geometry {
    fn tile(self,k:Tile)->Result<(vk::Offset3D,vk::Extent3D,u64)>{
        if k.mip>=self.mips||k.mip>=self.tail||k.layer>=self.layers||
            self.gran.width==0||self.gran.height==0||self.gran.depth!=1{return Err(Error::Invalid);}
        let w=(self.width>>k.mip).max(1);let h=(self.height>>k.mip).max(1);
        let x=k.x.checked_mul(self.gran.width).filter(|v|*v<w).ok_or(Error::Invalid)?;
        let y=k.y.checked_mul(self.gran.height).filter(|v|*v<h).ok_or(Error::Invalid)?;
        let ew=(w-x).min(self.gran.width);let eh=(h-y).min(self.gran.height);
        if x%self.block!=0||y%self.block!=0||
            (ew%self.block!=0&&x+ew!=w)||(eh%self.block!=0&&y+eh!=h){return Err(Error::Invalid);}
        let bytes=u64::from(ew.div_ceil(self.block)).checked_mul(u64::from(eh.div_ceil(self.block)))
            .and_then(|v|v.checked_mul(u64::from(self.element))).ok_or(Error::Limit)?;
        Ok((vk::Offset3D{x:i32::try_from(x).map_err(|_|Error::Invalid)?,y:i32::try_from(y).map_err(|_|Error::Invalid)?,z:0},
            vk::Extent3D{width:ew,height:eh,depth:1},bytes))
    }
}
pub(super) struct SparsePage {pub memory:vk::DeviceMemory,initialized:bool}
pub(super) struct SparseImage {
    pub handle:vk::Image,pub logical:u64,pub block_bytes:u64,pub heap:usize,
    ty:u32,geometry:Geometry,pub pages:BTreeMap<Tile,SparsePage>,layouts:BTreeSet<(u32,u32)>,
}
fn format_geometry(format:vk::Format)->Result<(u32,u32)>{
    match format{
        vk::Format::R8_UNORM=>Ok((1,1)),
        vk::Format::R8G8B8A8_UNORM|vk::Format::B8G8R8A8_UNORM=>Ok((1,4)),
        vk::Format::R16G16B16A16_SFLOAT=>Ok((1,8)),
        vk::Format::BC1_RGBA_UNORM_BLOCK=>Ok((4,8)),
        vk::Format::BC3_UNORM_BLOCK|vk::Format::BC7_UNORM_BLOCK=>Ok((4,16)),
        _=>Err(Error::Invalid)
    }
}
impl Store {
    pub(super) fn sparse_image_create(&mut self,width:u32,height:u32,layers:u32,mips:u32,format:vk::Format)->Result<u64>{
        if !self.sparse_images_enabled||width==0||height==0||width>self.max_image_dimension||
            height>self.max_image_dimension||layers==0||mips==0||mips>32-width.max(height).leading_zeros(){
            return Err(Error::Invalid);
        }
        let (block,element)=format_geometry(format)?;
        if block==4&&unsafe{self.instance.get_physical_device_features(self.physical)}.texture_compression_bc!=vk::TRUE{
            return Err(Error::Invalid);
        }
        let usage=vk::ImageUsageFlags::TRANSFER_SRC|vk::ImageUsageFlags::TRANSFER_DST|vk::ImageUsageFlags::SAMPLED;
        let flags=vk::ImageCreateFlags::SPARSE_BINDING|vk::ImageCreateFlags::SPARSE_RESIDENCY;
        let limits=unsafe{self.instance.get_physical_device_image_format_properties(self.physical,format,
            vk::ImageType::TYPE_2D,vk::ImageTiling::OPTIMAL,usage,flags)}.map_err(|e|
                if e==vk::Result::ERROR_FORMAT_NOT_SUPPORTED{Error::Invalid}else{e.into()})?;
        if layers>limits.max_array_layers||mips>limits.max_mip_levels||width>limits.max_extent.width||height>limits.max_extent.height{
            return Err(Error::Invalid);
        }
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let d=self.device.clone();
        let handle=unsafe{d.create_image(&vk::ImageCreateInfo::default().flags(flags).image_type(vk::ImageType::TYPE_2D)
            .format(format).extent(vk::Extent3D{width,height,depth:1}).mip_levels(mips).array_layers(layers)
            .samples(vk::SampleCountFlags::TYPE_1).tiling(vk::ImageTiling::OPTIMAL).usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE).initial_layout(vk::ImageLayout::UNDEFINED),None)?};
        let result=(||->Result<SparseImage>{
            let req=unsafe{d.get_image_memory_requirements(handle)};
            let sparse=unsafe{d.get_image_sparse_memory_requirements(handle)};
            // No hidden metadata or opaque binds may be omitted. For now
            // expose only ordinary color tiles above the opaque mip tail.
            if sparse.len()!=1||req.alignment==0||req.size==0||req.size>self.resource_limit{
                return Err(Error::Invalid);
            }
            let r=sparse[0];let g=r.format_properties;
            if g.aspect_mask!=vk::ImageAspectFlags::COLOR||
                g.flags.contains(vk::SparseImageFormatFlags::NONSTANDARD_BLOCK_SIZE)||
                g.image_granularity.width==0||g.image_granularity.height==0||g.image_granularity.depth!=1||
                g.image_granularity.width%block!=0||g.image_granularity.height%block!=0||
                r.image_mip_tail_first_lod==0{return Err(Error::Invalid);}
            let ty=(0..self.props.memory_type_count).find(|&i|req.memory_type_bits&(1<<i)!=0&&
                self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)).ok_or(Error::Invalid)?;
            self.admit_image_slots(req.size)?;
            let geometry=Geometry{width,height,layers,mips,tail:r.image_mip_tail_first_lod.min(mips),
                gran:g.image_granularity,block,element};
            let full=u64::from(geometry.gran.width/block)*u64::from(geometry.gran.height/block)*u64::from(element);
            if full!=req.alignment{return Err(Error::Invalid);}
            println!("CORE SPARSE_IMAGE_RESERVED id={id} logical={} block={} gran={}x{} tail={}",
                req.size,req.alignment,geometry.gran.width,geometry.gran.height,geometry.tail);
            Ok(SparseImage{handle,logical:req.size,block_bytes:req.alignment,heap:heap_for_type(&self.props,ty),
                ty,geometry,pages:BTreeMap::new(),layouts:BTreeSet::new()})
        })();
        let img=match result{Ok(img)=>img,Err(e)=>{unsafe{d.destroy_image(handle,None);}return Err(e);}};
        self.logical+=img.logical;self.next=next;self.sparse_images.insert(id,img);Ok(id)
    }
    fn enqueue_sparse_image(&mut self,handle:vk::Image,bind:vk::SparseImageMemoryBind)->Result<u64>{
        self.drain()?;self.completed_timeline()?;
        let (current,next)=self.progress.next()?;
        let sem=[self.timeline];let waits=[current];let signals=[next];
        let binds=[bind];let images=[vk::SparseImageMemoryBindInfo::default().image(handle).binds(&binds)];
        let mut timeline=vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&waits).signal_semaphore_values(&signals);
        let info=vk::BindSparseInfo::default().wait_semaphores(&sem).signal_semaphores(&sem).image_binds(&images).push_next(&mut timeline);
        unsafe{self.device.queue_bind_sparse(self.queue,&[info],vk::Fence::null())?;}
        self.progress.issued(next);Ok(next)
    }
    pub(super) fn sparse_image_set(&mut self,id:u64,k:Tile,resident:bool)->Result<()>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let (offset,extent,_)=img.geometry.tile(k)?;
        let (handle,ty,heap,bytes)=(img.handle,img.ty,img.heap,img.block_bytes);
        let old=img.pages.get(&k).map(|p|p.memory);
        if resident==old.is_some(){return Err(Error::Invalid);}
        let sub=vk::ImageSubresource::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(k.mip).array_layer(k.layer);
        let mut bind=vk::SparseImageMemoryBind::default().subresource(sub).offset(offset).extent(extent);
        if resident{
            if self.sparse_pages>=64||!slots_fit(self.allocation_slots(),1,self.max_count){return Err(Error::Limit);}
            self.admit_allocation(bytes,ty)?;
            let memory=unsafe{self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(ty),None)?};
            bind=bind.memory(memory);
            if let Err(e)=self.enqueue_sparse_image(handle,bind){unsafe{self.device.free_memory(memory,None);}return Err(e);}
            // Once submitted, store ownership even if completion fails.
            self.sparse_images.get_mut(&id).ok_or(Error::Backend)?.pages.insert(k,SparsePage{memory,initialized:false});
            self.sparse_pages+=1;self.allocated+=bytes;self.heap_usage[heap]+=bytes;
            self.drain().map_err(|_|Error::Backend)?;
        }else{
            self.enqueue_sparse_image(handle,bind)?;
            self.drain().map_err(|_|Error::Backend)?;
            let page=self.sparse_images.get_mut(&id).ok_or(Error::Backend)?.pages.remove(&k).ok_or(Error::Backend)?;
            unsafe{self.device.free_memory(page.memory,None);}
            self.sparse_pages-=1;self.allocated-=bytes;self.heap_usage[heap]-=bytes;
        }
        Ok(())
    }
    // Explicit, synchronous tile transfer. Unbound and uninitialized data
    // are never read, even when strict nonresident reads would return zero.
    pub(super) fn sparse_image_transfer(&mut self,id:u64,k:Tile,staging:u64,at:u64,upload:bool)->Result<()>{
        self.drain()?;
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let (offset,extent,bytes)=img.geometry.tile(k)?;
        let page=img.pages.get(&k).ok_or(Error::Invalid)?;
        if !upload&&!page.initialized{return Err(Error::Invalid);}
        if at%u64::from(img.geometry.element.max(4))!=0||!self.direct_host_buffer(staging){return Err(Error::Invalid);}
        let handle=img.handle;let old=img.layouts.contains(&(k.mip,k.layer));
        let buffer=self.range(staging,at,bytes)?.handle;
        let range=vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(k.mip).level_count(1).base_array_layer(k.layer).layer_count(1);
        let region=[vk::BufferImageCopy::default().buffer_offset(at).image_subresource(vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(k.mip).base_array_layer(k.layer).layer_count(1))
            .image_offset(offset).image_extent(extent)];
        self.submit(|d,cb|unsafe{
            let all=vk::PipelineStageFlags2::ALL_COMMANDS;
            let rw=vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE;
            let image_barriers=[vk::ImageMemoryBarrier2::default().image(handle).subresource_range(range)
                .old_layout(if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED}).new_layout(vk::ImageLayout::GENERAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .src_stage_mask(all).src_access_mask(if old{rw}else{vk::AccessFlags2::NONE})
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)];
            let memory=[vk::MemoryBarrier2::default().src_stage_mask(all).src_access_mask(rw)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)];
            d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&memory).image_memory_barriers(&image_barriers));
            if upload{d.cmd_copy_buffer_to_image(cb,buffer,handle,vk::ImageLayout::GENERAL,&region);}
            else{d.cmd_copy_image_to_buffer(cb,handle,vk::ImageLayout::GENERAL,buffer,&region);}
        })?;
        let img=self.sparse_images.get_mut(&id).ok_or(Error::Backend)?;
        img.layouts.insert((k.mip,k.layer));
        if upload{img.pages.get_mut(&k).ok_or(Error::Backend)?.initialized=true;}
        Ok(())
    }
    pub(super) fn sparse_image_destroy(&mut self,id:u64)->Result<()>{
        if !self.sparse_images.contains_key(&id){return Err(Error::Invalid);}
        self.drain()?;
        let img=self.sparse_images.remove(&id).ok_or(Error::Backend)?;
        unsafe{self.device.destroy_image(img.handle,None);}
        for page in img.pages.values(){
            unsafe{self.device.free_memory(page.memory,None);}
            self.sparse_pages-=1;self.allocated-=img.block_bytes;self.heap_usage[img.heap]-=img.block_bytes;
        }
        self.logical-=img.logical;Ok(())
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn sparse_tile_geometry_checks_edges_layers_tails_and_compression(){
        let g=Geometry{width:513,height:259,layers:2,mips:4,tail:2,gran:vk::Extent3D{width:256,height:256,depth:1},block:4,element:16};
        let key=Tile{mip:0,layer:1,x:2,y:1};
        let (o,e,n)=g.tile(key).unwrap();
        assert_eq!((o.x,o.y,e.width,e.height,n),(512,256,1,3,16));
        for k in [Tile{x:3,..key},Tile{y:2,..key},Tile{layer:2,..key},Tile{mip:2,x:0,y:0,..key},Tile{x:u32::MAX,..key}]{
            assert!(g.tile(k).is_err());
        }
        let (_,e,n)=g.tile(Tile{mip:1,x:0,y:0,..key}).unwrap();
        assert_eq!((e.width,e.height,n),(256,129,33792));
    }
    #[test]
    #[ignore="requires physical sparse image support; set WORMHOLE_NATIVE_SPARSE_IMAGES=1"]
    fn native_sparse_image_tiles_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let mut cases=0;
            for format in [vk::Format::R8G8B8A8_UNORM,vk::Format::B8G8R8A8_UNORM,vk::Format::R8_UNORM,
                vk::Format::R16G16B16A16_SFLOAT,vk::Format::BC1_RGBA_UNORM_BLOCK,vk::Format::BC3_UNORM_BLOCK,
                vk::Format::BC7_UNORM_BLOCK]{
                let base=(s.logical,s.allocated);
                let id=s.sparse_image_create(1024,1024,1,3,format)?;
                let img=&s.sparse_images[&id];let gran=img.geometry.gran;let block=img.block_bytes;
                let key=Tile{mip:0,layer:0,x:0,y:0};let other=Tile{x:1,..key};
                let (_,_,bytes)=img.geometry.tile(key)?;assert_eq!(bytes,block);
                assert!(gran.width<1024);assert_eq!(s.allocated,base.1);
                let staging=s.create(block*3)?;let physical=s.allocated;
                assert!(matches!(s.sparse_image_transfer(id,key,staging,0,true),Err(Error::Invalid)));
                s.sparse_image_set(id,key,true)?;
                assert!(matches!(s.sparse_image_transfer(id,key,staging,0,false),Err(Error::Invalid)));
                let cap=s.allocation_limit;s.allocation_limit=s.allocated;
                assert!(matches!(s.sparse_image_set(id,other,true),Err(Error::Limit)));
                assert_eq!(s.sparse_images[&id].pages.len(),1);
                s.allocation_limit=cap;s.sparse_image_set(id,other,true)?;
                assert_eq!(s.allocated,physical+2*block);
                s.write(staging,0,&vec![0x35;block as usize])?;
                s.write(staging,block,&vec![0x79;block as usize])?;
                s.sparse_image_transfer(id,key,staging,0,true)?;
                s.sparse_image_transfer(id,other,staging,block,true)?;
                s.sparse_image_set(id,key,false)?;
                assert_eq!(s.allocated,physical+block);
                assert!(matches!(s.sparse_image_transfer(id,key,staging,0,false),Err(Error::Invalid)));
                s.sparse_image_set(id,key,true)?;
                assert!(matches!(s.sparse_image_transfer(id,key,staging,0,false),Err(Error::Invalid)));
                s.sparse_image_transfer(id,key,staging,0,true)?;
                for (tile,byte) in [(key,0x35),(other,0x79)]{
                    s.sparse_image_transfer(id,tile,staging,block*2,false)?;
                    assert_eq!(s.read(staging,block*2,block as usize)?,vec![byte;block as usize]);
                }
                s.audit_memory_accounting()?;
                s.sparse_image_destroy(id)?;s.destroy(staging)?;
                assert_eq!((s.logical,s.allocated),base);s.audit_memory_accounting()?;cases+=1;
            }
            assert_eq!(cases,7);Ok(())
        }).unwrap();
        ctx.close().unwrap();
        println!("CORE SPARSE_IMAGE_TILES PASS formats=7 rollback=7 remap=7 preserved=7");
    }
}
