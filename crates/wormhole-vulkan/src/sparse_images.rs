// SPDX-License-Identifier: GPL-3.0-only
//! Native sparse 2D color backing and protected synchronous sampled views.
//! Retained sampled compute descriptors use protected full-view residency.
use super::*;

#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub(super) struct Tile { pub mip:u32,pub layer:u32,pub x:u32,pub y:u32 }
#[derive(Clone,Copy,Debug)]
pub(super) struct SparseTransfer{
    pub image:u64,pub tile:Tile,pub staging:u64,pub offset:u64,pub upload:bool,
}
struct SparseTransferPlan{
    image:vk::Image,buffer:vk::Buffer,range:vk::ImageSubresourceRange,
    region:vk::BufferImageCopy,old:bool,upload:bool,
}

#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub(super) enum SparseBinding {
    Tile{image:u64,tile:Tile},
    Tail{image:u64,layer:u32},
}
#[derive(Clone,Copy)]
enum PreparedSparseBind {
    Tile{image:u64,tile:Tile,bind:vk::SparseImageMemoryBind,resident:bool},
    Tail{image:u64,group:u32,bind:vk::SparseMemoryBind,resident:bool},
}
impl PreparedSparseBind {
    fn resident(self)->bool{match self{Self::Tile{resident,..}|Self::Tail{resident,..}=>resident}}
    fn image(self)->u64{match self{Self::Tile{image,..}|Self::Tail{image,..}=>image}}
}

#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub(super) struct SparseViewRange {
    pub first_mip:u32,pub mips:u32,pub first_layer:u32,pub layers:u32,pub arrayed:bool,
}
impl SparseViewRange {
    fn native(self)->vk::ImageSubresourceRange{
        vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(self.first_mip).level_count(self.mips)
            .base_array_layer(self.first_layer).layer_count(self.layers)
    }
    fn read_tiles(self,g:Geometry)->Result<Vec<Tile>>{
        let mip_end=self.first_mip.checked_add(self.mips).filter(|&v|v<=g.mips).ok_or(Error::Invalid)?;
        let layer_end=self.first_layer.checked_add(self.layers).filter(|&v|v<=g.layers).ok_or(Error::Invalid)?;
        if self.mips==0||self.layers==0||(!self.arrayed&&self.layers!=1)||
            g.gran.width==0||g.gran.height==0{return Err(Error::Invalid);}
        let mut keys=Vec::new();
        for mip in self.first_mip..mip_end{
            let (nx,ny)=if mip>=g.tail{(1,1)}else{
                ((g.width>>mip).max(1).div_ceil(g.gran.width),(g.height>>mip).max(1).div_ceil(g.gran.height))
            };
            let count=u64::from(nx).checked_mul(u64::from(ny)).and_then(|v|v.checked_mul(u64::from(self.layers))).ok_or(Error::Limit)?;
            if count>4096-keys.len() as u64{return Err(Error::Limit);}
            for layer in self.first_layer..layer_end{
                for y in 0..ny{for x in 0..nx{keys.push(Tile{mip,layer,x,y});}}
            }
        }
        Ok(keys)
    }
}
#[derive(Clone,Copy)]
struct Geometry { width:u32,height:u32,layers:u32,mips:u32,tail:u32,gran:vk::Extent3D,block:u32,element:u32 }
impl Geometry {
    fn guest_region(self,offset:u64,pitch:u32,sub:u32,rect:[u32;4])->Result<(u64,Vec<(Tile,u64)>)>{
        let g=self;
        if sub>=g.layers.checked_mul(g.mips).ok_or(Error::Invalid)?||pitch==0||pitch%256!=0||offset%u64::from(g.element.max(4))!=0{
            return Err(Error::Invalid);
        }
        let mip=sub%g.mips;let layer=sub/g.mips;
        let width=(g.width>>mip).max(1);let height=(g.height>>mip).max(1);
        let [x,y,w,h]=rect;
        let right=x.checked_add(w).filter(|&n|n<=width).ok_or(Error::Invalid)?;
        let bottom=y.checked_add(h).filter(|&n|n<=height).ok_or(Error::Invalid)?;
        if w==0||h==0||x%g.block!=0||y%g.block!=0||
           (right!=width&&w%g.block!=0)||(bottom!=height&&h%g.block!=0){return Err(Error::Invalid);}
        let row=u64::from(w.div_ceil(g.block))*u64::from(g.element);
        let span=u64::from(h.div_ceil(g.block)-1)*u64::from(pitch)+row;
        if row>u64::from(pitch){return Err(Error::Invalid);}
        let (sx,sy,ex,ey)=if mip>=g.tail{(0,0,1,1)}else{
            (x/g.gran.width,y/g.gran.height,right.div_ceil(g.gran.width),bottom.div_ceil(g.gran.height))
        };
        if u64::from(ex-sx)*u64::from(ey-sy)>4096{return Err(Error::Limit);}
        let mut tiles=Vec::new();
        for ty in sy..ey{for tx in sx..ex{
            let px=x.max(tx*g.gran.width);let py=y.max(ty*g.gran.height);
            let at=offset.checked_add(u64::from((py-y)/g.block)*u64::from(pitch))
                .and_then(|n|n.checked_add(u64::from((px-x)/g.block)*u64::from(g.element))).ok_or(Error::Invalid)?;
            if at%u64::from(g.element.max(4))!=0{return Err(Error::Invalid);}
            tiles.push((Tile{mip,layer,x:tx,y:ty},at));
        }}
        Ok((span,tiles))
    }
    fn tail_mip(self,k:Tile)->Result<(vk::Offset3D,vk::Extent3D,u64)>{
        if k.mip<self.tail||k.mip>=self.mips||k.layer>=self.layers||k.x!=0||k.y!=0{return Err(Error::Invalid);}
        let w=(self.width>>k.mip).max(1);let h=(self.height>>k.mip).max(1);
        let bytes=u64::from(w.div_ceil(self.block)).checked_mul(u64::from(h.div_ceil(self.block)))
            .and_then(|v|v.checked_mul(u64::from(self.element))).ok_or(Error::Limit)?;
        Ok((vk::Offset3D::default(),vk::Extent3D{width:w,height:h,depth:1},bytes))
    }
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
#[derive(Clone,Copy,Debug)]
struct Tail {offset:u64,size:u64,stride:u64,single:bool}
impl Tail {
    fn range(self,layer:u32,layers:u32)->Result<(u32,u64,u64)>{
        if layer>=layers||self.size==0{return Err(Error::Invalid);}
        let key=if self.single{0}else{layer};
        let at=self.stride.checked_mul(u64::from(key)).and_then(|n|self.offset.checked_add(n)).ok_or(Error::Invalid)?;
        Ok((key,at,self.size))
    }
    fn checked(r:vk::SparseImageMemoryRequirements,req:vk::MemoryRequirements,layers:u32)->Result<Self>{
        let t=Self{offset:r.image_mip_tail_offset,size:r.image_mip_tail_size,stride:r.image_mip_tail_stride,
            single:r.format_properties.flags.contains(vk::SparseImageFormatFlags::SINGLE_MIPTAIL)};
        if req.alignment==0||layers==0||t.size==0||t.offset%req.alignment!=0||t.size%req.alignment!=0||
            (!t.single&&layers>1&&(t.stride<t.size||t.stride%req.alignment!=0)){return Err(Error::Invalid);}
        let (_,at,n)=t.range(layers-1,layers)?;
        if at.checked_add(n).is_none_or(|end|end>req.size){return Err(Error::Invalid);}
        Ok(t)
    }
}
pub(super) struct TailBacking {pub memory:vk::DeviceMemory,pub bytes:u64,pub offset:u64,pub explicit:Option<u64>}
pub(super) struct SparsePage {pub memory:vk::DeviceMemory,pub offset:u64,pub pooled:bool,pub explicit:Option<u64>,initialized:bool}
pub(super) struct ExplicitSparseHeap{
    pub memory:vk::DeviceMemory,pub ty:u32,pub heap:usize,pub block:u64,pub bytes:u64,
    pub mapped:BTreeMap<u64,(u64,SparseBinding)>,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct ExplicitMap{image:u64,tile:Tile,heap:u64,offset:u64}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct ExplicitRegion{target:SparseBinding,heap:u64,offset:u64}
fn explicit_overlap(ranges:&BTreeMap<u64,(u64,SparseBinding)>,offset:u64,end:u64)->bool{
    ranges.range(..end).next_back().is_some_and(|(&start,&(size,_))|start.checked_add(size).is_none_or(|n|n>offset))
}
pub(super) enum RetiredSparseBacking{
    Tile{page:SparsePage,heap:usize,ty:u32,block:u64},
    Tail{backing:TailBacking,heap:usize},
}
impl RetiredSparseBacking{
    pub(super) fn dedicated_charge(&self)->Option<(usize,u64)>{
        match self{
            Self::Tile{page,heap,block,..} if !page.pooled&&page.explicit.is_none()=>Some((*heap,*block)),
            Self::Tail{backing,heap} if backing.explicit.is_none()=>Some((*heap,backing.bytes)),
            _=>None,
        }
    }
    // Called only after device-idle teardown; shared slabs are freed separately.
    pub(super) unsafe fn free_dedicated(&self,device:&Device){
        match self{
            Self::Tile{page,..} if !page.pooled&&page.explicit.is_none()=>unsafe{device.free_memory(page.memory,None);},
            Self::Tail{backing,..} if backing.explicit.is_none()=>unsafe{device.free_memory(backing.memory,None);},
            _=>{},
        }
    }
}
const POOL_PAGES:u32=16;
const POOLED_PAGE_LIMIT:usize=4096;
pub(super) struct SparseImagePool{
    pub memory:vk::DeviceMemory,pub ty:u32,pub heap:usize,pub block:u64,pub capacity:u32,pub used:u32,
}
impl SparseImagePool{
    fn take(&mut self)->Option<u64>{
        let index=(!self.used).trailing_zeros();
        if index>=self.capacity{return None;}
        self.used|=1u32<<index;Some(u64::from(index)*self.block)
    }
    fn release(&mut self,offset:u64)->Result<()>{
        if self.block==0||offset%self.block!=0{return Err(Error::Backend);}
        let index=offset/self.block;
        if index>=u64::from(self.capacity)||self.used&(1u32<<index)==0{return Err(Error::Backend);}
        self.used&=!(1u32<<index);Ok(())
    }
    pub(super) fn bytes(&self)->u64{self.block*u64::from(self.capacity)}
}

pub(super) struct SparseImage {
    pub handle:vk::Image,pub logical:u64,pub block_bytes:u64,pub heap:usize,
    ty:u32,format:vk::Format,geometry:Geometry,tail:Option<Tail>,pub sampled_views:BTreeMap<SparseViewRange,vk::ImageView>,registered_views:BTreeMap<crate::descriptor::Key,std::sync::Arc<RegisteredView>>,pub tails:BTreeMap<u32,TailBacking>,tail_initialized:BTreeSet<(u32,u32)>,pub pages:BTreeMap<Tile,SparsePage>,pub snapshots:BTreeMap<Tile,Vec<u8>>,pub tail_snapshots:BTreeMap<u32,BTreeMap<Tile,Vec<u8>>>,layouts:BTreeSet<(u32,u32)>,
}
fn wire_u32(row:&[u8],at:usize)->u32{u32::from_le_bytes(row[at..at+4].try_into().unwrap())}
fn wire_u64(row:&[u8],at:usize)->u64{u64::from_le_bytes(row[at..at+8].try_into().unwrap())}
fn decode_explicit_sparse_maps(data:&[u8])->Result<Vec<ExplicitMap>>{
    if data.is_empty()||data.len()%40!=0||data.len()>4096*40{return Err(Error::Invalid);}
    let mut out=Vec::new();out.try_reserve_exact(data.len()/40).map_err(|_|Error::Limit)?;
    for r in data.chunks_exact(40){
        let image=wire_u64(r,0);let heap=wire_u64(r,8);let offset=wire_u64(r,16);
        let tile=Tile{mip:wire_u32(r,24),layer:wire_u32(r,28),x:wire_u32(r,32),y:wire_u32(r,36)};
        if image==0||(heap==0&&offset!=0){return Err(Error::Invalid);}
        out.push(ExplicitMap{image,tile,heap,offset});
    }
    Ok(out)
}
fn decode_explicit_sparse_regions(data:&[u8])->Result<Vec<ExplicitRegion>>{
    if data.is_empty()||data.len()%48!=0||data.len()>4096*48{return Err(Error::Invalid);}
    let mut out=Vec::new();out.try_reserve_exact(data.len()/48).map_err(|_|Error::Limit)?;
    for r in data.chunks_exact(48){
        let image=wire_u64(r,0);let heap=wire_u64(r,8);let offset=wire_u64(r,16);
        let kind=wire_u32(r,24);let mip=wire_u32(r,28);let layer=wire_u32(r,32);
        let x=wire_u32(r,36);let y=wire_u32(r,40);
        if image==0||(heap==0&&offset!=0)||wire_u32(r,44)!=0{return Err(Error::Invalid);}
        let target=match kind{
            0=>SparseBinding::Tile{image,tile:Tile{mip,layer,x,y}},
            1 if mip==0&&x==0&&y==0=>SparseBinding::Tail{image,layer},
            _=>return Err(Error::Invalid),
        };
        out.push(ExplicitRegion{target,heap,offset});
    }
    Ok(out)
}
fn decode_sparse_wire_bindings(data:&[u8])->Result<Vec<(SparseBinding,bool)>>{
    if data.is_empty()||data.len()%32!=0||data.len()>4096*32{return Err(Error::Invalid);}
    let mut out=Vec::new();out.try_reserve_exact(data.len()/32).map_err(|_|Error::Limit)?;
    for r in data.chunks_exact(32){
        let image=wire_u64(r,0);let kind=wire_u32(r,8);let mip=wire_u32(r,12);
        let layer=wire_u32(r,16);let x=wire_u32(r,20);let y=wire_u32(r,24);let resident=wire_u32(r,28);
        if image==0||resident>1{return Err(Error::Invalid);}
        let key=match kind{
            0=>SparseBinding::Tile{image,tile:Tile{mip,layer,x,y}},
            1 if mip==0&&x==0&&y==0=>SparseBinding::Tail{image,layer},
            _=>return Err(Error::Invalid),
        };
        out.push((key,resident==1));
    }
    Ok(out)
}
fn decode_sparse_wire_transfers(data:&[u8])->Result<Vec<SparseTransfer>>{
    if data.is_empty()||data.len()%48!=0||data.len()>4096*48{return Err(Error::Invalid);}
    let mut out=Vec::new();out.try_reserve_exact(data.len()/48).map_err(|_|Error::Limit)?;
    for r in data.chunks_exact(48){
        let image=wire_u64(r,0);let staging=wire_u64(r,8);let offset=wire_u64(r,16);
        let tile=Tile{mip:wire_u32(r,24),layer:wire_u32(r,28),x:wire_u32(r,32),y:wire_u32(r,36)};
        let upload=wire_u32(r,40);
        if image==0||staging==0||upload>1||wire_u32(r,44)!=0{return Err(Error::Invalid);}
        out.push(SparseTransfer{image,tile,staging,offset,upload:upload==1});
    }
    Ok(out)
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
    // Versioned normalized native transport, not Xbox tile-pool mapping.
    // The guest must not infer its own layout from these driver properties.
    pub(crate) fn sparse_wire_create(&mut self,width:u32,height:u32,layers:u32,mips:u32,dxgi:u32)->Result<u64>{
        let format=match dxgi{
            61=>vk::Format::R8_UNORM,28=>vk::Format::R8G8B8A8_UNORM,87=>vk::Format::B8G8R8A8_UNORM,
            10=>vk::Format::R16G16B16A16_SFLOAT,71=>vk::Format::BC1_RGBA_UNORM_BLOCK,
            77=>vk::Format::BC3_UNORM_BLOCK,98=>vk::Format::BC7_UNORM_BLOCK,_=>return Err(Error::Invalid),
        };
        self.sparse_image_create(width,height,layers,mips,format)
    }
    pub(crate) fn sparse_wire_geometry(&self,id:u64)->Result<[u64;13]>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let g=img.geometry;
        let (offset,size,stride,single)=img.tail.map(|t|(t.offset,t.size,t.stride,u64::from(t.single))).unwrap_or((0,0,0,0));
        Ok([u64::from(g.width),u64::from(g.height),u64::from(g.layers),u64::from(g.mips),u64::from(g.tail),
            u64::from(g.gran.width),u64::from(g.gran.height),img.block_bytes,img.logical,offset,size,stride,single])
    }
    pub(crate) fn sparse_wire_bind(&mut self,data:&[u8])->Result<u64>{
        let rows=decode_sparse_wire_bindings(data)?;
        self.sparse_image_set_batch_async(&rows)
    }
    pub(crate) fn sparse_wire_transfer(&mut self,data:&[u8])->Result<u64>{
        let rows=decode_sparse_wire_transfers(data)?;
        self.sparse_transfer_batch_async(&rows)
    }
    // Full guest subresource footprint, including pitched block rows.
    // Split into standard tiles or one opaque-tail mip; preflight every
    // resident tile and the entire buffer span before any transfer.
    pub(crate) fn sparse_guest_copy(&mut self,id:u64,buffer:u64,offset:u64,pitch:u32,sub:u32,upload:bool)->Result<()>{
        let g=self.sparse_images.get(&id).ok_or(Error::Invalid)?.geometry;
        if offset%512!=0||sub>=g.layers.checked_mul(g.mips).ok_or(Error::Invalid)?{return Err(Error::Invalid);}
        let mip=sub%g.mips;
        self.sparse_guest_region(id,buffer,offset,pitch,sub,upload,[0,0,(g.width>>mip).max(1),(g.height>>mip).max(1)])
    }
    // Offset addresses the first copied block of a pitched linear region,
    // not necessarily the start of the entire D3D footprint.
    pub(crate) fn sparse_guest_region(&mut self,id:u64,buffer:u64,offset:u64,pitch:u32,sub:u32,upload:bool,rect:[u32;4])->Result<()>{
        let g=self.sparse_images.get(&id).ok_or(Error::Invalid)?.geometry;
        let (span,tiles)=g.guest_region(offset,pitch,sub,rect)?;
        self.range(buffer,offset,span)?;
        let ops=tiles.into_iter().map(|(tile,at)|SparseTransfer{image:id,tile,staging:buffer,offset:at,upload}).collect::<Vec<_>>();
        let ticket=self.sparse_transfer_batch_pitched(&ops,false,Some(pitch),Some(rect))?;
        self.wait_ticket(ticket).map_err(|_|Error::Backend)?;
        println!("V07 RESERVED_TEXTURE_COPY sub={sub} upload={upload} tiles={}",ops.len());
        Ok(())
    }
    // Native image-to-image copies require no linear staging or CPU readback.
    // Preflight every source and destination tile of every requested mip
    // before recording any Vulkan commands. Explicit mappings cannot alias.
    pub(crate) fn sparse_guest_image_copy(&mut self,dst:u64,src:u64,dsub:u32,ssub:u32,source:[u32;4],dest:[u32;2])->Result<()>{
        use crate::hazards::Access;
        if dst==src{return Err(Error::Invalid);}
        self.drain()?;
        let a=self.sparse_images.get(&src);
        let b=self.sparse_images.get(&dst);
        if a.is_none()&&b.is_none(){return Err(Error::Invalid);}
        // Dense endpoints use existing subresource provenance and physical
        // placement accounting, never fabricated sparse tile metadata.
        let meta=|id:u64,sparse:Option<&SparseImage>|->Result<(Geometry,vk::Format,vk::Image)>{
            if let Some(img)=sparse{return Ok((img.geometry,img.format,img.handle));}
            let img=self.images.get(&id).ok_or(Error::Invalid)?;
            img.region_slice(0)?;
            if img.typed_backing.is_some()||img.linear_backing.is_some(){return Err(Error::Invalid);}
            let g=Geometry{width:img.width,height:img.height,layers:img.depth,mips:img.dimension.mips(),
                tail:0,gran:vk::Extent3D{width:1,height:1,depth:1},block:img.block(),
                element:u32::try_from(img.texel).map_err(|_|Error::Invalid)?};
            Ok((g,img.format,img.handle))
        };
        let (ga,af,from)=meta(src,a)?;let (gb,bf,to)=meta(dst,b)?;
        if af!=bf||ga.block!=gb.block||ga.element!=gb.element{return Err(Error::Invalid);}
        let mixed=a.is_none()||b.is_none();
        let full=dsub==u32::MAX&&ssub==u32::MAX;
        let mut requests=Vec::new();
        if full{
            if source!=[0;4]||dest!=[0;2]||(ga.width,ga.height,ga.layers,ga.mips)!=(gb.width,gb.height,gb.layers,gb.mips){return Err(Error::Invalid);}
            let count=ga.layers.checked_mul(ga.mips).filter(|&n|n<=8192).ok_or(Error::Limit)?;
            for sub in 0..count{
                let m=sub%ga.mips;
                requests.push((sub,sub,[0,0,(ga.width>>m).max(1),(ga.height>>m).max(1)],[0,0]));
            }
        }else{requests.push((dsub,ssub,source,dest));}
        let mut reads=Vec::new();let mut writes=Vec::new();
        let mut touched=Vec::new();let mut initialized=Vec::new();let mut regions=Vec::new();
        let mut dense_writes=ImageWrites::default();
        for (ds,ss,rect,xy) in requests{
            let [x,y,w,h]=rect;
            let [dx,dy]=xy;
            // Reuse the portable rectangle planner for both image extents.
            // Its synthetic pitch is only for tile projection, not copying.
            let row=w.div_ceil(ga.block).checked_mul(ga.element.max(4)).ok_or(Error::Limit)?;
            let pitch=row.checked_add(255).ok_or(Error::Limit)?&!255;
            let mut dest_old=false;
            for (id,sparse,g,sub,r,write) in [(src,a,ga,ss,rect,false),(dst,b,gb,ds,[dx,dy,w,h],true)]{
                let Some(img)=sparse else{
                    let img=self.images.get(&id).ok_or(Error::Invalid)?;
                    let (index,slice,height)=img.region_slice(u64::from(sub))?;
                    let q=CopyRect{x:r[0],y:r[1],w:r[2],h:r[3]};
                    if !q.fits(slice.width,height){return Err(Error::Invalid);}
                    let (offset,bytes)=img.physical_extent();
                    let access=Access::new(img.memory.as_raw(),offset,bytes,write).ok_or(Error::Backend)?;
                    if write{
                        dest_old=dense_writes.region_old(img,id,index);
                        dense_writes.region_write(img,id,index,q,slice.width,height)?;
                        writes.push(access);
                    }else{
                        if !dense_writes.region_readable(img,id,index,q){return Err(Error::Invalid);}
                        reads.push(access);
                    }
                    continue;
                };
                if sub>=g.layers.checked_mul(g.mips).ok_or(Error::Limit)?{return Err(Error::Invalid);}
                let state=img.layouts.contains(&(sub%g.mips,sub/g.mips));
                if write{dest_old=state;}else if !state{return Err(Error::Invalid);}
                let (_,tiles)=Geometry{element:g.element.max(4),..g}.guest_region(0,pitch,sub,r)?;
                if touched.len().checked_add(tiles.len()).is_none_or(|n|n>8192){return Err(Error::Limit);}
                for (k,_) in tiles{
                    if self.sparse_protected.contains(&(id,k)){return Err(Error::Invalid);}
                    let (o,e,defined,physical)=if k.mip>=g.tail{
                        let (o,e,_)=g.tail_mip(k)?;
                        let (group,_,_)=img.tail.ok_or(Error::Invalid)?.range(k.layer,g.layers)?;
                        if img.tail_snapshots.contains_key(&group){return Err(Error::Invalid);}
                        let page=img.tails.get(&group).ok_or(Error::Invalid)?;
                        (o,e,img.tail_initialized.contains(&(k.mip,k.layer)),
                            Access::new(page.memory.as_raw(),page.offset,page.bytes,write).ok_or(Error::Backend)?)
                    }else{
                        let (o,e,_)=g.tile(k)?;
                        if img.snapshots.contains_key(&k){return Err(Error::Invalid);}
                        let page=img.pages.get(&k).ok_or(Error::Invalid)?;
                        (o,e,page.initialized,Access::new(page.memory.as_raw(),page.offset,img.block_bytes,write).ok_or(Error::Backend)?)
                    };
                    let complete=r[0]<=o.x as u32&&r[1]<=o.y as u32&&
                        r[0]+r[2]>=o.x as u32+e.width&&r[1]+r[3]>=o.y as u32+e.height;
                    if (!write||!complete)&&!defined{return Err(Error::Invalid);}
                    if write{writes.push(physical);initialized.push(k);}else{reads.push(physical);}
                    touched.push((id,k));
                }
            }
            let sm=ss%ga.mips;let sl=ss/ga.mips;let dm=ds%gb.mips;let dl=ds/gb.mips;
            let sub=|m,l|vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(m).base_array_layer(l).layer_count(1);
            let region=vk::ImageCopy::default().src_subresource(sub(sm,sl)).dst_subresource(sub(dm,dl))
                .src_offset(vk::Offset3D{x:x as i32,y:y as i32,z:0})
                .dst_offset(vk::Offset3D{x:dx as i32,y:dy as i32,z:0}).extent(vk::Extent3D{width:w,height:h,depth:1});
            regions.push((region,dest_old));
        }
        reads.sort_unstable_by_key(|a|(a.backing,a.start,a.end));writes.sort_unstable_by_key(|a|(a.backing,a.start,a.end));
        if crate::hazards::overlap(&reads,&writes){return Err(Error::Invalid);}
        self.submit(|d,cb|unsafe{
            let all=vk::PipelineStageFlags2::ALL_COMMANDS;
            let rw=vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE;
            for &(region,old) in &regions{
                let sub=region.dst_subresource;
                let range=vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR)
                    .base_mip_level(sub.mip_level).level_count(1).base_array_layer(sub.base_array_layer).layer_count(1);
                let transition=[vk::ImageMemoryBarrier2::default().image(to).subresource_range(range)
                    .old_layout(if old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED}).new_layout(vk::ImageLayout::GENERAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .src_stage_mask(all).src_access_mask(if old{rw}else{vk::AccessFlags2::NONE})
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER).dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
                let memory=[vk::MemoryBarrier2::default().src_stage_mask(all).src_access_mask(rw)
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                    .dst_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)];
                d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&memory).image_memory_barriers(&transition));
                d.cmd_copy_image(cb,from,vk::ImageLayout::GENERAL,to,vk::ImageLayout::GENERAL,&[region]);
            }
        })?;
        if !initialized.is_empty(){
            let img=self.sparse_images.get_mut(&dst).ok_or(Error::Backend)?;
            for k in initialized{
                img.layouts.insert((k.mip,k.layer));
                if k.mip>=gb.tail{img.tail_initialized.insert((k.mip,k.layer));}
                else{img.pages.get_mut(&k).ok_or(Error::Backend)?.initialized=true;}
            }
        }
        dense_writes.commit(&mut self.images)?;
        for (id,k) in touched{self.touch_sparse_tile(id,k);}
        println!("V07 SPARSE_IMAGE_COPY_COMPLETED subresources={} full={full} mixed={mixed}",regions.len());
        Ok(())
    }
    pub(crate) fn sparse_wire_destroy(&mut self,id:u64)->Result<()>{self.sparse_image_destroy(id)}
    pub(crate) fn sparse_explicit_heap_create(&mut self,image:u64,bytes:u64)->Result<u64>{
        let img=self.sparse_images.get(&image).ok_or(Error::Invalid)?;
        let (ty,block)=(img.ty,img.block_bytes);
        if bytes==0||bytes%block!=0||bytes>self.resource_limit{return Err(Error::Invalid);}
        if self.explicit_sparse_heaps.len()>=256||!slots_fit(self.allocation_slots(),1,self.max_count)||
            self.logical.checked_add(bytes).is_none_or(|n|n>self.logical_limit){return Err(Error::Limit);}
        let id=self.next;let next=id.checked_add(1).ok_or(Error::Limit)?;
        let heap=self.admit_allocation(bytes,ty)?;
        if !slots_fit(self.allocation_slots(),1,self.max_count){return Err(Error::Limit);}
        let memory=unsafe{self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(ty),None)?};
        self.explicit_sparse_heaps.insert(id,ExplicitSparseHeap{memory,ty,heap,block,bytes,mapped:BTreeMap::new()});
        self.next=next;self.logical+=bytes;self.allocated+=bytes;self.heap_usage[heap]+=bytes;
        Ok(id)
    }
    pub(crate) fn sparse_explicit_heap_destroy(&mut self,id:u64)->Result<()>{
        if !self.explicit_sparse_heaps.get(&id).ok_or(Error::Invalid)?.mapped.is_empty(){return Err(Error::Invalid);}
        self.drain()?;
        let p=self.explicit_sparse_heaps.remove(&id).ok_or(Error::Backend)?;
        unsafe{self.device.free_memory(p.memory,None);}
        self.logical-=p.bytes;self.allocated-=p.bytes;self.heap_usage[p.heap]-=p.bytes;
        Ok(())
    }
    pub(crate) fn sparse_wire_explicit_maps(&mut self,data:&[u8])->Result<u64>{
        self.sparse_explicit_maps(&decode_explicit_sparse_maps(data)?)
    }
    // Exclusive explicit image heaps are separate from private managed
    // slabs and buffer heaps. No simultaneous aliases or implicit data
    // preservation are admitted on physical offset reassignment.
    fn sparse_explicit_maps(&mut self,rows:&[ExplicitMap])->Result<u64>{
        let regions=rows.iter().map(|r|ExplicitRegion{target:SparseBinding::Tile{image:r.image,tile:r.tile},heap:r.heap,offset:r.offset}).collect::<Vec<_>>();
        self.sparse_explicit_regions(&regions)
    }
    pub(crate) fn sparse_wire_explicit_regions(&mut self,data:&[u8])->Result<u64>{
        self.sparse_explicit_regions(&decode_explicit_sparse_regions(data)?)
    }
    // Exclusive ranges share a single interval index per heap. A tail is
    // an indivisible opaque group, not a series of guessed texture tiles.
    fn sparse_explicit_regions(&mut self,rows:&[ExplicitRegion])->Result<u64>{
        if rows.is_empty()||rows.len()>4096||!self.sparse_protected.is_empty(){return Err(Error::Invalid);}
        let mut virtuals=BTreeSet::new();
        let mut physicals=BTreeMap::<u64,BTreeMap<u64,(u64,SparseBinding)>>::new();
        let mut groups=BTreeMap::<u64,Vec<vk::SparseImageMemoryBind>>::new();
        let mut opaque=BTreeMap::<u64,Vec<vk::SparseMemoryBind>>::new();
        let mut changes=Vec::new();changes.try_reserve_exact(rows.len()).map_err(|_|Error::Limit)?;
        let mut additions=0usize;let mut removals=0usize;
        for &r in rows{
            let id=match r.target{SparseBinding::Tile{image,..}|SparseBinding::Tail{image,..}=>image};
            let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
            let (target,bytes,old,mut tile_bind,mut tail_bind)=match r.target{
                SparseBinding::Tile{image,tile}=>{
                    let (offset,extent,_)=img.geometry.tile(tile)?;
                    if img.snapshots.contains_key(&tile)||self.managed_sparse.contains_key(&(id,tile)){return Err(Error::Invalid);}
                    let old=img.pages.get(&tile).map(|p|(p.explicit,p.offset));
                    let sub=vk::ImageSubresource::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(tile.mip).array_layer(tile.layer);
                    (SparseBinding::Tile{image,tile},img.block_bytes,old,Some(vk::SparseImageMemoryBind::default().subresource(sub).offset(offset).extent(extent)),None)
                },
                SparseBinding::Tail{image,layer}=>{
                    let (group,at,size)=img.tail.ok_or(Error::Invalid)?.range(layer,img.geometry.layers)?;
                    if img.tail_snapshots.contains_key(&group){return Err(Error::Invalid);}
                    let old=img.tails.get(&group).map(|p|(p.explicit,p.offset));
                    (SparseBinding::Tail{image,layer:group},size,old,None,Some(vk::SparseMemoryBind::default().resource_offset(at).size(size)))
                },
            };
            if !virtuals.insert(target)||old.is_some_and(|(heap,_)|heap.is_none()){return Err(Error::Invalid);}
            if r.heap==0{
                if r.offset!=0||old.is_none(){return Err(Error::Invalid);}
                removals+=1;
            }else{
                let p=self.explicit_sparse_heaps.get(&r.heap).ok_or(Error::Invalid)?;
                let end=r.offset.checked_add(bytes).ok_or(Error::Invalid)?;
                if p.ty!=img.ty||p.block!=img.block_bytes||r.offset%p.block!=0||bytes%p.block!=0||end>p.bytes{return Err(Error::Invalid);}
                let pending=physicals.entry(r.heap).or_default();
                if explicit_overlap(pending,r.offset,end){return Err(Error::Invalid);}
                pending.insert(r.offset,(bytes,target));
                if old==Some((Some(r.heap),r.offset)){
                    if p.mapped.get(&r.offset)!=Some(&(bytes,target)){return Err(Error::Backend);}
                    continue;
                }
                // Do not take a range that remains bound until this ticket
                // retires, even when another row requests its unmapping.
                if explicit_overlap(&p.mapped,r.offset,end){return Err(Error::Invalid);}
                if old.is_none(){additions+=1;}
                if let Some(b)=tile_bind.as_mut(){*b=b.memory(p.memory).memory_offset(r.offset);}
                if let Some(b)=tail_bind.as_mut(){*b=b.memory(p.memory).memory_offset(r.offset);}
            }
            if let Some(b)=tile_bind{groups.entry(id).or_default().push(b);}
            if let Some(b)=tail_bind{opaque.entry(id).or_default().push(b);}
            changes.push((ExplicitRegion{target,..r},bytes));
        }
        let mapped=self.explicit_sparse_heaps.values().map(|p|p.mapped.len()).sum::<usize>();
        if mapped.checked_add(additions).and_then(|n|n.checked_sub(removals)).is_none_or(|n|n>4096){return Err(Error::Limit);}
        if changes.is_empty(){self.completed_timeline()?;return self.progress.pending.or(self.progress.completed).ok_or(Error::Backend);}
        self.drain()?;
        let ticket=self.enqueue_sparse_groups(&groups,&opaque)?;
        self.drain().map_err(|_|Error::Backend)?;
        for (r,bytes) in changes{
            let id=match r.target{SparseBinding::Tile{image,..}|SparseBinding::Tail{image,..}=>image};
            let img=self.sparse_images.get_mut(&id).ok_or(Error::Backend)?;
            let old=match r.target{
                SparseBinding::Tile{tile,..}=>img.pages.remove(&tile).map(|p|(p.explicit,p.offset)),
                SparseBinding::Tail{layer,..}=>{
                    let tail=img.tail.ok_or(Error::Backend)?;
                    img.tail_initialized.retain(|&(_,l)|!tail.single&&l!=layer);
                    img.tails.remove(&layer).map(|p|(p.explicit,p.offset))
                },
            };
            if let Some((heap,offset))=old{
                if self.explicit_sparse_heaps.get_mut(&heap.ok_or(Error::Backend)?).ok_or(Error::Backend)?.mapped.remove(&offset)!=Some((bytes,r.target)){return Err(Error::Backend);}
                self.sparse_pages-=1;
            }
            if r.heap!=0{
                let p=self.explicit_sparse_heaps.get_mut(&r.heap).ok_or(Error::Backend)?;
                if p.mapped.insert(r.offset,(bytes,r.target)).is_some(){return Err(Error::Backend);}
                match r.target{
                    SparseBinding::Tile{tile,..}=>{img.pages.insert(tile,SparsePage{memory:p.memory,offset:r.offset,pooled:false,explicit:Some(r.heap),initialized:false});},
                    SparseBinding::Tail{layer,..}=>{img.tails.insert(layer,TailBacking{memory:p.memory,bytes,offset:r.offset,explicit:Some(r.heap)});},
                }
                self.sparse_pages+=1;
            }
        }
        println!("CORE SPARSE_EXPLICIT_MAP ticket={ticket} tiles={} tails={} additions={additions} removals={removals}",groups.values().map(Vec::len).sum::<usize>(),opaque.values().map(Vec::len).sum::<usize>());
        Ok(ticket)
    }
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
            // Reject additional metadata aspects until their backing is implemented.
            if sparse.len()!=1||req.alignment==0||req.size==0||req.size>self.resource_limit{
                return Err(Error::Invalid);
            }
            let r=sparse[0];let g=r.format_properties;
            if g.aspect_mask!=vk::ImageAspectFlags::COLOR||
                g.flags.contains(vk::SparseImageFormatFlags::NONSTANDARD_BLOCK_SIZE)||
                g.image_granularity.width==0||g.image_granularity.height==0||g.image_granularity.depth!=1||
                g.image_granularity.width%block!=0||g.image_granularity.height%block!=0{return Err(Error::Invalid);}
            let ty=(0..self.props.memory_type_count).find(|&i|req.memory_type_bits&(1<<i)!=0&&
                self.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)).ok_or(Error::Invalid)?;
            self.admit_image_slots(req.size)?;
            let geometry=Geometry{width,height,layers,mips,tail:r.image_mip_tail_first_lod.min(mips),
                gran:g.image_granularity,block,element};
            let tail=if geometry.tail<mips{Some(Tail::checked(r,req,layers)?)}else{None};
            let full=u64::from(geometry.gran.width/block)*u64::from(geometry.gran.height/block)*u64::from(element);
            if full!=req.alignment{return Err(Error::Invalid);}
            println!("CORE SPARSE_IMAGE_RESERVED id={id} logical={} block={} gran={}x{} tail={}",
                req.size,req.alignment,geometry.gran.width,geometry.gran.height,geometry.tail);
            Ok(SparseImage{handle,logical:req.size,block_bytes:req.alignment,heap:heap_for_type(&self.props,ty),
                ty,format,geometry,tail,sampled_views:BTreeMap::new(),registered_views:BTreeMap::new(),tails:BTreeMap::new(),tail_initialized:BTreeSet::new(),pages:BTreeMap::new(),snapshots:BTreeMap::new(),tail_snapshots:BTreeMap::new(),layouts:BTreeSet::new()})
        })();
        let img=match result{Ok(img)=>img,Err(e)=>{unsafe{d.destroy_image(handle,None);}return Err(e);}};
        self.logical+=img.logical;self.next=next;self.sparse_images.insert(id,img);Ok(id)
    }
    // Submit complete groups in one queue-bind operation. Keep every native
    // bind array alive until vkQueueBindSparse has consumed the pointers.
    fn enqueue_sparse_groups(&mut self,tiles:&BTreeMap<u64,Vec<vk::SparseImageMemoryBind>>,
        tails:&BTreeMap<u64,Vec<vk::SparseMemoryBind>>)->Result<u64>{
        self.completed_timeline()?;
        let (current,next)=self.progress.next()?;
        // Bound the outstanding timeline window, including queue-bind
        // submissions which do not themselves use a command buffer.
        if let Some(old)=self.progress.slot_wait(next)?{self.wait_through(old)?;}
        let mut images=Vec::with_capacity(tiles.len());
        let mut opaque=Vec::with_capacity(tails.len());
        for (&id,binds) in tiles{
            let image=self.sparse_images.get(&id).ok_or(Error::Backend)?.handle;
            images.push(vk::SparseImageMemoryBindInfo::default().image(image).binds(binds));
        }
        for (&id,binds) in tails{
            let image=self.sparse_images.get(&id).ok_or(Error::Backend)?.handle;
            opaque.push(vk::SparseImageOpaqueMemoryBindInfo::default().image(image).binds(binds));
        }
        let sem=[self.timeline];let waits=[current];let signals=[next];
        let mut timeline=vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&waits).signal_semaphore_values(&signals);
        let info=vk::BindSparseInfo::default().wait_semaphores(&sem).signal_semaphores(&sem)
            .image_binds(&images).image_opaque_binds(&opaque).push_next(&mut timeline);
        unsafe{self.device.queue_bind_sparse(self.queue,&[info],vk::Fence::null())?;}
        self.progress.issued(next);Ok(next)
    }
    // Normalize single-tail aliases and validate the entire raw mapping
    // request before changing any backing. A saved or managed tile may not
    // be destructively rebound through this path.
    fn prepare_sparse_bindings(&self,changes:&[(SparseBinding,bool)],restore:bool)->Result<Vec<PreparedSparseBind>>{
        if changes.is_empty()||changes.len()>4096||(!restore&&!self.sparse_protected.is_empty()){return Err(Error::Invalid);}
        let mut seen=BTreeSet::new();
        let mut result=Vec::new();result.try_reserve_exact(changes.len()).map_err(|_|Error::Limit)?;
        for &(change,resident) in changes{
            let prepared=match change{
                SparseBinding::Tile{image,tile}=>{
                    let img=self.sparse_images.get(&image).ok_or(Error::Invalid)?;
                    let (offset,extent,_)=img.geometry.tile(tile)?;
                    let saved=img.snapshots.contains_key(&tile);
                    if resident==img.pages.contains_key(&tile)||!seen.insert(change)||
                        (if restore{!resident||!saved||!self.sparse_protected.contains(&(image,tile))}
                         else{saved||self.managed_sparse.contains_key(&(image,tile))||img.pages.get(&tile).is_some_and(|p|p.explicit.is_some())}){return Err(Error::Invalid);}
                    let sub=vk::ImageSubresource::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(tile.mip).array_layer(tile.layer);
                    PreparedSparseBind::Tile{image,tile,resident,bind:vk::SparseImageMemoryBind::default()
                        .subresource(sub).offset(offset).extent(extent)}
                },
                SparseBinding::Tail{image,layer}=>{
                    let img=self.sparse_images.get(&image).ok_or(Error::Invalid)?;
                    let (group,offset,bytes)=img.tail.ok_or(Error::Invalid)?.range(layer,img.geometry.layers)?;
                    let saved=img.tail_snapshots.contains_key(&group);
                    if resident==img.tails.contains_key(&group)||
                        (if restore{!resident||!saved}else{saved||img.tails.get(&group).is_some_and(|p|p.explicit.is_some())})||
                        !seen.insert(SparseBinding::Tail{image,layer:group}){return Err(Error::Invalid);}
                    PreparedSparseBind::Tail{image,group,resident,bind:vk::SparseMemoryBind::default().resource_offset(offset).size(bytes)}
                },
            };
            result.push(prepared);
        }
        Ok(result)
    }
    fn release_prepared_sparse_backing(&mut self,plan:PreparedSparseBind,discard_contents:bool)->Result<()>{
        match plan{
            PreparedSparseBind::Tile{image,tile,..}=>{
                let img=self.sparse_images.get_mut(&image).ok_or(Error::Backend)?;
                let page=img.pages.remove(&tile).ok_or(Error::Backend)?;
                let (heap,block)=(img.heap,img.block_bytes);
                self.release_sparse_page_backing(page,heap,block)?;
            },
            PreparedSparseBind::Tail{image,group,..}=>{
                let img=self.sparse_images.get_mut(&image).ok_or(Error::Backend)?;
                let backing=img.tails.remove(&group).ok_or(Error::Backend)?;
                if discard_contents{
                    let tail=img.tail.ok_or(Error::Backend)?;
                    img.tail_initialized.retain(|&(_,layer)|!tail.single&&layer!=group);
                }
                unsafe{self.device.free_memory(backing.memory,None);}
                self.allocated-=backing.bytes;self.heap_usage[img.heap]-=backing.bytes;
            },
        }
        self.sparse_pages-=1;Ok(())
    }
    fn stage_sparse_binding(&mut self,plan:PreparedSparseBind)->Result<PreparedSparseBind>{
        let id=plan.image();
        let img=self.sparse_images.get(&id).ok_or(Error::Backend)?;
        let (ty,heap,block)=(img.ty,img.heap,img.block_bytes);
        let plan=match plan{
            PreparedSparseBind::Tile{image,tile,bind,resident:true}=>{
                let page=self.allocate_sparse_page(ty,block)?;
                let bind=bind.memory(page.memory).memory_offset(page.offset);
                self.sparse_images.get_mut(&image).ok_or(Error::Backend)?.pages.insert(tile,page);
                PreparedSparseBind::Tile{image,tile,bind,resident:true}
            },
            PreparedSparseBind::Tail{image,group,bind,resident:true}=>{
                if self.sparse_dedicated_pages()>=64||!slots_fit(self.allocation_slots(),1,self.max_count){return Err(Error::Limit);}
                let bytes=bind.size;
                self.admit_allocation(bytes,ty)?;
                if !slots_fit(self.allocation_slots(),1,self.max_count){return Err(Error::Limit);}
                let memory=unsafe{self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(ty),None)?};
                self.allocated+=bytes;self.heap_usage[heap]+=bytes;
                self.sparse_images.get_mut(&image).ok_or(Error::Backend)?.tails.insert(group,TailBacking{memory,bytes,offset:0,explicit:None});
                PreparedSparseBind::Tail{image,group,bind:bind.memory(memory),resident:true}
            },
            _=>return Err(Error::Backend),
        };
        // Account staged ownership immediately, so subsequent admissions
        // see all allocations and the correct dedicated-page ceiling.
        self.sparse_pages+=1;Ok(plan)
    }
    // Raw, destructive mapping changes only. No implicit content restore.
    // Stage all additions before unbinding anything; the old memory cannot
    // be counted as free or reused until the binding ticket completes.
    // Pressure admission may evict other managed tiles, preserving snapshots.
    // A recoverable failure leaves every requested binding unchanged.
    pub(super) fn sparse_image_set_batch(&mut self,changes:&[(SparseBinding,bool)])->Result<u64>{
        let ticket=self.sparse_image_set_batch_async(changes)?;
        self.drain().map_err(|_|Error::Backend)?;
        Ok(ticket)
    }
    pub(super) fn sparse_image_set_batch_async(&mut self,changes:&[(SparseBinding,bool)])->Result<u64>{
        let prepared=self.prepare_sparse_bindings(changes,false)?;
        self.sparse_protected=prepared.iter().filter_map(|p|match *p{
            PreparedSparseBind::Tile{image,tile,..}=>Some((image,tile)),_=>None,
        }).collect();
        let result=self.issue_sparse_bindings(&prepared);
        self.sparse_protected.clear();
        result
    }
    fn issue_sparse_bindings(&mut self,prepared:&[PreparedSparseBind])->Result<u64>{
        let removals=prepared.iter().filter(|p|!p.resident()).count();
        // Allocate retirement bookkeeping before issuing GPU work.
        if self.retired_sparse.len().checked_add(removals).is_none_or(|n|n>4096){return Err(Error::Limit);}
        self.retired_sparse.try_reserve(removals).map_err(|_|Error::Limit)?;
        let mut staged=Vec::new();staged.try_reserve_exact(prepared.len()).map_err(|_|Error::Limit)?;
        let mut tiles=BTreeMap::<u64,Vec<vk::SparseImageMemoryBind>>::new();
        let mut tails=BTreeMap::<u64,Vec<vk::SparseMemoryBind>>::new();
        let issued=(||->Result<u64>{
            for &p in prepared{
                let p=if p.resident(){let p=self.stage_sparse_binding(p)?;staged.push(p);p}else{p};
                match p{
                    PreparedSparseBind::Tile{image,bind,..}=>tiles.entry(image).or_default().push(bind),
                    PreparedSparseBind::Tail{image,bind,..}=>tails.entry(image).or_default().push(bind),
                }
            }
            self.enqueue_sparse_groups(&tiles,&tails)
        })();
        let ticket=match issued{
            Ok(t)=>t,
            Err(e)=>{
                // None of these staged pages has been submitted. Release
                // only the additions, preserving every old binding.
                for p in staged.into_iter().rev(){self.release_prepared_sparse_backing(p,false)?;}
                return Err(e);
            },
        };
        // Remove the logical mapping immediately; physical backing remains
        // charged, with its pool offset unavailable until actual retirement.
        for &p in prepared{if !p.resident(){self.defer_sparse_unbind(ticket,p)?;}}
        println!("CORE SPARSE_BIND_BATCH ticket={ticket} tiles={} tails={} additions={} removals={}",
            tiles.values().map(Vec::len).sum::<usize>(),tails.values().map(Vec::len).sum::<usize>(),staged.len(),prepared.len()-staged.len());
        Ok(ticket)
    }
    fn defer_sparse_unbind(&mut self,ticket:u64,plan:PreparedSparseBind)->Result<()>{
        let backing=match plan{
            PreparedSparseBind::Tile{image,tile,resident:false,..}=>{
                let img=self.sparse_images.get_mut(&image).ok_or(Error::Backend)?;
                RetiredSparseBacking::Tile{page:img.pages.remove(&tile).ok_or(Error::Backend)?,
                    heap:img.heap,ty:img.ty,block:img.block_bytes}
            },
            PreparedSparseBind::Tail{image,group,resident:false,..}=>{
                let img=self.sparse_images.get_mut(&image).ok_or(Error::Backend)?;
                let tail=img.tail.ok_or(Error::Backend)?;
                let backing=img.tails.remove(&group).ok_or(Error::Backend)?;
                img.tail_initialized.retain(|&(_,layer)|!tail.single&&layer!=group);
                RetiredSparseBacking::Tail{backing,heap:img.heap}
            },
            _=>return Err(Error::Backend),
        };
        self.retired_sparse.push_back((ticket,backing));
        Ok(())
    }
    pub(super) fn collect_retired_sparse(&mut self,done:u64)->Result<()>{
        while self.retired_sparse.front().is_some_and(|(ticket,_)|*ticket<=done){
            let (ticket,backing)=self.retired_sparse.pop_front().ok_or(Error::Backend)?;
            match backing{
                RetiredSparseBacking::Tile{page,heap,block,..}=>self.release_sparse_page_backing(page,heap,block)?,
                RetiredSparseBacking::Tail{backing,heap}=>{
                    unsafe{self.device.free_memory(backing.memory,None);}
                    self.allocated-=backing.bytes;self.heap_usage[heap]-=backing.bytes;
                },
            }
            self.sparse_pages-=1;
            println!("CORE SPARSE_UNBIND_RETIRED ticket={ticket}");
        }
        Ok(())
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
        if self.sparse_protected.contains(&(id,k)){return Err(Error::Invalid);}
        if self.managed_sparse.contains_key(&(id,k))||self.sparse_images.get(&id).ok_or(Error::Invalid)?.snapshots.contains_key(&k){return Err(Error::Invalid);}
        self.sparse_image_set_raw(id,k,resident)
    }
    fn take_existing_sparse_page(&mut self,ty:u32,block:u64)->Option<SparsePage>{
        let key=self.sparse_image_pools.iter().filter(|(_,p)|p.ty==ty&&p.block==block&&p.used.count_ones()<p.capacity)
            .max_by_key(|(&k,p)|(p.used.count_ones(),std::cmp::Reverse(k))).map(|(&k,_)|k)?;
        let p=self.sparse_image_pools.get_mut(&key)?;
        Some(SparsePage{memory:p.memory,offset:p.take()?,pooled:true,explicit:None,initialized:false})
    }
    fn allocate_sparse_page(&mut self,ty:u32,block:u64)->Result<SparsePage>{
        let heap=heap_for_type(&self.props,ty);
        if !self.sparse_image_pool_enabled{
            if self.sparse_dedicated_pages()>=64||!slots_fit(self.allocation_slots(),1,self.max_count){return Err(Error::Limit);}
            self.admit_allocation(block,ty)?;
            let memory=unsafe{self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(block).memory_type_index(ty),None)?};
            self.allocated+=block;self.heap_usage[heap]+=block;
            return Ok(SparsePage{memory,offset:0,pooled:false,explicit:None,initialized:false});
        }
        let pooled=self.sparse_image_pools.values().map(|p|p.used.count_ones() as usize).sum::<usize>();
        if pooled>=POOLED_PAGE_LIMIT{return Err(Error::Limit);}
        if let Some(page)=self.take_existing_sparse_page(ty,block){return Ok(page);}
        let full=block.checked_mul(u64::from(POOL_PAGES)).ok_or(Error::Limit)?;
        // Do not reclaim unrelated data just to reserve unused slab slots.
        let host_backed=self.shared_device_memory||
            !self.props.memory_heaps[heap].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL);
        let capacity=if self.check_allocation(full,ty).is_ok()&&
            (!host_backed||crate::host_pressure::allows(self.host_reserve,full)){POOL_PAGES}else{1};
        if capacity==1{
            // A pressure eviction can make a slot reusable without freeing
            // physical memory; recheck compatible slabs before admission.
            if self.check_allocation(block,ty).is_err()&&self.evict_sparse_managed(heap)?{
                if let Some(page)=self.take_existing_sparse_page(ty,block){return Ok(page);}
            }
        }
        if !slots_fit(self.allocation_slots(),1,self.max_count){return Err(Error::Limit);}
        let bytes=block.checked_mul(u64::from(capacity)).ok_or(Error::Limit)?;
        self.admit_allocation(bytes,ty)?;
        if let Some(page)=self.take_existing_sparse_page(ty,block){return Ok(page);}
        if !slots_fit(self.allocation_slots(),1,self.max_count){return Err(Error::Limit);}
        let memory=unsafe{self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(ty),None)?};
        let mut pool=SparseImagePool{memory,ty,heap,block,capacity,used:0};
        let offset=pool.take().expect("nonempty fresh pool");
        self.sparse_image_pools.insert(memory.as_raw(),pool);
        self.allocated+=bytes;self.heap_usage[heap]+=bytes;
        println!("CORE SPARSE_POOL_ALLOC bytes={bytes} pages={capacity} heap={heap}");
        Ok(SparsePage{memory,offset,pooled:true,explicit:None,initialized:false})
    }
    fn release_sparse_page_backing(&mut self,page:SparsePage,heap:usize,block:u64)->Result<()>{
        if page.explicit.is_some(){return Err(Error::Backend);}
        if !page.pooled{
            unsafe{self.device.free_memory(page.memory,None);}
            self.allocated-=block;self.heap_usage[heap]-=block;
            return Ok(());
        }
        let key=page.memory.as_raw();
        let p=self.sparse_image_pools.get_mut(&key).ok_or(Error::Backend)?;
        if p.heap!=heap||p.block!=block{return Err(Error::Backend);}
        p.release(page.offset)?;
        if p.used==0{
            let p=self.sparse_image_pools.remove(&key).ok_or(Error::Backend)?;
            let bytes=p.bytes();
            unsafe{self.device.free_memory(p.memory,None);}
            self.allocated-=bytes;self.heap_usage[heap]-=bytes;
            println!("CORE SPARSE_POOL_FREE bytes={bytes} heap={heap}");
        }
        Ok(())
    }
    fn sparse_snapshot_slot_available(&self,id:u64,k:Tile)->bool{
        let Some(page)=self.sparse_images.get(&id).and_then(|i|i.pages.get(&k))else{return false;};
        page.explicit.is_none()&&(!page.pooled||self.sparse_image_pools.get(&page.memory.as_raw()).is_some_and(|p|p.used.count_ones()==1)
            ||slots_fit(self.allocation_slots(),1,self.max_count))
    }
    pub(super) fn audit_sparse_image_pools(&self)->Result<()>{
        let mut seen=BTreeMap::<u64,u32>::new();
        let mut observe=|page:&SparsePage,heap:usize,ty:u32,block:u64|->Result<()>{
            if page.memory==vk::DeviceMemory::null(){return Err(Error::Backend);}
            if page.explicit.is_some(){return Err(Error::Backend);}
            if !page.pooled{return if page.offset==0{Ok(())}else{Err(Error::Backend)};}
            let key=page.memory.as_raw();
            let p=self.sparse_image_pools.get(&key).ok_or(Error::Backend)?;
            if p.block!=block||p.heap!=heap||p.ty!=ty||p.block==0||page.offset%p.block!=0{return Err(Error::Backend);}
            let index=page.offset/p.block;
            if index>=u64::from(p.capacity)||index>=32{return Err(Error::Backend);}
            let bit=1u32<<index;
            let mask=seen.entry(key).or_default();
            if *mask&bit!=0{return Err(Error::Backend);}*mask|=bit;
            Ok(())
        };
        let mut explicit=BTreeMap::new();
        for (&id,img) in &self.sparse_images{
            for (&tile,page) in &img.pages{
                if let Some(heap)=page.explicit{
                    let p=self.explicit_sparse_heaps.get(&heap).ok_or(Error::Backend)?;
                    if page.pooled||p.memory!=page.memory||p.ty!=img.ty||p.heap!=img.heap||p.block!=img.block_bytes||
                        p.block==0||page.offset%p.block!=0||page.offset.checked_add(p.block).is_none_or(|n|n>p.bytes)||
                        explicit.insert((heap,page.offset),(img.block_bytes,SparseBinding::Tile{image:id,tile})).is_some(){return Err(Error::Backend);}
                }else{observe(page,img.heap,img.ty,img.block_bytes)?;}
            }
            for (&group,backing) in &img.tails{
                let (canonical,_,size)=img.tail.ok_or(Error::Backend)?.range(group,img.geometry.layers)?;
                if canonical!=group||size!=backing.bytes{return Err(Error::Backend);}
                if let Some(heap)=backing.explicit{
                    let p=self.explicit_sparse_heaps.get(&heap).ok_or(Error::Backend)?;
                    if p.memory!=backing.memory||p.ty!=img.ty||p.heap!=img.heap||p.block!=img.block_bytes||
                        p.block==0||backing.offset%p.block!=0||size%p.block!=0||
                        backing.offset.checked_add(size).is_none_or(|n|n>p.bytes)||
                        explicit.insert((heap,backing.offset),(size,SparseBinding::Tail{image:id,layer:group})).is_some(){return Err(Error::Backend);}
                }else if backing.offset!=0{return Err(Error::Backend);}
            }
        }
        let mut count=0usize;
        for (&id,p) in &self.explicit_sparse_heaps{
            if p.memory==vk::DeviceMemory::null()||p.block==0||p.bytes==0||p.bytes%p.block!=0{return Err(Error::Backend);}
            let mut end=0;
            for (&offset,owner) in &p.mapped{
                if offset<end||explicit.get(&(id,offset))!=Some(owner){return Err(Error::Backend);}
                end=offset.checked_add(owner.0).filter(|n|*n<=p.bytes).ok_or(Error::Backend)?;
                count+=1;
            }
        }
        if count!=explicit.len()||count>4096{return Err(Error::Backend);}
        let mut prior=self.progress.completed.unwrap_or(0);
        for (ticket,backing) in &self.retired_sparse{
            if *ticket<prior||*ticket<=self.progress.completed.unwrap_or(0)||
                self.progress.pending.is_none_or(|last|*ticket>last){return Err(Error::Backend);}
            prior=*ticket;
            match backing{
                RetiredSparseBacking::Tile{page,heap,ty,block}=>observe(page,*heap,*ty,*block)?,
                RetiredSparseBacking::Tail{backing,..} if backing.memory==vk::DeviceMemory::null()||backing.explicit.is_some()||backing.offset!=0=>return Err(Error::Backend),
                _=>{},
            }
        }
        for (&key,p) in &self.sparse_image_pools{
            if key!=p.memory.as_raw()||key==0||p.block==0||p.capacity==0||p.capacity>POOL_PAGES||
                p.used==0||p.used>>p.capacity!=0||seen.get(&key).copied()!=Some(p.used){return Err(Error::Backend);}
        }
        Ok(())
    }
    fn sparse_image_set_raw(&mut self,id:u64,k:Tile,resident:bool)->Result<()>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let (offset,extent,_)=img.geometry.tile(k)?;
        let (handle,ty,heap,bytes)=(img.handle,img.ty,img.heap,img.block_bytes);
        if img.pages.get(&k).is_some_and(|p|p.explicit.is_some()){return Err(Error::Invalid);}
        let old=img.pages.get(&k).map(|p|p.memory);
        if resident==old.is_some(){return Err(Error::Invalid);}
        let sub=vk::ImageSubresource::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(k.mip).array_layer(k.layer);
        let mut bind=vk::SparseImageMemoryBind::default().subresource(sub).offset(offset).extent(extent);
        if resident{
            let page=self.allocate_sparse_page(ty,bytes)?;
            bind=bind.memory(page.memory).memory_offset(page.offset);
            if let Err(e)=self.enqueue_sparse_image(handle,bind){self.release_sparse_page_backing(page,heap,bytes)?;return Err(e);}
            // Once submitted, store ownership even if completion fails.
            self.sparse_images.get_mut(&id).ok_or(Error::Backend)?.pages.insert(k,page);
            self.sparse_pages+=1;
            self.drain().map_err(|_|Error::Backend)?;
        }else{
            self.enqueue_sparse_image(handle,bind)?;
            self.drain().map_err(|_|Error::Backend)?;
            let page=self.sparse_images.get_mut(&id).ok_or(Error::Backend)?.pages.remove(&k).ok_or(Error::Backend)?;
            self.release_sparse_page_backing(page,heap,bytes)?;
            self.sparse_pages-=1;
        }
        Ok(())
    }
    fn enqueue_sparse_tail(&mut self,handle:vk::Image,bind:vk::SparseMemoryBind)->Result<u64>{
        self.drain()?;self.completed_timeline()?;
        let (current,next)=self.progress.next()?;
        let sem=[self.timeline];let waits=[current];let signals=[next];
        let binds=[bind];let images=[vk::SparseImageOpaqueMemoryBindInfo::default().image(handle).binds(&binds)];
        let mut timeline=vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&waits).signal_semaphore_values(&signals);
        let info=vk::BindSparseInfo::default().wait_semaphores(&sem).signal_semaphores(&sem).image_opaque_binds(&images).push_next(&mut timeline);
        unsafe{self.device.queue_bind_sparse(self.queue,&[info],vk::Fence::null())?;}
        self.progress.issued(next);Ok(next)
    }
    pub(super) fn sparse_tail_set(&mut self,id:u64,layer:u32,resident:bool)->Result<()>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let t=img.tail.ok_or(Error::Invalid)?;
        if self.sparse_protected.iter().any(|&(owner,k)|owner==id&&k.mip>=img.geometry.tail&&(t.single||k.layer==layer)){return Err(Error::Invalid);}
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let (key,_,_)=img.tail.ok_or(Error::Invalid)?.range(layer,img.geometry.layers)?;
        if img.tail_snapshots.contains_key(&key){return Err(Error::Invalid);}
        self.sparse_tail_set_raw(id,layer,resident)
    }
    fn sparse_tail_set_raw(&mut self,id:u64,layer:u32,resident:bool)->Result<()>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let tail=img.tail.ok_or(Error::Invalid)?;
        let (key,offset,bytes)=tail.range(layer,img.geometry.layers)?;
        let (handle,ty,heap)=(img.handle,img.ty,img.heap);
        if resident==img.tails.contains_key(&key)||img.tails.get(&key).is_some_and(|p|p.explicit.is_some()){return Err(Error::Invalid);}
        let mut bind=vk::SparseMemoryBind::default().resource_offset(offset).size(bytes);
        if resident{
            if self.sparse_dedicated_pages()>=64||!slots_fit(self.allocation_slots(),1,self.max_count){return Err(Error::Limit);}
            self.admit_allocation(bytes,ty)?;
            let memory=unsafe{self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(ty),None)?};
            bind=bind.memory(memory);
            if let Err(e)=self.enqueue_sparse_tail(handle,bind){unsafe{self.device.free_memory(memory,None);}return Err(e);}
            self.sparse_images.get_mut(&id).ok_or(Error::Backend)?.tails.insert(key,TailBacking{memory,bytes,offset:0,explicit:None});
            self.sparse_pages+=1;self.allocated+=bytes;self.heap_usage[heap]+=bytes;
            self.drain().map_err(|_|Error::Backend)?;
        }else{
            self.enqueue_sparse_tail(handle,bind)?;
            self.drain().map_err(|_|Error::Backend)?;
            let img=self.sparse_images.get_mut(&id).ok_or(Error::Backend)?;
            let backing=img.tails.remove(&key).ok_or(Error::Backend)?;
            img.tail_initialized.retain(|&(_,l)|!tail.single&&l!=layer);
            unsafe{self.device.free_memory(backing.memory,None);}
            self.sparse_pages-=1;self.allocated-=bytes;self.heap_usage[heap]-=bytes;
        }
        Ok(())
    }
    // Preserve all initialized subresources in a driver-defined tail group.
    pub(super) fn sparse_tail_evict(&mut self,id:u64,layer:u32)->Result<()>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let t=img.tail.ok_or(Error::Invalid)?;
        if self.sparse_protected.iter().any(|&(owner,k)|owner==id&&k.mip>=img.geometry.tail&&(t.single||k.layer==layer)){return Err(Error::Invalid);}
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let t=img.tail.ok_or(Error::Invalid)?;let g=img.geometry;
        let (key,_,_)=t.range(layer,g.layers)?;
        if !img.tails.get(&key).is_some_and(|p|p.explicit.is_none())||img.tail_snapshots.contains_key(&key){return Err(Error::Invalid);}
        let mut entries=Vec::new();let mut total=0u64;let mut largest=0u64;
        for &(mip,l) in &img.tail_initialized{
            if !t.single&&l!=layer{continue;}
            let k=Tile{mip,layer:l,x:0,y:0};
            let (_,_,n)=g.tail_mip(k)?;
            total=total.checked_add(n).ok_or(Error::Limit)?;largest=largest.max(n);
            if self.evicted_bytes.checked_add(total).is_none_or(|v|v>self.snapshot_limit){return Err(Error::Limit);}
            entries.try_reserve(1).map_err(|_|Error::Limit)?;entries.push((k,n));
        }
        if entries.is_empty(){return Err(Error::Invalid);}
        if !crate::host_pressure::allows(self.host_reserve,total){return Err(Error::Limit);}
        let captured=self.with_xg_staging(u32::try_from(largest).map_err(|_|Error::Limit)?,|s,staging|{
            if !crate::host_pressure::allows(s.host_reserve,total){return Err(Error::Limit);}
            let mut captured=BTreeMap::new();
            for (k,n) in entries{
                if !crate::host_pressure::allows(s.host_reserve,n){return Err(Error::Limit);}
                s.sparse_image_transfer_raw(id,k,staging,0,false)?;
                s.host_access(staging,0,n,false)?;
                captured.insert(k,s.read(staging,0,usize::try_from(n).map_err(|_|Error::Limit)?)?);
            }
            Ok(captured)
        })?;
        if self.evicted_bytes.checked_add(total).is_none_or(|v|v>self.snapshot_limit){return Err(Error::Limit);}
        self.sparse_tail_set_raw(id,layer,false)?;
        self.sparse_images.get_mut(&id).ok_or(Error::Backend)?.tail_snapshots.insert(key,captured);
        self.evicted_bytes+=total;
        println!("CORE SPARSE_TAIL_EVICT id={id} group={key} bytes={total}");
        Ok(())
    }
    pub(super) fn sparse_tail_restore(&mut self,id:u64,layer:u32)->Result<()>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let (key,_,_)=img.tail.ok_or(Error::Invalid)?.range(layer,img.geometry.layers)?;
        if img.tails.contains_key(&key){return Err(Error::Invalid);}
        let saved=img.tail_snapshots.get(&key).ok_or(Error::Invalid)?;
        let mut entries=Vec::new();entries.try_reserve_exact(saved.len()).map_err(|_|Error::Limit)?;
        let mut total=0u64;let mut largest=0u64;
        for (&k,data) in saved{
            let (_,_,n)=img.geometry.tail_mip(k)?;
            if n!=data.len() as u64{return Err(Error::Backend);}
            total=total.checked_add(n).ok_or(Error::Backend)?;largest=largest.max(n);entries.push((k,n));
        }
        self.with_xg_staging(u32::try_from(largest).map_err(|_|Error::Limit)?,|s,staging|{
            s.sparse_tail_set_raw(id,layer,true)?;
            let result=(||->Result<()>{
                for (k,n) in entries{
                    s.host_access(staging,0,n,true)?;
                    {
                        let data=s.sparse_images.get(&id).and_then(|i|i.tail_snapshots.get(&key)).and_then(|m|m.get(&k)).ok_or(Error::Backend)?;
                        let ptr=s.range(staging,0,n)?.mapping()?;
                        unsafe{std::ptr::copy_nonoverlapping(data.as_ptr(),ptr,data.len());}
                    }
                    s.sparse_image_transfer_raw(id,k,staging,0,true)?;
                }
                Ok(())
            })();
            if let Err(e)=result{
                if !matches!(e,Error::Backend){s.sparse_tail_set_raw(id,layer,false).map_err(|_|Error::Backend)?;}
                return Err(e);
            }
            s.sparse_images.get_mut(&id).ok_or(Error::Backend)?.tail_snapshots.remove(&key).ok_or(Error::Backend)?;
            s.evicted_bytes-=total;
            println!("CORE SPARSE_TAIL_RESTORE id={id} group={key} bytes={total}");
            Ok(())
        })
    }
    // Only private transfer-only tiles can be enrolled. Reserve scratch
    // before enabling pressure eviction, so the reclaim path never calls
    // allocation admission recursively. UMA is excluded: moving VRAM
    // contents to host snapshots cannot reclaim independent device RAM.
    pub(super) fn manage_sparse_tile(&mut self,id:u64,k:Tile,enabled:bool)->Result<()>{
        if self.shared_device_memory{return Err(Error::Invalid);}
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let (_,_,bytes)=img.geometry.tile(k)?;
        if enabled{
            if !img.pages.get(&k).is_some_and(|p|p.initialized&&p.explicit.is_none())||bytes>65536{return Err(Error::Invalid);}
            if self.managed_sparse.len()>=4096&&!self.managed_sparse.contains_key(&(id,k)){return Err(Error::Limit);}
            if self.sparse_staging.is_none(){
                let staging=self.create(65536)?;
                let b=self.live.get(&staging).ok_or(Error::Backend)?;
                if !self.direct_host_buffer(staging)||self.props.memory_heaps[b.heap].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL){
                    self.destroy(staging)?;return Err(Error::Invalid);
                }
                self.sparse_staging=Some(staging);
            }
            self.managed_sparse.insert((id,k),0);self.touch_sparse_tile(id,k);
        }else{
            if !self.managed_sparse.contains_key(&(id,k)){return Err(Error::Invalid);}
            if self.sparse_images[&id].snapshots.contains_key(&k){self.sparse_image_restore(id,k)?;}
            self.managed_sparse.remove(&(id,k));
            self.release_sparse_staging_if_idle()?;
        }
        Ok(())
    }
    fn release_sparse_staging_if_idle(&mut self)->Result<()>{
        if self.managed_sparse.is_empty(){
            if let Some(id)=self.sparse_staging.take(){self.destroy(id)?;}
        }
        Ok(())
    }
    fn touch_sparse_tile(&mut self,id:u64,k:Tile){
        if let Some(age)=self.managed_sparse.get_mut(&(id,k)){
            self.sparse_clock=self.sparse_clock.saturating_add(1);*age=self.sparse_clock;
        }
    }
    pub(super) fn evict_sparse_managed(&mut self,heap:usize)->Result<bool>{
        let Some(staging)=self.sparse_staging else{return Ok(false);};
        if self.shared_device_memory||!self.props.memory_heaps[heap].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL){return Ok(false);}
        let candidate=self.managed_sparse.iter().filter_map(|(&(id,k),&age)|{
            let img=self.sparse_images.get(&id)?;
            if img.heap!=heap||self.sparse_protected.contains(&(id,k))||!img.pages.get(&k)?.initialized||!self.sparse_snapshot_slot_available(id,k){return None;}
            let (_,_,n)=img.geometry.tile(k).ok()?;
            if self.evicted_bytes.checked_add(n)?>self.snapshot_limit||
                !crate::host_pressure::allows(self.host_reserve,n){return None;}
            Some((age,id,k))
        }).min();
        let Some((_,id,k))=candidate else{return Ok(false);};
        match self.sparse_image_evict_staged(id,k,staging){
            Ok(())=>{println!("CORE SPARSE_PRESSURE_EVICT id={id} mip={} layer={} x={} y={}",k.mip,k.layer,k.x,k.y);Ok(true)},
            Err(Error::Limit)=>Ok(false),
            Err(_)=>Err(Error::Backend),
        }
    }
    fn sparse_image_evict_staged(&mut self,id:u64,k:Tile,staging:u64)->Result<()>{
        if self.sparse_protected.contains(&(id,k)){return Err(Error::Invalid);}
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let (_,_,bytes)=img.geometry.tile(k)?;
        if img.snapshots.contains_key(&k)||!img.pages.get(&k).is_some_and(|p|p.initialized&&p.explicit.is_none()){return Err(Error::Invalid);}
        if !self.sparse_snapshot_slot_available(id,k){return Err(Error::Limit);}
        if self.evicted_bytes.checked_add(bytes).is_none_or(|n|n>self.snapshot_limit)||
            !crate::host_pressure::allows(self.host_reserve,bytes){return Err(Error::Limit);}
        self.sparse_image_transfer_raw(id,k,staging,0,false)?;
        self.host_access(staging,0,bytes,false)?;
        let data=self.read(staging,0,usize::try_from(bytes).map_err(|_|Error::Limit)?)?;
        self.sparse_image_set_raw(id,k,false)?;
        self.sparse_images.get_mut(&id).ok_or(Error::Backend)?.snapshots.insert(k,data);
        self.evicted_bytes+=bytes;
        println!("CORE SPARSE_TILE_EVICT id={id} mip={} layer={} x={} y={} bytes={bytes}",k.mip,k.layer,k.x,k.y);
        Ok(())
    }
    // Snapshot only initialized ordinary tiles. The original allocation
    // remains live until a complete byte-exact readback has retired.
    pub(super) fn sparse_image_evict(&mut self,id:u64,k:Tile)->Result<()>{
        if self.sparse_protected.contains(&(id,k)){return Err(Error::Invalid);}
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let (_,_,bytes)=img.geometry.tile(k)?;
        if img.snapshots.contains_key(&k)||!img.pages.get(&k).is_some_and(|p|p.initialized&&p.explicit.is_none()){return Err(Error::Invalid);}
        let fits=|s:&Store|s.evicted_bytes.checked_add(bytes).is_some_and(|n|n<=s.snapshot_limit)
            &&crate::host_pressure::allows(s.host_reserve,bytes)&&s.sparse_snapshot_slot_available(id,k);
        if !fits(self){return Err(Error::Limit);}
        if let Some(staging)=self.sparse_staging.filter(|_|bytes<=65536){return self.sparse_image_evict_staged(id,k,staging);}
        let data=self.with_xg_staging(u32::try_from(bytes).map_err(|_|Error::Limit)?,|s,staging|{
            if !fits(s){return Err(Error::Limit);}
            s.sparse_image_transfer_raw(id,k,staging,0,false)?;
            s.host_access(staging,0,bytes,false)?;
            s.read(staging,0,usize::try_from(bytes).map_err(|_|Error::Limit)?)
        })?;
        // Shared snapshot capacity may have changed during staging admission.
        if !fits(self){return Err(Error::Limit);}
        self.sparse_image_set_raw(id,k,false)?;
        self.sparse_images.get_mut(&id).ok_or(Error::Backend)?.snapshots.insert(k,data);
        self.evicted_bytes+=bytes;
        println!("CORE SPARSE_TILE_EVICT id={id} mip={} layer={} x={} y={} bytes={bytes}",k.mip,k.layer,k.x,k.y);
        Ok(())
    }
    pub(super) fn sparse_image_restore(&mut self,id:u64,k:Tile)->Result<()>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let (_,_,bytes)=img.geometry.tile(k)?;
        if img.pages.contains_key(&k)||img.snapshots.get(&k).map(|v|v.len() as u64)!=Some(bytes){return Err(Error::Invalid);}
        let restore=|s:&mut Store,staging:u64|->Result<()>{
            // Admission may evict another tile using the same reserved
            // scratch. Bind first, then populate scratch from the snapshot.
            s.sparse_image_set_raw(id,k,true)?;
            let result=(||->Result<()>{
                s.host_access(staging,0,bytes,true)?;
                {
                    let data=s.sparse_images.get(&id).and_then(|i|i.snapshots.get(&k)).ok_or(Error::Backend)?;
                    let ptr=s.range(staging,0,bytes)?.mapping()?;
                    unsafe{std::ptr::copy_nonoverlapping(data.as_ptr(),ptr,data.len());}
                }
                s.sparse_image_transfer_raw(id,k,staging,0,true)
            })();
            if let Err(e)=result{
                if !matches!(e,Error::Backend){
                    s.sparse_image_set_raw(id,k,false).map_err(|_|Error::Backend)?;
                }
                return Err(e);
            }
            s.sparse_images.get_mut(&id).ok_or(Error::Backend)?.snapshots.remove(&k).ok_or(Error::Backend)?;
            s.evicted_bytes-=bytes;s.touch_sparse_tile(id,k);
            println!("CORE SPARSE_TILE_RESTORE id={id} bytes={bytes}");
            Ok(())
        };
        if let Some(staging)=self.sparse_staging.filter(|_|bytes<=65536){restore(self,staging)}
        else{self.with_xg_staging(u32::try_from(bytes).map_err(|_|Error::Limit)?,restore)}
    }
    // Restore every saved ordinary tile and each complete opaque group
    // requested by a protected read set. Queue one mapping batch and one
    // transfer batch. Private staging is retained by the existing timeline
    // retirement queue, even on BDA-enabled sessions.
    fn restore_sparse_read_set_batch(&mut self,keys:&BTreeSet<(u64,Tile)>)->Result<Option<u64>>{
        const MAX_STAGING:u64=16*1024*1024;
        if keys.is_empty()||!keys.iter().all(|k|self.sparse_protected.contains(k)){return Err(Error::Invalid);}
        let mut changes=BTreeSet::new();
        let mut entries=Vec::<(u64,Tile,Option<u32>,u64,u64)>::new();
        let mut total=0u64;let mut saved_bytes=0u64;
        for &(id,k) in keys{
            let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
            let align=u64::from(img.geometry.element.max(4));
            let mut add=|tile:Tile,group:Option<u32>,n:u64|->Result<()>{
                if n==0||entries.len()>=4096{return Err(Error::Limit);}
                let offset=total.checked_add(align-1).ok_or(Error::Limit)?/align*align;
                total=offset.checked_add(n).filter(|n|*n<=MAX_STAGING).ok_or(Error::Limit)?;
                saved_bytes=saved_bytes.checked_add(n).ok_or(Error::Backend)?;
                entries.push((id,tile,group,offset,n));Ok(())
            };
            if k.mip>=img.geometry.tail{
                let (group,_,_)=img.tail.ok_or(Error::Invalid)?.range(k.layer,img.geometry.layers)?;
                if let Some(saved)=img.tail_snapshots.get(&group){
                    if !saved.contains_key(&k)||img.tails.contains_key(&group){return Err(Error::Invalid);}
                    if changes.insert(SparseBinding::Tail{image:id,layer:group}){
                        for (&tile,data) in saved{
                            let (_,_,n)=img.geometry.tail_mip(tile)?;
                            if n!=data.len() as u64{return Err(Error::Backend);}
                            add(tile,Some(group),n)?;
                        }
                    }
                }
            }else if let Some(data)=img.snapshots.get(&k){
                let (_,_,n)=img.geometry.tile(k)?;
                if n!=data.len() as u64||img.pages.contains_key(&k){return Err(Error::Backend);}
                changes.insert(SparseBinding::Tile{image:id,tile:k});add(k,None,n)?;
            }
        }
        if entries.is_empty(){return Ok(None);}
        let changes=changes.into_iter().map(|k|(k,true)).collect::<Vec<_>>();
        let prepared=self.prepare_sparse_bindings(&changes,true)?;
        self.retired_buffers.try_reserve(1).map_err(|_|Error::Limit)?;
        let staging=self.create(total.next_multiple_of(4))?;
        let filled=(||->Result<()>{
            if !self.direct_host_buffer(staging){return Err(Error::Invalid);}
            for &(id,k,group,offset,n) in &entries{
                let img=self.sparse_images.get(&id).ok_or(Error::Backend)?;
                let data=if let Some(group)=group{img.tail_snapshots.get(&group).and_then(|m|m.get(&k))}
                    else{img.snapshots.get(&k)}.ok_or(Error::Backend)?;
                if data.len() as u64!=n{return Err(Error::Backend);}
                let ptr=self.range(staging,offset,n)?.mapping()?;
                unsafe{std::ptr::copy_nonoverlapping(data.as_ptr(),ptr.add(offset as usize),data.len());}
            }
            Ok(())
        })();
        if let Err(e)=filled{self.destroy(staging)?;return Err(e);}
        let ops=entries.iter().map(|&(image,tile,_,offset,_)|SparseTransfer{image,tile,staging,offset,upload:true}).collect::<Vec<_>>();
        let bind=match self.issue_sparse_bindings(&prepared){
            Ok(t)=>t,Err(e)=>{self.destroy(staging)?;return Err(e);}
        };
        // After the mapping submission a transfer failure is fatal, not
        // a recoverable partial restore. Keep all backing and snapshots
        // until session teardown instead of exposing half-restored contents.
        let ticket=self.sparse_transfer_batch_impl(&ops,true).map_err(|_|Error::Backend)?;
        for change in changes{
            match change.0{
                SparseBinding::Tile{image,tile}=>{
                    self.sparse_images.get_mut(&image).ok_or(Error::Backend)?.snapshots.remove(&tile).ok_or(Error::Backend)?;
                },
                SparseBinding::Tail{image,layer}=>{
                    self.sparse_images.get_mut(&image).ok_or(Error::Backend)?.tail_snapshots.remove(&layer).ok_or(Error::Backend)?;
                },
            }
        }
        self.evicted_bytes=self.evicted_bytes.checked_sub(saved_bytes).ok_or(Error::Backend)?;
        // Staging is private, not exposed to the guest or future shader
        // pointers. Its exact last-use ticket is this upload batch.
        let b=self.live.remove(&staging).ok_or(Error::Backend)?;
        let at=self.retired_buffers.partition_point(|(n,_)|*n<=ticket);
        self.retired_buffers.insert(at,(ticket,b));
        println!("CORE SPARSE_RESTORE_BATCH bind={bind} upload={ticket} regions={} bytes={saved_bytes}",ops.len());
        Ok(Some(ticket))
    }
    // Validate the entire read set before any residency mutation. Scope
    // pins over preparation AND synchronous execution. This is not yet a
    // descriptor binding API: callers must provide the complete read set.
    pub(super) fn with_sparse_read_set<T>(&mut self,requested:&[(u64,Tile)],
        run:impl FnOnce(&mut Store)->Result<T>)->Result<T>{
        if !self.sparse_protected.is_empty()||requested.is_empty()||requested.len()>4096{return Err(Error::Invalid);}
        self.drain()?;
        let keys=requested.iter().copied().collect::<BTreeSet<_>>();
        for &(id,k) in &keys{
            let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
            if k.mip>=img.geometry.tail{
                img.geometry.tail_mip(k)?;
                let (group,_,_)=img.tail.ok_or(Error::Invalid)?.range(k.layer,img.geometry.layers)?;
                if !(img.tails.contains_key(&group)&&img.tail_initialized.contains(&(k.mip,k.layer)))&&
                    !img.tail_snapshots.get(&group).is_some_and(|saved|saved.contains_key(&k)){return Err(Error::Invalid);}
            }else{
                img.geometry.tile(k)?;
                if !img.pages.get(&k).is_some_and(|p|p.initialized)&&!img.snapshots.contains_key(&k){return Err(Error::Invalid);}
            }
        }
        self.sparse_protected=keys.clone();
        let result=(||->Result<T>{
            // The pooled profile uses consolidated restoration when it fits.
            // Retain the reserved-scratch path under memory pressure.
            if self.sparse_image_pool_enabled{
                match self.restore_sparse_read_set_batch(&keys){
                    Ok(_)|Err(Error::Limit)=>{},
                    Err(e)=>return Err(e),
                }
            }
            for &(id,k) in &keys{
                let img=self.sparse_images.get(&id).ok_or(Error::Backend)?;
                if k.mip>=img.geometry.tail{
                    let (group,_,_)=img.tail.ok_or(Error::Backend)?.range(k.layer,img.geometry.layers)?;
                    if img.tail_snapshots.contains_key(&group){self.sparse_tail_restore(id,k.layer)?;}
                }else if img.snapshots.contains_key(&k){self.sparse_image_restore(id,k)?;}
                self.touch_sparse_tile(id,k);
            }
            run(self)
        })();
        // Keep pins through completion, including errors from callbacks.
        // On failed drain, poison the session and retain protection.
        self.drain().map_err(|_|Error::Backend)?;
        self.sparse_protected.clear();
        result
    }
    fn sparse_sample_view_handle(&mut self,id:u64,range:SparseViewRange)->Result<vk::ImageView>{
        let img=self.sparse_images.get_mut(&id).ok_or(Error::Invalid)?;
        if let Some(&v)=img.sampled_views.get(&range){return Ok(v);}
        if img.sampled_views.len()>=64{return Err(Error::Limit);}
        let v=unsafe{self.device.create_image_view(&vk::ImageViewCreateInfo::default()
            .image(img.handle).format(img.format)
            .view_type(if range.arrayed{vk::ImageViewType::TYPE_2D_ARRAY}else{vk::ImageViewType::TYPE_2D})
            .subresource_range(range.native()),None)?};
        img.sampled_views.insert(range,v);Ok(v)
    }
    // Register a native-owned sparse SRV. This identity is not a GPU address.
    // Only the native identity component mapping and 2D/2D-array views are
    // admitted; all view ranges are checked without requiring residency yet.
    pub(super) fn register_sparse_sampled_view(&mut self,id:u64,access:u32,dxgi:u32,mapping:u32,kind:u32,
        layers:Option<(u32,u32)>,mip:(u32,u32))->Result<crate::descriptor::Key>{
        use crate::descriptor::{retail_color_encoding,retail_native_view_range_key,retail_view_selectors};
        use crate::retail_descriptor::{View,Resource,Dimension};
        if access!=1||mapping!=5768||!matches!(kind,9|13){return Err(Error::Invalid);}
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let g=img.geometry;let format=img.format;
        let (expected,code,n)=match dxgi{
            71=>(vk::Format::BC1_RGBA_UNORM_BLOCK,169,4),
            77=>(vk::Format::BC3_UNORM_BLOCK,173,4),
            98=>(vk::Format::BC7_UNORM_BLOCK,181,4),
            _=>{let (code,n)=retail_color_encoding(dxgi).ok_or(Error::Invalid)?;
                (self.image_format(dxgi,vk::FormatFeatureFlags::SAMPLED_IMAGE)?.0,code,n)},
        };
        let features=unsafe{self.instance.get_physical_device_format_properties(self.physical,format)}.optimal_tiling_features;
        if expected!=format||!features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE){return Err(Error::Invalid);}
        let (first_layer,layers)=layers.unwrap_or((0,g.layers));
        let range=SparseViewRange{first_mip:mip.0,mips:mip.1,first_layer,layers,arrayed:kind==13};
        range.read_tiles(g)?;
        let channels=match n{1=>[4,0,0,1],2=>[4,5,0,1],3=>[4,5,6,1],4=>[4,5,6,7],_=>return Err(Error::Invalid)};
        let mut encoded=retail_view_selectors(mapping,channels).map_err(|_|Error::Invalid)?;
        if matches!(dxgi,87|91){for c in &mut encoded{*c=match *c{4=>6,6=>4,x=>x};}}
        let mut key=retail_native_view_range_key(id,g.width,g.height,g.layers,1,kind,code,encoded,first_layer,layers).map_err(|_|Error::Invalid)?;
        key[6]=mip.0|((mip.1-1)<<16);
        if img.registered_views.contains_key(&key){return Ok(key);}
        if img.registered_views.len()>=64{return Err(Error::Limit);}
        let view=self.sparse_sample_view_handle(id,range)?;
        let descriptor=View::Image{resource:Resource{id,generation:id},dimension:Dimension::D2,writable:false,arrayed:range.arrayed,
            format:format.as_raw() as u32,first_mip:range.first_mip,mips:range.mips,total_mips:g.mips,
            first_layer:range.first_layer,layers:range.layers,total_layers:g.layers};
        self.sparse_images.get_mut(&id).ok_or(Error::Backend)?.registered_views.insert(key,
            std::sync::Arc::new(RegisteredView{handle:view,descriptor:Some(descriptor)}));
        Ok(key)
    }
    pub(super) fn resolve_sparse_sampled_view(&self,key:&crate::descriptor::Key)->Option<crate::retail_vk_descriptor::Resolved<RegisteredView>>{
        let img=self.sparse_images.get(&u64::from(key[0]))?;
        let pin=img.registered_views.get(key)?;
        Some(crate::retail_vk_descriptor::Resolved{view:pin.descriptor?,
            native:crate::retail_vk_descriptor::NativeView::Image(pin.handle),pin:pin.clone()})
    }
    // Recover the exact protected range from a retained descriptor, rather
    // than from guest-provided tile lists or shader-coordinate predictions.
    pub(super) fn sparse_descriptor_range(&self,view:crate::retail_descriptor::View)->Result<Option<(u64,SparseViewRange)>>{
        use crate::retail_descriptor::{View,Dimension};
        let View::Image{resource,dimension,writable,arrayed,format,first_mip,mips,total_mips,
            first_layer,layers,total_layers}=view else{return Ok(None);};
        let Some(img)=self.sparse_images.get(&resource.id)else{return Ok(None);};
        if writable||dimension!=Dimension::D2||resource.generation!=resource.id||format!=img.format.as_raw() as u32||
            total_mips!=img.geometry.mips||total_layers!=img.geometry.layers||
            !img.registered_views.values().any(|v|v.descriptor==Some(view)&&std::sync::Arc::strong_count(v)>1){
            return Err(Error::Invalid);
        }
        let range=SparseViewRange{first_mip,mips,first_layer,layers,arrayed};
        range.read_tiles(img.geometry)?;
        Ok(Some((resource.id,range)))
    }
    pub(super) fn sparse_graphics_range(&self,id:u64,first:u64,count:u64)->Result<SparseViewRange>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        if img.geometry.layers!=1{return Err(Error::Invalid);}
        let range=SparseViewRange{first_mip:u32::try_from(first).map_err(|_|Error::Invalid)?,
            mips:u32::try_from(count).map_err(|_|Error::Invalid)?,first_layer:0,layers:1,arrayed:false};
        range.read_tiles(img.geometry)?;Ok(range)
    }
    pub(super) fn sparse_graphics_view(&self,id:u64,range:SparseViewRange)->Result<vk::ImageView>{
        if !self.sparse_descriptor_protected(id,range)?{return Err(Error::Invalid);}
        self.sparse_images.get(&id).ok_or(Error::Invalid)?.sampled_views.get(&range).copied().ok_or(Error::Backend)
    }
    pub(super) fn sparse_sample_source(&self,id:u64)->Option<(vk::Image,vk::Format)>{
        self.sparse_images.get(&id).map(|img|(img.handle,img.format))
    }
    #[cfg(test)]
    pub(super) fn sparse_graphics_fixture_upload(&mut self,id:u64,staging:u64)->Result<Tile>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let range=SparseViewRange{first_mip:0,mips:1,first_layer:0,layers:1,arrayed:false};
        let keys=range.read_tiles(img.geometry)?;
        if keys.len()!=4{return Err(Error::Invalid);}
        let last=keys[3];
        for k in keys{
            let (_,_,bytes)=self.sparse_images[&id].geometry.tile(k)?;
            self.sparse_image_set(id,k,true)?;
            self.write(staging,0,&[255,0,0,255].repeat(bytes as usize/4))?;
            self.sparse_image_transfer(id,k,staging,0,true)?;
            self.manage_sparse_tile(id,k,true)?;
        }
        Ok(last)
    }
    pub(super) fn sparse_descriptor_protected(&self,id:u64,range:SparseViewRange)->Result<bool>{
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        Ok(range.read_tiles(img.geometry)?.iter().all(|&k|self.sparse_protected.contains(&(id,k))))
    }
    // Conservative sampling: every tile reachable through each view must be
    // initialized and resident. No assumptions about shader coordinates, LOD,
    // filtering, anisotropy, array indexing, or sparse nonresident reads.
    // The callback must not publish the views or submit on external queues.
    // Views are immutable and cached until the backing image is destroyed.
    pub(super) fn with_sparse_sampled_views<T>(&mut self,requested:&[(u64,SparseViewRange,bool)],
        run:impl FnOnce(&mut Store,&[vk::ImageView])->Result<T>)->Result<T>{
        if requested.is_empty()||requested.len()>64{return Err(Error::Invalid);}
        let mut keys=BTreeSet::new();
        let mut new_views:BTreeMap<u64,BTreeSet<SparseViewRange>>=BTreeMap::new();
        for &(id,range,linear) in requested{
            let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
            let features=unsafe{self.instance.get_physical_device_format_properties(self.physical,img.format)}.optimal_tiling_features;
            if !features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE)||
                (linear&&!features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)){return Err(Error::Invalid);}
            for k in range.read_tiles(img.geometry)?{
                keys.insert((id,k));if keys.len()>4096{return Err(Error::Limit);}
            }
            if !img.sampled_views.contains_key(&range){
                let pending=new_views.entry(id).or_default();pending.insert(range);
                if img.sampled_views.len()+pending.len()>64{return Err(Error::Limit);}
            }
        }
        let keys=keys.into_iter().collect::<Vec<_>>();
        self.with_sparse_read_set(&keys,|s|{
            let mut views=Vec::with_capacity(requested.len());
            let mut barriers=Vec::with_capacity(requested.len());
            let mut transitioned=BTreeSet::new();
            for &(id,range,_) in requested{
                views.push(s.sparse_sample_view_handle(id,range)?);
                let img=s.sparse_images.get(&id).ok_or(Error::Backend)?;
                // Deduplicate at subresource granularity, including overlapping views.
                for mip in range.first_mip..range.first_mip+range.mips{
                    for layer in range.first_layer..range.first_layer+range.layers{
                        if !transitioned.insert((id,mip,layer)){continue;}
                        if !img.layouts.contains(&(mip,layer)){return Err(Error::Backend);}
                        barriers.push(vk::ImageMemoryBarrier2::default().image(img.handle)
                            .subresource_range(vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR)
                                .base_mip_level(mip).level_count(1).base_array_layer(layer).layer_count(1))
                            .old_layout(vk::ImageLayout::GENERAL).new_layout(vk::ImageLayout::GENERAL)
                            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
                            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                            .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ));
                    }
                }
            }
            s.submit(|d,cb|unsafe{d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().image_memory_barriers(&barriers));})?;
            run(s,&views)
        })
    }
    // Explicit, synchronous tile transfer. Unbound and uninitialized data
    // are never read, even when strict nonresident reads would return zero.
    pub(super) fn sparse_image_transfer(&mut self,id:u64,k:Tile,staging:u64,at:u64,upload:bool)->Result<()>{
        if self.sparse_staging==Some(staging){return Err(Error::Invalid);}
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        if k.mip>=img.geometry.tail{
            let (_,_,bytes)=img.geometry.tail_mip(k)?;
            let (key,_,_)=img.tail.ok_or(Error::Invalid)?.range(k.layer,img.geometry.layers)?;
            if let Some(saved)=img.tail_snapshots.get(&key){
                if (!upload&&!saved.contains_key(&k))||at%u64::from(img.geometry.element.max(4))!=0||
                    !self.direct_host_buffer(staging)||self.managed.contains_key(&staging)||
                    self.residency_refs.contains_key(&staging){return Err(Error::Invalid);}
                self.range(staging,at,bytes)?;
                self.sparse_tail_restore(id,k.layer)?;
            }
        }else if img.snapshots.contains_key(&k){
            let (_,_,bytes)=img.geometry.tile(k)?;
            if at%u64::from(img.geometry.element.max(4))!=0||!self.direct_host_buffer(staging)||
                self.managed.contains_key(&staging)||self.residency_refs.contains_key(&staging){return Err(Error::Invalid);}
            self.range(staging,at,bytes)?;
            self.sparse_image_restore(id,k)?;
        }
        if self.sparse_staging==Some(staging){return Err(Error::Invalid);}
        self.sparse_image_transfer_raw(id,k,staging,at,upload)?;
        self.touch_sparse_tile(id,k);Ok(())
    }
    // Batch transfer planning is side-effect-free. Shadow initialization
    // and layout state allow upload/readback of the same tile in one batch
    // without treating other tiles in its subresource as initialized.
    pub(super) fn sparse_transfer_batch_async(&mut self,items:&[SparseTransfer])->Result<u64>{
        self.sparse_transfer_batch_impl(items,false)
    }
    fn sparse_transfer_batch_impl(&mut self,items:&[SparseTransfer],restore:bool)->Result<u64>{
        self.sparse_transfer_batch_pitched(items,restore,None,None)
    }
    fn sparse_transfer_batch_pitched(&mut self,items:&[SparseTransfer],restore:bool,pitch:Option<u32>,rect:Option<[u32;4]>)->Result<u64>{
        use crate::hazards::Access;
        if items.is_empty()||items.len()>4096{return Err(Error::Invalid);}
        let mut native=Vec::new();native.try_reserve_exact(items.len()).map_err(|_|Error::Limit)?;
        let mut accesses=Vec::new();accesses.try_reserve_exact(items.len()*2).map_err(|_|Error::Limit)?;
        let mut initialized=BTreeSet::new();
        let mut layouts=BTreeSet::new();
        for &SparseTransfer{image:id,tile:k,staging,offset:at,upload} in items{
            if self.sparse_staging==Some(staging)||!self.direct_host_buffer(staging)||
                self.managed.contains_key(&staging)||self.residency_refs.contains_key(&staging)||
                (!restore&&self.sparse_protected.contains(&(id,k)))||(restore&&!upload){return Err(Error::Invalid);}
            let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
            let in_tail=k.mip>=img.geometry.tail;
            let (offset,extent,bytes,defined,physical)=if in_tail{
                let (offset,extent,bytes)=img.geometry.tail_mip(k)?;
                let (group,_,_)=img.tail.ok_or(Error::Invalid)?.range(k.layer,img.geometry.layers)?;
                if if restore{!img.tail_snapshots.get(&group).is_some_and(|m|m.get(&k).is_some_and(|v|v.len() as u64==bytes))}
                    else{img.tail_snapshots.contains_key(&group)}{return Err(Error::Invalid);}
                let backing=img.tails.get(&group).ok_or(Error::Invalid)?;
                (offset,extent,bytes,img.tail_initialized.contains(&(k.mip,k.layer)),
                    Access::new(backing.memory.as_raw(),backing.offset,backing.bytes,upload).ok_or(Error::Backend)?)
            }else{
                let (offset,extent,bytes)=img.geometry.tile(k)?;
                if if restore{!self.sparse_protected.contains(&(id,k))||img.snapshots.get(&k).map(|v|v.len() as u64)!=Some(bytes)}
                    else{img.snapshots.contains_key(&k)}{return Err(Error::Invalid);}
                let page=img.pages.get(&k).ok_or(Error::Invalid)?;
                (offset,extent,bytes,page.initialized,
                    Access::new(page.memory.as_raw(),page.offset,img.block_bytes,upload).ok_or(Error::Backend)?)
            };
            let (offset,extent,complete)=if let Some([x,y,w,h])=rect{
                let left=x.max(offset.x as u32);let top=y.max(offset.y as u32);
                let right=(x+w).min(offset.x as u32+extent.width);
                let bottom=(y+h).min(offset.y as u32+extent.height);
                if left>=right||top>=bottom{return Err(Error::Invalid);}
                let full=left==offset.x as u32&&top==offset.y as u32&&right-left==extent.width&&bottom-top==extent.height;
                (vk::Offset3D{x:left as i32,y:top as i32,z:0},vk::Extent3D{width:right-left,height:bottom-top,depth:1},full)
            }else{(offset,extent,true)};
            // Partial writes cannot establish whole-tile initialization.
            // Admit them only when untouched texels already have provenance.
            if (!upload||!complete)&&!defined&&!initialized.contains(&(id,k)){return Err(Error::Invalid);}
            if at%u64::from(img.geometry.element.max(4))!=0{return Err(Error::Invalid);}
            let (span,row_length)=if let Some(pitch)=pitch{
                let row=u64::from(extent.width.div_ceil(img.geometry.block))*u64::from(img.geometry.element);
                if pitch%img.geometry.element!=0||u64::from(pitch)<row{return Err(Error::Invalid);}
                let span=u64::from(extent.height.div_ceil(img.geometry.block)-1)*u64::from(pitch)+row;
                (span,(pitch/img.geometry.element).checked_mul(img.geometry.block).ok_or(Error::Invalid)?)
            }else{(bytes,0)};
            let buffer=self.range(staging,at,span)?;
            buffer.mapping()?;
            accesses.push(Access::new(buffer.memory.as_raw(),at,span,!upload).ok_or(Error::Invalid)?);
            accesses.push(physical);
            let sub=(id,k.mip,k.layer);
            let old=img.layouts.contains(&(k.mip,k.layer))||layouts.contains(&sub);
            layouts.insert(sub);
            if upload{initialized.insert((id,k));}
            native.push(SparseTransferPlan{image:img.handle,buffer:buffer.handle,old,upload,
                range:vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR)
                    .base_mip_level(k.mip).level_count(1).base_array_layer(k.layer).layer_count(1),
                region:vk::BufferImageCopy::default().buffer_offset(at).buffer_row_length(row_length).image_subresource(vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(k.mip).base_array_layer(k.layer).layer_count(1))
                    .image_offset(offset).image_extent(extent)});
        }
        self.pending_access.reserve().map_err(|_|Error::Limit)?;
        let ticket=self.enqueue(|d,cb|unsafe{
            // The global transfer dependency also orders overlapping
            // staging ranges and shared opaque-tail storage in a batch.
            let all=vk::PipelineStageFlags2::ALL_COMMANDS;
            let rw=vk::AccessFlags2::MEMORY_READ|vk::AccessFlags2::MEMORY_WRITE;
            for op in &native{
                let image_barriers=[vk::ImageMemoryBarrier2::default().image(op.image).subresource_range(op.range)
                    .old_layout(if op.old{vk::ImageLayout::GENERAL}else{vk::ImageLayout::UNDEFINED}).new_layout(vk::ImageLayout::GENERAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED).dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .src_stage_mask(all).src_access_mask(if op.old{rw}else{vk::AccessFlags2::NONE})
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                    .dst_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)];
                let memory=[vk::MemoryBarrier2::default().src_stage_mask(all).src_access_mask(rw)
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                    .dst_access_mask(vk::AccessFlags2::TRANSFER_READ|vk::AccessFlags2::TRANSFER_WRITE)];
                d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&memory).image_memory_barriers(&image_barriers));
                if op.upload{d.cmd_copy_buffer_to_image(cb,op.buffer,op.image,vk::ImageLayout::GENERAL,&[op.region]);}
                else{d.cmd_copy_image_to_buffer(cb,op.image,vk::ImageLayout::GENERAL,op.buffer,&[op.region]);}
            }
        }).map_err(|_|Error::Backend)?;
        self.record_async_access(ticket,Some(accesses));
        // These are ordered-queue logical states, not host-completion
        // evidence. Future GPU submissions depend on this exact ticket.
        for (id,mip,layer) in layouts{
            self.sparse_images.get_mut(&id).ok_or(Error::Backend)?.layouts.insert((mip,layer));
        }
        for (id,k) in initialized{
            let img=self.sparse_images.get_mut(&id).ok_or(Error::Backend)?;
            if k.mip>=img.geometry.tail{img.tail_initialized.insert((k.mip,k.layer));}
            else{img.pages.get_mut(&k).ok_or(Error::Backend)?.initialized=true;}
        }
        for op in items{self.touch_sparse_tile(op.image,op.tile);}
        println!("CORE SPARSE_TRANSFER_BATCH ticket={ticket} operations={} uploads={}",items.len(),items.iter().filter(|op|op.upload).count());
        Ok(ticket)
    }
    pub(super) fn sparse_transfer_batch(&mut self,items:&[SparseTransfer])->Result<u64>{
        let ticket=self.sparse_transfer_batch_async(items)?;
        self.wait_ticket(ticket).map_err(|_|Error::Backend)?;Ok(ticket)
    }
    fn sparse_image_transfer_raw(&mut self,id:u64,k:Tile,staging:u64,at:u64,upload:bool)->Result<()>{
        self.drain()?;
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        let in_tail=k.mip>=img.geometry.tail;
        let (offset,extent,bytes)=if in_tail{
            let region=img.geometry.tail_mip(k)?;
            let (key,_,_)=img.tail.ok_or(Error::Invalid)?.range(k.layer,img.geometry.layers)?;
            if !img.tails.contains_key(&key)||(!upload&&!img.tail_initialized.contains(&(k.mip,k.layer))){return Err(Error::Invalid);}
            region
        }else{
            let region=img.geometry.tile(k)?;
            let page=img.pages.get(&k).ok_or(Error::Invalid)?;
            if !upload&&!page.initialized{return Err(Error::Invalid);}
            region
        };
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
        if upload{if in_tail{img.tail_initialized.insert((k.mip,k.layer));}else{img.pages.get_mut(&k).ok_or(Error::Backend)?.initialized=true;}}
        Ok(())
    }
    pub(super) fn sparse_image_destroy(&mut self,id:u64)->Result<()>{
        if self.sparse_protected.iter().any(|&(owner,_)|owner==id){return Err(Error::Invalid);}
        let img=self.sparse_images.get(&id).ok_or(Error::Invalid)?;
        if img.registered_views.values().any(|v|std::sync::Arc::strong_count(v)>1){return Err(Error::Invalid);}
        self.drain()?;
        let img=self.sparse_images.remove(&id).ok_or(Error::Backend)?;
        unsafe{for &view in img.sampled_views.values(){self.device.destroy_image_view(view,None);}self.device.destroy_image(img.handle,None);}
        for (tile,page) in img.pages{
            if let Some(heap)=page.explicit{
                if self.explicit_sparse_heaps.get_mut(&heap).ok_or(Error::Backend)?.mapped.remove(&page.offset)!=Some((img.block_bytes,SparseBinding::Tile{image:id,tile})){return Err(Error::Backend);}
            }else{self.release_sparse_page_backing(page,img.heap,img.block_bytes)?;}
            self.sparse_pages-=1;
        }
        for (&group,backing) in &img.tails{
            if let Some(heap)=backing.explicit{
                if self.explicit_sparse_heaps.get_mut(&heap).ok_or(Error::Backend)?.mapped.remove(&backing.offset)!=Some((backing.bytes,SparseBinding::Tail{image:id,layer:group})){return Err(Error::Backend);}
            }else{
                unsafe{self.device.free_memory(backing.memory,None);}
                self.allocated-=backing.bytes;self.heap_usage[img.heap]-=backing.bytes;
            }
            self.sparse_pages-=1;
        }
        for data in img.snapshots.values().chain(img.tail_snapshots.values().flat_map(|m|m.values())){self.evicted_bytes-=data.len() as u64;}
        self.logical-=img.logical;
        self.managed_sparse.retain(|&(owner,_),_|owner!=id);
        self.release_sparse_staging_if_idle()?;Ok(())
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    #[ignore="requires physical sparse image support; set WORMHOLE_NATIVE_SPARSE_IMAGES=1"]
    fn native_sparse_tile_restore_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            for format in [vk::Format::R8G8B8A8_UNORM,vk::Format::BC7_UNORM_BLOCK]{
                let base=(s.logical,s.allocated,s.evicted_bytes);
                let id=s.sparse_image_create(1024,1024,1,1,format)?;
                let block=s.sparse_images[&id].block_bytes;
                let key=Tile{mip:0,layer:0,x:0,y:0};
                let other=Tile{x:1,..key};
                let buf=s.create(block*2)?;
                s.sparse_image_set(id,key,true)?;s.sparse_image_set(id,other,true)?;
                let payload=(0..block).map(|n|((n*13+n/251)%251) as u8).collect::<Vec<_>>();
                s.write(buf,0,&payload)?;s.sparse_image_transfer(id,key,buf,0,true)?;
                s.write(buf,block,&vec![0xb7;block as usize])?;s.sparse_image_transfer(id,other,buf,block,true)?;
                let cap=s.snapshot_limit;s.snapshot_limit=0;
                let physical=s.allocated;
                assert!(matches!(s.sparse_image_evict(id,key),Err(Error::Limit)));
                assert_eq!(s.allocated,physical);
                s.snapshot_limit=cap;s.sparse_image_evict(id,key)?;
                assert_eq!(s.allocated,physical-block);assert_eq!(s.evicted_bytes,base.2+block);
                assert!(!s.sparse_images[&id].pages.contains_key(&key));
                assert_eq!(s.sparse_images[&id].snapshots[&key],payload);
                assert!(s.sparse_image_set(id,key,true).is_err());
                assert!(s.sparse_image_transfer(id,key,buf,1,false).is_err());
                s.audit_memory_accounting()?;
                let limit=s.allocation_limit;s.allocation_limit=s.allocated;
                assert!(matches!(s.sparse_image_restore(id,key),Err(Error::Limit)));
                assert_eq!(s.sparse_images[&id].snapshots[&key],payload);
                s.allocation_limit=limit;
                s.sparse_image_transfer(id,key,buf,0,false)?;
                assert_eq!(s.read(buf,0,block as usize)?,payload);
                assert_eq!(s.allocated,physical);assert_eq!(s.evicted_bytes,base.2);
                s.sparse_image_transfer(id,other,buf,block,false)?;
                assert_eq!(s.read(buf,block,block as usize)?,vec![0xb7;block as usize]);
                s.sparse_image_evict(id,key)?;s.sparse_image_restore(id,key)?;
                s.sparse_image_transfer(id,key,buf,0,false)?;assert_eq!(s.read(buf,0,block as usize)?,payload);
                s.sparse_image_evict(id,key)?;
                s.sparse_image_destroy(id)?;s.destroy(buf)?;
                assert_eq!((s.logical,s.allocated,s.evicted_bytes),base);s.audit_memory_accounting()?;
            }
            Ok(())
        }).unwrap();
        ctx.close().unwrap();
        println!("CORE SPARSE_TILE_RESTORE PASS formats=2 budget_rollback=2 transparent=2 repeat=2 cleanup=2");
    }
    #[test]
    #[ignore="requires physical sparse image support; set WORMHOLE_NATIVE_SPARSE_IMAGES=1"]
    fn native_sparse_tail_restore_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes);
            let id=s.sparse_image_create(512,512,2,10,vk::Format::R8G8B8A8_UNORM)?;
            let img=&s.sparse_images[&id];let g=img.geometry;let t=img.tail.ok_or(Error::Invalid)?;
            assert!(g.tail<g.mips-1);
            let buf=s.create(65536)?;
            s.sparse_tail_set(id,0,true)?;if !t.single{s.sparse_tail_set(id,1,true)?;}
            let keys=[Tile{mip:g.mips-1,layer:0,x:0,y:0},Tile{mip:g.mips-2,layer:0,x:0,y:0},Tile{mip:g.mips-1,layer:1,x:0,y:0}];
            for (i,k) in keys.into_iter().enumerate(){
                let (_,_,n)=g.tail_mip(k)?;
                s.write(buf,0,&vec![0x31+i as u8;n as usize])?;s.sparse_image_transfer(id,k,buf,0,true)?;
            }
            let physical=s.allocated;let cap=s.snapshot_limit;s.snapshot_limit=0;
            assert!(matches!(s.sparse_tail_evict(id,0),Err(Error::Limit)));
            assert_eq!(s.allocated,physical);s.snapshot_limit=cap;
            s.sparse_tail_evict(id,0)?;
            assert_eq!(s.allocated,physical-t.size);
            assert_eq!(s.evicted_bytes,base.2+if t.single{24}else{20});
            assert!(s.sparse_tail_set(id,0,true).is_err());
            let missing=Tile{mip:g.tail,layer:0,x:0,y:0};
            if !keys.contains(&missing){assert!(matches!(s.sparse_image_transfer(id,missing,buf,0,false),Err(Error::Invalid)));}
            s.audit_memory_accounting()?;
            let limit=s.allocation_limit;s.allocation_limit=s.allocated;
            assert!(matches!(s.sparse_tail_restore(id,0),Err(Error::Limit)));
            assert_eq!(s.allocated,physical-t.size);
            s.allocation_limit=limit;
            for (i,k) in keys.into_iter().enumerate(){
                let (_,_,n)=g.tail_mip(k)?;
                s.sparse_image_transfer(id,k,buf,0,false)?;
                assert_eq!(s.read(buf,0,n as usize)?,vec![0x31+i as u8;n as usize]);
            }
            assert_eq!(s.allocated,physical);assert_eq!(s.evicted_bytes,base.2);
            s.sparse_tail_evict(id,0)?;s.sparse_image_destroy(id)?;s.destroy(buf)?;
            assert_eq!((s.logical,s.allocated,s.evicted_bytes),base);s.audit_memory_accounting()
        }).unwrap();
        ctx.close().unwrap();
        println!("CORE SPARSE_TAIL_RESTORE PASS layers=2 subresources=3 rollback=2 cleanup=1");
    }
    #[test]
    #[ignore="requires discrete physical sparse image support"]
    fn native_sparse_pressure_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes);
            let id=s.sparse_image_create(1024,1024,1,1,vk::Format::R8G8B8A8_UNORM)?;
            let block=s.sparse_images[&id].block_bytes;assert_eq!(block,65536);
            let a=Tile{mip:0,layer:0,x:0,y:0};let b=Tile{x:1,..a};let c=Tile{x:2,..a};
            let buf=s.create(block)?;
            for (k,byte) in [(a,0x31),(b,0x72)]{
                s.sparse_image_set(id,k,true)?;
                s.write(buf,0,&vec![byte;block as usize])?;s.sparse_image_transfer(id,k,buf,0,true)?;
                s.manage_sparse_tile(id,k,true)?;
            }
            s.sparse_image_transfer(id,a,buf,0,false)?;
            let physical=s.allocated;let cap=s.allocation_limit;let snapshots=s.snapshot_limit;
            s.allocation_limit=physical;s.snapshot_limit=0;
            assert!(matches!(s.sparse_image_set(id,c,true),Err(Error::Limit)));
            assert_eq!(s.allocated,physical);assert!(s.sparse_images[&id].snapshots.is_empty());
            s.snapshot_limit=snapshots;
            s.sparse_image_set(id,c,true)?;
            assert_eq!(s.allocated,physical);
            assert!(s.sparse_images[&id].snapshots.contains_key(&b));
            assert!(s.sparse_images[&id].pages.contains_key(&a));
            s.write(buf,0,&vec![0xa7;block as usize])?;s.sparse_image_transfer(id,c,buf,0,true)?;
            s.sparse_image_transfer(id,b,buf,0,false)?;
            assert_eq!(s.read(buf,0,block as usize)?,vec![0x72;block as usize]);
            assert!(s.sparse_images[&id].snapshots.contains_key(&a));
            s.sparse_image_transfer(id,a,buf,0,false)?;
            assert_eq!(s.read(buf,0,block as usize)?,vec![0x31;block as usize]);
            s.sparse_image_transfer(id,c,buf,0,false)?;
            assert_eq!(s.read(buf,0,block as usize)?,vec![0xa7;block as usize]);
            assert_eq!(s.allocated,physical);s.audit_memory_accounting()?;
            s.allocation_limit=cap;s.sparse_image_destroy(id)?;s.destroy(buf)?;
            assert!(s.sparse_staging.is_none());assert!(s.managed_sparse.is_empty());
            assert_eq!((s.logical,s.allocated,s.evicted_bytes),base);s.audit_memory_accounting()
        }).unwrap();
        ctx.close().unwrap();
        println!("CORE SPARSE_PRESSURE PASS lru=1 rollback=1 restored=2 protected=1 cleanup=1");
    }
    #[test]
    #[ignore="requires discrete physical sparse image support"]
    fn native_sparse_read_set_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes);
            let id=s.sparse_image_create(1024,1024,1,1,vk::Format::R8G8B8A8_UNORM)?;
            let n=s.sparse_images[&id].block_bytes;
            let a=Tile{mip:0,layer:0,x:0,y:0};let b=Tile{x:1,..a};let c=Tile{x:2,..a};
            let buf=s.create(n)?;
            for (k,v) in [(a,0x33),(b,0x75),(c,0xa9)]{
                s.sparse_image_set(id,k,true)?;s.write(buf,0,&vec![v;n as usize])?;
                s.sparse_image_transfer(id,k,buf,0,true)?;s.manage_sparse_tile(id,k,true)?;
            }
            s.sparse_image_evict(id,a)?;s.sparse_image_evict(id,b)?;
            let cap=s.allocation_limit;let physical=s.allocated;
            s.allocation_limit=physical;
            let mut called=false;
            assert!(matches!(s.with_sparse_read_set(&[(id,a),(id,b)],|_|{called=true;Ok(())}),Err(Error::Limit)));
            assert!(!called);assert!(s.sparse_protected.is_empty());
            s.allocation_limit=physical+n;
            s.with_sparse_read_set(&[(id,a),(id,b),(id,a)],|s|{
                assert_eq!(s.sparse_protected.len(),2);
                for (k,v) in [(a,0x33),(b,0x75)]{
                    assert!(s.sparse_images[&id].pages.contains_key(&k));
                    s.sparse_image_transfer(id,k,buf,0,false)?;
                    assert_eq!(s.read(buf,0,n as usize)?,vec![v;n as usize]);
                }
                assert!(s.sparse_images[&id].snapshots.contains_key(&c));
                assert!(s.sparse_image_evict(id,a).is_err());
                assert!(s.sparse_image_destroy(id).is_err());
                Ok(())
            })?;
            assert!(s.sparse_protected.is_empty());
            assert!(matches!(s.with_sparse_read_set(&[(id,a)],|_|Err::<(),_>(Error::Invalid)),Err(Error::Invalid)));
            assert!(s.sparse_protected.is_empty());
            s.allocation_limit=cap;s.sparse_image_destroy(id)?;s.destroy(buf)?;
            assert_eq!((s.logical,s.allocated,s.evicted_bytes),base);s.audit_memory_accounting()
        }).unwrap();
        ctx.close().unwrap();
        println!("CORE SPARSE_READ_SET PASS simultaneous=2 dedup=1 budget_reject=1 cleanup=1");
    }
    #[test]
    fn guest_sparse_region_geometry(){
        let g=Geometry{width:257,height:129,layers:2,mips:4,tail:2,gran:vk::Extent3D{width:128,height:128,depth:1},block:1,element:4};
        let (span,tiles)=g.guest_region(512,256,4,[124,124,8,5]).unwrap();
        assert_eq!(span,1056);
        assert_eq!(tiles,vec![(Tile{mip:0,layer:1,x:0,y:0},512),
            (Tile{mip:0,layer:1,x:1,y:0},528),(Tile{mip:0,layer:1,x:0,y:1},1536),
            (Tile{mip:0,layer:1,x:1,y:1},1552)]);
        let (span,tail)=g.guest_region(516,256,7,[1,1,3,2]).unwrap();
        assert_eq!(span,268);assert_eq!(tail,vec![(Tile{mip:3,layer:1,x:0,y:0},516)]);
        let bc=Geometry{width:513,height:257,gran:vk::Extent3D{width:512,height:256,depth:1},block:4,element:8,..g};
        let (span,tiles)=bc.guest_region(512,256,0,[508,252,5,5]).unwrap();
        assert_eq!(span,272);assert_eq!(tiles.iter().map(|t|t.1).collect::<Vec<_>>(),vec![512,520,768,776]);
        assert!(bc.guest_region(512,256,0,[509,252,4,5]).is_err());
        assert!(bc.guest_region(512,256,0,[508,252,3,4]).is_err());
        assert!(g.guest_region(512,256,8,[0,0,1,1]).is_err());
        assert!(g.guest_region(512,256,0,[u32::MAX,0,2,1]).is_err());
        assert!(g.guest_region(512,256,0,[0,0,65,1]).is_err());
        assert!(g.guest_region(512,255,0,[0,0,1,1]).is_err());
        assert!(g.guest_region(513,256,0,[0,0,1,1]).is_err());
        assert!(g.guest_region(u64::MAX-3,256,0,[124,124,8,5]).is_err());
    }
    #[test]
    fn sparse_sample_view_coverage(){
        let g=Geometry{width:257,height:129,layers:3,mips:4,tail:2,gran:vk::Extent3D{width:128,height:128,depth:1},block:1,element:4};
        let r=SparseViewRange{first_mip:0,mips:4,first_layer:1,layers:2,arrayed:true};
        let keys=r.read_tiles(g).unwrap();
        assert_eq!(keys.len(),18); // 6+1+1+1 per layer
        assert!(keys.contains(&Tile{mip:0,layer:2,x:2,y:1}));
        assert!(keys.contains(&Tile{mip:3,layer:1,x:0,y:0}));
        assert!(keys.iter().all(|k|k.layer>=1));
        assert!(SparseViewRange{arrayed:false,..r}.read_tiles(g).is_err());
        assert!(SparseViewRange{first_mip:u32::MAX,..r}.read_tiles(g).is_err());
        assert!(SparseViewRange{mips:0,..r}.read_tiles(g).is_err());
        assert!(matches!(r.read_tiles(Geometry{width:16384,height:16384,..g}),Err(Error::Limit)));
    }
    #[test]
    #[ignore="requires physical sparse image support and compiled sparse sampling shader"]
    fn native_sparse_sampled_view_vulkan(){
        let path=std::env::var("WORMHOLE_SPARSE_SAMPLE_SPV").expect("compiled sparse sampling shader");
        let words=ash::util::read_spv(&mut std::fs::File::open(path).unwrap()).unwrap();
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes);
            let id=s.sparse_image_create(256,256,1,1,vk::Format::R8G8B8A8_UNORM)?;
            let g=s.sparse_images[&id].geometry;
            assert_eq!((g.gran.width,g.gran.height,g.tail),(128,128,1));
            let r=SparseViewRange{first_mip:0,mips:1,first_layer:0,layers:1,arrayed:false};
            let keys=r.read_tiles(g)?;assert_eq!(keys.len(),4);
            let block=s.sparse_images[&id].block_bytes;let upload=s.create(block)?;
            let mut expected=Vec::new();
            for (i,&k) in keys.iter().enumerate(){
                let v=0x31+0x20*i as u8;expected.push(u32::from_le_bytes([v;4]));
                s.sparse_image_set(id,k,true)?;s.write(upload,0,&vec![v;block as usize])?;
                s.sparse_image_transfer(id,k,upload,0,true)?;s.manage_sparse_tile(id,k,true)?;
            }
            s.sparse_image_evict(id,keys[0])?;
            let old_cap=s.allocation_limit;s.allocation_limit=s.allocated;
            let mut called=false;
            assert!(matches!(s.with_sparse_sampled_views(&[(id,r,false)],|_,_|{called=true;Ok(())}),Err(Error::Limit)));
            assert!(!called);assert!(s.sparse_protected.is_empty());
            s.allocation_limit=old_cap;
            let d=s.device.clone();
            unsafe{
                // Independent tiny test output; production view lifetime remains owned by Store.
                let out=d.create_buffer(&vk::BufferCreateInfo::default().size(16)
                    .usage(vk::BufferUsageFlags::STORAGE_BUFFER).sharing_mode(vk::SharingMode::EXCLUSIVE),None)?;
                let req=d.get_buffer_memory_requirements(out);
                let ty=(0..s.props.memory_type_count).find(|&i|req.memory_type_bits&(1<<i)!=0&&
                    s.props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE|vk::MemoryPropertyFlags::HOST_COHERENT)).unwrap();
                let mem=d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty),None)?;
                d.bind_buffer_memory(out,mem,0)?;
                let bindings=[
                    vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE),
                    vk::DescriptorSetLayoutBinding::default().binding(1).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE)];
                let sl=d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),None)?;
                let layouts=[sl];
                let pl=d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts),None)?;
                let module=d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words),None)?;
                let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
                let pipe=d.create_compute_pipelines(vk::PipelineCache::null(),&[vk::ComputePipelineCreateInfo::default().stage(stage).layout(pl)],None).unwrap()[0];
                let sizes=[vk::DescriptorPoolSize{ty:vk::DescriptorType::COMBINED_IMAGE_SAMPLER,descriptor_count:1},
                    vk::DescriptorPoolSize{ty:vk::DescriptorType::STORAGE_BUFFER,descriptor_count:1}];
                let pool=d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),None)?;
                let set=d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts))?[0];
                let sampler=d.create_sampler(&vk::SamplerCreateInfo::default().mag_filter(vk::Filter::NEAREST).min_filter(vk::Filter::NEAREST)
                    .mipmap_mode(vk::SamplerMipmapMode::NEAREST).address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE).address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE).max_lod(0.0),None)?;
                let sampled=s.with_sparse_sampled_views(&[(id,r,false),(id,r,false)],|s,views|{
                    assert_eq!(views[0],views[1]);assert_eq!(s.sparse_protected.len(),4);
                    let im=[vk::DescriptorImageInfo::default().sampler(sampler).image_view(views[0]).image_layout(vk::ImageLayout::GENERAL)];
                    let bu=[vk::DescriptorBufferInfo::default().buffer(out).offset(0).range(16)];
                    let writes=[vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&im),
                        vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&bu)];
                    d.update_descriptor_sets(&writes,&[]);
                    s.submit(|d,cb|{
                        d.cmd_bind_pipeline(cb,vk::PipelineBindPoint::COMPUTE,pipe);
                        d.cmd_bind_descriptor_sets(cb,vk::PipelineBindPoint::COMPUTE,pl,0,&[set],&[]);
                        d.cmd_dispatch(cb,1,1,1);
                        let barrier=[vk::MemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                            .src_access_mask(vk::AccessFlags2::SHADER_STORAGE_WRITE).dst_stage_mask(vk::PipelineStageFlags2::HOST)
                            .dst_access_mask(vk::AccessFlags2::HOST_READ)];
                        d.cmd_pipeline_barrier2(cb,&vk::DependencyInfo::default().memory_barriers(&barrier));
                    })
                });
                let _=d.device_wait_idle();
                if sampled.is_ok(){
                    let ptr=d.map_memory(mem,0,16,vk::MemoryMapFlags::empty())?;
                    let actual=std::slice::from_raw_parts(ptr.cast::<u32>(),4).to_vec();d.unmap_memory(mem);
                    assert_eq!(actual,expected);
                }
                d.destroy_descriptor_pool(pool,None);d.destroy_sampler(sampler,None);d.destroy_pipeline(pipe,None);
                d.destroy_shader_module(module,None);d.destroy_pipeline_layout(pl,None);d.destroy_descriptor_set_layout(sl,None);
                d.destroy_buffer(out,None);d.free_memory(mem,None);sampled?;
            }
            assert!(s.sparse_protected.is_empty());assert_eq!(s.sparse_images[&id].sampled_views.len(),1);
            s.sparse_image_destroy(id)?;s.destroy(upload)?;
            assert_eq!((s.logical,s.allocated,s.evicted_bytes),base);s.audit_memory_accounting()
        }).unwrap();
        ctx.close().unwrap();
        println!("CORE SPARSE_SAMPLED_VIEW PASS shader=1 restored=1 tiles=4 budget_reject=1 dedup=1 cleanup=1");
    }
    #[test]
    #[ignore="requires physical sparse image support and compiled retained descriptor shader"]
    fn native_sparse_compute_descriptors_vulkan(){
        let path=std::env::var("WORMHOLE_SPARSE_DESCRIPTOR_SPV").expect("compiled sparse descriptor shader");
        let words=ash::util::read_spv(&mut std::fs::File::open(path).unwrap()).unwrap();
        let (library,request)=crate::retail_compute::Library::sparse_sample_control(words).unwrap();
        let mut ctx=crate::host::Context::session(32).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes);
            let id=s.sparse_image_create(256,256,1,1,vk::Format::R8G8B8A8_UNORM)?;
            let g=s.sparse_images[&id].geometry;
            assert_eq!((g.gran.width,g.gran.height,g.tail),(128,128,1));
            let range=SparseViewRange{first_mip:0,mips:1,first_layer:0,layers:1,arrayed:false};
            let tiles=range.read_tiles(g)?;
            let block=s.sparse_images[&id].block_bytes;let staging=s.create(block)?;
            let dst=s.image_create_with_usage(4,1,28,5,None)?;
            s.image_batch(&[[1,dst,0,0,0,0]])?;
            let read=s.retail_native_view(id,1,28,5768,9,None,(0,1))?;
            let write=s.retail_native_view(dst,2,28,5768,9,None,(0,1))?;
            assert!(s.retail_native_view(id,2,28,5768,9,None,(0,1)).is_err());
            assert!(s.retail_native_view(id,1,28,5768,9,None,(0,2)).is_err());
            s.retail_compute=Some(library);
            let pipe=s.retail_compute_create(&request)?;
            assert_eq!(s.typed_binding_masks(pipe)?,[1,2,0]);
            assert!(s.capture_image_table(pipe,&[read,read]).is_err());
            let batch=s.capture_image_table(pipe,&[read,write])?;
            assert!(s.sparse_image_destroy(id).is_err());
            let records=[[79,batch,1,1,1,0,0],[21,2,dst,staging,0,16,0]];
            assert!(s.ordered_batch(&records).is_err()); // no fabricated contents
            let mut expected=Vec::new();
            for (i,&k) in tiles.iter().enumerate(){
                let v=0x31+0x20*i as u8;expected.extend([v;4]);
                s.sparse_image_set(id,k,true)?;s.write(staging,0,&vec![v;block as usize])?;
                s.sparse_image_transfer(id,k,staging,0,true)?;s.manage_sparse_tile(id,k,true)?;
            }
            s.sparse_image_evict(id,tiles[0])?;
            let cap=s.allocation_limit;s.allocation_limit=s.allocated;
            assert!(matches!(s.ordered_batch(&records),Err(Error::Limit)));
            assert!(s.sparse_protected.is_empty());
            s.allocation_limit=cap;
            s.ordered_batch(&records)?;
            assert_eq!(s.read(staging,0,16)?,expected);
            assert!(s.sparse_protected.is_empty());
            s.sparse_image_evict(id,tiles[1])?;
            let ticket=s.ordered_compute_async(&records)?;
            assert!(s.progress.completed.is_some_and(|t|t>=ticket));
            assert_eq!(s.read(staging,0,16)?,expected);
            assert!(s.sparse_protected.is_empty());
            s.release_image_table(batch)?;s.compute_destroy(pipe)?;
            s.sparse_image_destroy(id)?;s.image_destroy(dst)?;s.destroy(staging)?;
            assert_eq!((s.logical,s.allocated,s.evicted_bytes),base);s.audit_memory_accounting()
        }).unwrap();
        ctx.close().unwrap();
        println!("CORE SPARSE_COMPUTE_DESCRIPTOR PASS retained=1 dispatches=2 restored=2 invalid=1 budget=1 cleanup=1");
    }
    #[test]
    fn sparse_image_pool_slots(){
        let mut p=SparseImagePool{memory:vk::DeviceMemory::null(),ty:0,heap:0,block:65536,capacity:16,used:0};
        for i in 0..16{assert_eq!(p.take(),Some(i*65536));}
        assert_eq!(p.take(),None);assert_eq!(p.bytes(),1048576);
        assert!(p.release(1).is_err());assert!(p.release(16*65536).is_err());
        p.release(7*65536).unwrap();assert!(p.release(7*65536).is_err());
        assert_eq!(p.take(),Some(7*65536));assert_eq!(p.take(),None);
        for i in 0..16{p.release(i*65536).unwrap();}assert_eq!(p.used,0);
    }
    #[test]
    #[ignore="requires discrete sparse images and WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS=1"]
    fn native_sparse_image_pools_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            assert!(s.sparse_image_pool_enabled);
            let base=(s.logical,s.allocated,s.evicted_bytes,s.allocation_slots());
            let a=s.sparse_image_create(1024,1024,1,1,vk::Format::R8G8B8A8_UNORM)?;
            let b=s.sparse_image_create(1024,1024,1,1,vk::Format::R8G8B8A8_UNORM)?;
            let g=s.sparse_images[&a].geometry;
            assert_eq!((g.gran.width,g.gran.height,g.tail),(128,128,1));
            let keys=SparseViewRange{first_mip:0,mips:1,first_layer:0,layers:1,arrayed:false}.read_tiles(g)?;
            let staging=s.create(65536)?;
            for (i,&k) in keys.iter().take(48).enumerate(){
                for (id,v) in [(a,i as u8),(b,128+i as u8)]{
                    s.sparse_image_set(id,k,true)?;
                    s.write(staging,0,&vec![v;65536])?;
                    s.sparse_image_transfer(id,k,staging,0,true)?;
                }
            }
            assert_eq!(s.sparse_pages,96);assert_eq!(s.sparse_image_pools.len(),6);
            assert!(s.sparse_image_pools.values().all(|p|p.capacity==16&&p.used.count_ones()==16));
            s.audit_memory_accounting()?;
            for (id,v) in [(a,47),(b,175)]{
                s.sparse_image_transfer(id,keys[47],staging,0,false)?;
                assert_eq!(s.read(staging,0,65536)?,vec![v;65536]);
            }
            s.manage_sparse_tile(a,keys[0],true)?;
            let cap=s.allocation_limit;s.allocation_limit=s.allocated;
            let physical=s.allocated;
            s.sparse_image_evict(a,keys[0])?;
            assert_eq!(s.allocated,physical); // slab still has other live tiles
            s.sparse_image_restore(a,keys[0])?;
            assert_eq!(s.allocated,physical);
            s.sparse_image_transfer(a,keys[0],staging,0,false)?;
            assert_eq!(s.read(staging,0,65536)?,vec![0;65536]);
            s.audit_memory_accounting()?;
            s.allocation_limit=cap;
            s.sparse_image_destroy(a)?;
            assert_eq!(s.sparse_pages,48);assert_eq!(s.sparse_image_pools.len(),6);
            s.audit_memory_accounting()?;
            s.sparse_image_destroy(b)?;s.destroy(staging)?;
            assert!(s.sparse_image_pools.is_empty());
            assert_eq!((s.logical,s.allocated,s.evicted_bytes,s.allocation_slots()),base);
            s.audit_memory_accounting()
        }).unwrap();ctx.close().unwrap();
        println!("CORE SPARSE_IMAGE_POOLS PASS tiles=96 slabs=6 shared=1 reuse=1 readback=1 cleanup=1");
    }
    #[test]
    #[ignore="requires physical sparse image support; opt-in pools recommended"]
    fn native_sparse_binding_batches_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes,s.allocation_slots());
            let a=s.sparse_image_create(512,512,1,1,vk::Format::R8G8B8A8_UNORM)?;
            let b=s.sparse_image_create(512,512,2,10,vk::Format::R8G8B8A8_UNORM)?;
            let g=s.sparse_images[&a].geometry;assert_eq!((g.gran.width,g.gran.height),(128,128));
            let tail=s.sparse_images[&b].tail.ok_or(Error::Invalid)?;
            let bg=s.sparse_images[&b].geometry;
            let block=s.sparse_images[&a].block_bytes;
            let staging=s.create(block)?;
            let tile=|image,x,y|SparseBinding::Tile{image,tile:Tile{mip:0,layer:0,x,y}};
            let t=SparseBinding::Tail{image:b,layer:0};
            let first=tile(a,0,0);
            let initial=(0..4).flat_map(|y|(0..4).map(move|x|(tile(a,x,y),true))).collect::<Vec<_>>();
            let before=s.completed_timeline()?;
            assert!(s.sparse_image_set_batch(&[(first,true),(first,true)]).is_err());
            assert!(s.sparse_image_set_batch(&[(first,true),(tile(a,4,0),true)]).is_err());
            assert_eq!(s.completed_timeline()?,before);assert!(s.sparse_images[&a].pages.is_empty());
            let ticket=s.sparse_image_set_batch(&initial)?;
            assert_eq!(ticket,before+1);
            let k=Tile{mip:0,layer:0,x:0,y:0};
            s.write(staging,0,&vec![0x6d;block as usize])?;s.sparse_image_transfer(a,k,staging,0,true)?;
            if tail.single{
                assert!(s.sparse_image_set_batch(&[(t,true),(SparseBinding::Tail{image:b,layer:1},true)]).is_err());
            }
            let physical=s.allocated;let slots=s.allocation_slots();let pages=s.sparse_pages;
            let cap=s.allocation_limit;s.allocation_limit=physical+block;
            let prior=s.completed_timeline()?;
            assert!(matches!(s.sparse_image_set_batch(&[(tile(b,0,0),true),(tile(b,1,0),true),(first,false)]),Err(Error::Limit)));
            assert_eq!(s.completed_timeline()?,prior);
            assert!(s.sparse_protected.is_empty());assert!(s.sparse_images[&b].pages.is_empty());
            assert!(s.sparse_images[&a].pages.contains_key(&k));
            assert_eq!((s.allocated,s.allocation_slots(),s.sparse_pages),(physical,slots,pages));
            s.audit_memory_accounting()?;
            s.allocation_limit=cap;
            let before=s.completed_timeline()?;
            let ticket=s.sparse_image_set_batch(&[(tile(b,0,0),true),(t,true),(tile(a,3,3),false)])?;
            assert_eq!(ticket,before+1);
            assert!(s.sparse_images[&b].tails.contains_key(&0));
            let tk=Tile{mip:bg.mips-1,layer:0,x:0,y:0};
            let (_,_,n)=bg.tail_mip(tk)?;
            s.write(staging,0,&vec![0x93;n as usize])?;s.sparse_image_transfer(b,tk,staging,0,true)?;
            s.sparse_image_transfer(a,k,staging,0,false)?;
            assert_eq!(s.read(staging,0,block as usize)?,vec![0x6d;block as usize]);
            s.sparse_image_transfer(b,tk,staging,0,false)?;
            assert_eq!(s.read(staging,0,n as usize)?,vec![0x93;n as usize]);
            let before=s.completed_timeline()?;
            let ticket=s.sparse_image_set_batch(&[(tile(b,0,0),false),(t,false)])?;
            assert_eq!(ticket,before+1);
            assert!(s.sparse_images[&b].tails.is_empty());
            assert!(s.sparse_images[&b].tail_initialized.is_empty());
            assert!(s.sparse_protected.is_empty());s.audit_memory_accounting()?;
            s.sparse_image_destroy(a)?;s.sparse_image_destroy(b)?;s.destroy(staging)?;
            assert_eq!((s.logical,s.allocated,s.evicted_bytes,s.allocation_slots()),base);
            s.audit_memory_accounting()
        }).unwrap();ctx.close().unwrap();
        println!("CORE SPARSE_BIND_BATCH PASS ordinary=16 mixed=1 opaque=1 rollback=1 duplicate=1 readback=1 cleanup=1");
    }
    #[test]
    #[ignore="requires physical sparse image support and pooled backing"]
    fn native_sparse_async_bindings_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            assert!(s.sparse_image_pool_enabled);
            let base=(s.logical,s.allocated,s.evicted_bytes,s.allocation_slots());
            let id=s.sparse_image_create(512,512,1,10,vk::Format::R8G8B8A8_UNORM)?;
            let a=Tile{mip:0,layer:0,x:0,y:0};
            let b=Tile{x:1,..a};
            let sa=SparseBinding::Tile{image:id,tile:a};
            let sb=SparseBinding::Tile{image:id,tile:b};
            let tail=SparseBinding::Tail{image:id,layer:0};
            let block=s.sparse_images[&id].block_bytes;
            let staging=s.create(block)?;
            let before=s.completed_timeline()?;
            let first=s.sparse_image_set_batch_async(&[(sa,true),(sb,true),(tail,true)])?;
            assert_eq!(first,before+1);
            assert_eq!(s.progress.completed,Some(before));assert_eq!(s.progress.pending,Some(first));
            let old=&s.sparse_images[&id].pages[&a];let old_slot=(old.memory,old.offset);
            let physical=s.allocated;
            let second=s.sparse_image_set_batch_async(&[(sa,false),(tail,false)])?;
            assert_eq!(second,first+1);assert_eq!(s.progress.pending,Some(second));
            assert!(!s.sparse_images[&id].pages.contains_key(&a));assert!(s.sparse_images[&id].tails.is_empty());
            assert_eq!(s.retired_sparse.len(),2);assert_eq!(s.allocated,physical);
            assert_eq!(s.sparse_pages,3);s.audit_memory_accounting()?;
            let third=s.sparse_image_set_batch_async(&[(sa,true)])?;
            assert_eq!(third,second+1);
            let new=&s.sparse_images[&id].pages[&a];assert_ne!((new.memory,new.offset),old_slot);
            assert_eq!(s.retired_sparse.len(),2);s.audit_memory_accounting()?;
            s.wait_ticket(third)?;
            assert!(s.retired_sparse.is_empty());assert_eq!(s.sparse_pages,2);s.audit_memory_accounting()?;
            s.write(staging,0,&vec![0x75;block as usize])?;s.sparse_image_transfer(id,a,staging,0,true)?;
            s.sparse_image_transfer(id,a,staging,0,false)?;
            assert_eq!(s.read(staging,0,block as usize)?,vec![0x75;block as usize]);
            let t=s.sparse_image_set_batch_async(&[(sa,false),(sb,false)])?;
            assert_eq!(s.retired_sparse.len(),2);
            s.audit_memory_accounting()?;s.wait_ticket(t)?;
            assert!(s.sparse_image_pools.is_empty());assert_eq!(s.sparse_pages,0);
            s.sparse_image_destroy(id)?;s.destroy(staging)?;
            assert_eq!((s.logical,s.allocated,s.evicted_bytes,s.allocation_slots()),base);s.audit_memory_accounting()
        }).unwrap();ctx.close().unwrap();
        println!("CORE SPARSE_ASYNC_BIND PASS queued=3 deferred=2 no_early_reuse=1 readback=1 cleanup=1");
    }
    #[test]
    #[ignore="requires physical sparse image support and pooled backing"]
    fn native_sparse_transfer_batches_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            assert!(s.sparse_image_pool_enabled);
            let base=(s.logical,s.allocated,s.evicted_bytes,s.allocation_slots());
            let id=s.sparse_image_create(512,512,1,10,vk::Format::R8G8B8A8_UNORM)?;
            let a=Tile{mip:0,layer:0,x:0,y:0};let b=Tile{x:1,..a};let c=Tile{x:2,..a};
            let g=s.sparse_images[&id].geometry;
            let tail=Tile{mip:g.mips-1,layer:0,x:0,y:0};
            let block=s.sparse_images[&id].block_bytes;
            let (_,_,tail_bytes)=g.tail_mip(tail)?;
            let staging=s.create(block*8)?;
            let op=|tile,offset,upload|SparseTransfer{image:id,tile,staging,offset,upload};
            s.write(staging,0,&vec![0x11;block as usize])?;
            s.write(staging,block,&vec![0x77;block as usize])?;
            s.write(staging,2*block,&vec![0x93;tail_bytes as usize])?;
            let first=s.sparse_image_set_batch_async(&[
                (SparseBinding::Tile{image:id,tile:a},true),(SparseBinding::Tile{image:id,tile:b},true),
                (SparseBinding::Tile{image:id,tile:c},true),(SparseBinding::Tail{image:id,layer:0},true)])?;
            let prior=s.progress.pending;
            assert!(s.sparse_transfer_batch_async(&[op(a,0,true),op(c,3*block,false)]).is_err());
            assert!(s.sparse_transfer_batch_async(&[op(a,0,true),op(b,8*block,true)]).is_err());
            assert_eq!(s.progress.pending,prior);
            assert!(!s.sparse_images[&id].pages[&a].initialized);
            let second=s.sparse_transfer_batch_async(&[
                op(a,0,true),op(b,block,true),op(tail,2*block,true),
                op(a,3*block,false),op(b,4*block,false),op(tail,5*block,false)])?;
            assert_eq!(second,first+1);assert_eq!(s.progress.pending,Some(second));
            s.write_coherent(staging,6*block,&[0x4c;32])?;
            assert_eq!(s.progress.pending,Some(second)); // disjoint CPU range
            assert_eq!(s.read_coherent(staging,3*block,block as usize)?,vec![0x11;block as usize]);
            assert_eq!(s.read_coherent(staging,4*block,block as usize)?,vec![0x77;block as usize]);
            assert_eq!(s.read_coherent(staging,5*block,tail_bytes as usize)?,vec![0x93;tail_bytes as usize]);
            assert!(s.progress.completed.is_some_and(|t|t>=second));
            assert!(!s.sparse_images[&id].pages[&c].initialized);
            let third=s.sparse_transfer_batch_async(&[op(a,0,true)])?;
            s.retire_buffer(staging)?;
            assert!(!s.live.contains_key(&staging));
            s.wait_ticket(third)?;
            assert!(s.retired_buffers.is_empty());
            s.sparse_image_destroy(id)?;
            assert_eq!((s.logical,s.allocated,s.evicted_bytes,s.allocation_slots()),base);s.audit_memory_accounting()
        }).unwrap();ctx.close().unwrap();
        println!("CORE SPARSE_TRANSFER_BATCH PASS uploads=3 readbacks=3 ticket_chain=1 preflight=2 host_independent=1 staging_retire=1 cleanup=1");
    }
    #[test]
    #[ignore="requires physical sparse image support and pooled backing"]
    fn native_sparse_restore_batches_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            assert!(s.sparse_image_pool_enabled);
            let base=(s.logical,s.allocated,s.evicted_bytes,s.allocation_slots());
            let id=s.sparse_image_create(512,512,1,10,vk::Format::R8G8B8A8_UNORM)?;
            let a=Tile{mip:0,layer:0,x:0,y:0};let b=Tile{x:1,..a};
            let g=s.sparse_images[&id].geometry;
            let t=Tile{mip:g.mips-1,layer:0,x:0,y:0};
            let t2=Tile{mip:g.mips-2,..t};
            let block=s.sparse_images[&id].block_bytes;
            let staging=s.create(block*4)?;
            s.sparse_image_set_batch(&[
                (SparseBinding::Tile{image:id,tile:a},true),(SparseBinding::Tile{image:id,tile:b},true),
                (SparseBinding::Tail{image:id,layer:0},true)])?;
            for (k,v) in [(a,0x21),(b,0x43),(t,0x65),(t2,0x87)]{
                let n=if k.mip>=g.tail{g.tail_mip(k)?.2}else{g.tile(k)?.2};
                s.write(staging,0,&vec![v;n as usize])?;s.sparse_image_transfer(id,k,staging,0,true)?;
            }
            s.sparse_image_evict(id,a)?;s.sparse_image_evict(id,b)?;s.sparse_tail_evict(id,0)?;
            let keys=BTreeSet::from([(id,a),(id,b),(id,t)]);
            s.sparse_protected=keys.clone();
            let cap=s.allocation_limit;s.allocation_limit=s.allocated;
            let saved=s.evicted_bytes;
            assert!(matches!(s.restore_sparse_read_set_batch(&keys),Err(Error::Limit)));
            assert_eq!(s.evicted_bytes,saved);
            assert!(s.sparse_images[&id].pages.is_empty());s.audit_memory_accounting()?;
            s.allocation_limit=cap;
            let before=s.completed_timeline()?;
            let ticket=s.restore_sparse_read_set_batch(&keys)?.ok_or(Error::Backend)?;
            assert_eq!(ticket,before+2);
            assert_eq!(s.progress.pending,Some(ticket));
            assert_eq!(s.evicted_bytes,base.2);
            assert!(s.retired_buffers.iter().any(|(n,_)|*n==ticket));
            s.audit_memory_accounting()?;
            s.wait_ticket(ticket)?;
            assert!(s.retired_buffers.is_empty());s.sparse_protected.clear();
            for (k,v) in [(a,0x21),(b,0x43),(t,0x65),(t2,0x87)]{
                let n=if k.mip>=g.tail{g.tail_mip(k)?.2}else{g.tile(k)?.2};
                s.sparse_image_transfer(id,k,staging,0,false)?;
                assert_eq!(s.read(staging,0,n as usize)?,vec![v;n as usize]);
            }
            s.sparse_image_destroy(id)?;s.destroy(staging)?;
            assert_eq!((s.logical,s.allocated,s.evicted_bytes,s.allocation_slots()),base);s.audit_memory_accounting()
        }).unwrap();ctx.close().unwrap();
        println!("CORE SPARSE_RESTORE_BATCH PASS ordinary=2 tail_subresources=2 submissions=2 rollback=1 readback=1 staging_retired=1 cleanup=1");
    }
    #[test]
    fn sparse_wire_packet_validation(){
        let mut b=vec![0u8;32];b[..8].copy_from_slice(&7u64.to_le_bytes());b[28]=1;
        assert_eq!(decode_sparse_wire_bindings(&b).unwrap(),vec![(SparseBinding::Tile{image:7,tile:Tile{mip:0,layer:0,x:0,y:0}},true)]);
        b[8]=1;assert_eq!(decode_sparse_wire_bindings(&b).unwrap(),vec![(SparseBinding::Tail{image:7,layer:0},true)]);
        b[20]=1;assert!(decode_sparse_wire_bindings(&b).is_err());b[20]=0;b[28]=2;
        assert!(decode_sparse_wire_bindings(&b).is_err());
        assert!(decode_sparse_wire_bindings(&b[..31]).is_err());assert!(decode_sparse_wire_bindings(&[]).is_err());
        let mut t=vec![0u8;48];t[0]=7;t[8]=8;t[40]=1;
        let row=decode_sparse_wire_transfers(&t).unwrap()[0];assert_eq!((row.image,row.staging,row.offset,row.upload),(7,8,0,true));
        t[44]=1;assert!(decode_sparse_wire_transfers(&t).is_err());t[44]=0;t[40]=2;
        assert!(decode_sparse_wire_transfers(&t).is_err());
        assert!(decode_sparse_wire_transfers(&t[..47]).is_err());assert!(decode_sparse_wire_transfers(&[]).is_err());
    }
    #[test]
    fn explicit_sparse_wire_checks(){
        let mut r=vec![0u8;40];r[0]=1;r[8]=2;r[16..24].copy_from_slice(&65536u64.to_le_bytes());
        assert_eq!(decode_explicit_sparse_maps(&r).unwrap()[0],ExplicitMap{image:1,heap:2,offset:65536,tile:Tile{mip:0,layer:0,x:0,y:0}});
        r[8]=0;assert!(decode_explicit_sparse_maps(&r).is_err());
        assert!(decode_explicit_sparse_maps(&r[..39]).is_err());assert!(decode_explicit_sparse_maps(&[]).is_err());
    }
    #[test]
    #[ignore="requires physical sparse image support"]
    fn native_mixed_guest_image_copy_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes,s.allocation_slots());
            for format in [28u32,61]{
                let desc=crate::xg::TypedLayout{width:256,height:256,layers:1,mips:9,format,layout:0,flags:0,alignment:0};
                let dense=s.native_mip_create(desc,None)?;
                let dest=s.native_mip_create(desc,None)?;
                let sparse=s.sparse_wire_create(desc.width,desc.height,desc.layers,desc.mips,format)?;
                let img=&s.sparse_images[&sparse];let g=img.geometry;
                let block=img.block_bytes;let tail=img.tail.ok_or(Error::Invalid)?;
                let keys=SparseViewRange{first_mip:0,mips:g.tail,first_layer:0,layers:1,arrayed:false}.read_tiles(g)?;
                let heap=s.sparse_explicit_heap_create(sparse,keys.len() as u64*block+tail.size)?;
                let mut maps=keys.iter().enumerate().map(|(i,&tile)|ExplicitRegion{
                    target:SparseBinding::Tile{image:sparse,tile},heap,offset:i as u64*block}).collect::<Vec<_>>();
                maps.push(ExplicitRegion{target:SparseBinding::Tail{image:sparse,layer:0},heap,offset:keys.len() as u64*block});
                s.sparse_explicit_regions(&maps)?;
                let pitch=(g.width*g.element).next_multiple_of(256);
                let bytes=u64::from(pitch)*u64::from(g.height);
                let staging=s.create(bytes)?;let readback=s.create(bytes)?;
                let pattern=(0..bytes).map(|i|((i*13+i/251)%251) as u8).collect::<Vec<_>>();
                let rect=|x:u64,y:u64,w:u64,h:u64|x|(y<<16)|(w<<32)|(h<<48);
                s.write(staging,0,&pattern)?;
                s.image_batch(&[[17,dense,staging,0,u64::from(pitch),rect(0,0,8,8)]])?;
                assert!(s.sparse_guest_image_copy(sparse,dense,0,0,[0,0,8,8],[4,4]).is_err());
                assert!(s.sparse_guest_image_copy(sparse,dense,u32::MAX,u32::MAX,[0;4],[0;2]).is_err());
                // Source coverage is tracked by exact dense rectangles.
                assert!(s.sparse_guest_image_copy(sparse,dense,0,0,[0,0,g.width,g.height],[0,0]).is_err());
                for mip in 0..g.mips{
                    let w=(g.width>>mip).max(1);let h=(g.height>>mip).max(1);
                    let p=(w*g.element).next_multiple_of(256);
                    s.image_batch(&[[17,dense,staging,0,(u64::from(mip)<<32)|u64::from(p),rect(0,0,w as u64,h as u64)]])?;
                }
                s.sparse_guest_image_copy(sparse,dense,u32::MAX,u32::MAX,[0;4],[0;2])?;
                s.sparse_guest_image_copy(dest,sparse,0,0,[4,4,8,8],[12,16])?;
                assert!(s.images[&dest].defined_regions.contains_key(&0));
                assert!(!s.images[&dest].defined_lines.contains_key(&0));
                assert!(s.image_batch(&[[16,dest,readback,0,u64::from(pitch),rect(0,0,256,256)]]).is_err());
                s.image_batch(&[[16,dest,readback,0,u64::from(pitch),rect(12,16,8,8)]])?;
                let actual=s.read(readback,0,8*pitch as usize)?;
                for y in 0..8usize{
                    let at=y*pitch as usize;let src_at=(y+4)*pitch as usize+4*g.element as usize;
                    let n=8*g.element as usize;
                    assert_eq!(&actual[at..at+n],&pattern[src_at..src_at+n]);
                }
                s.sparse_guest_image_copy(dest,sparse,u32::MAX,u32::MAX,[0;4],[0;2])?;
                for mip in 0..g.mips{
                    let w=(g.width>>mip).max(1);let h=(g.height>>mip).max(1);
                    let row=(w*g.element) as usize;let p=(row as u32).next_multiple_of(256);
                    s.image_batch(&[[16,dest,readback,0,(u64::from(mip)<<32)|u64::from(p),rect(0,0,w as u64,h as u64)]])?;
                    let actual=s.read(readback,0,h as usize*p as usize)?;
                    for y in 0..h as usize{let at=y*p as usize;assert_eq!(&actual[at..at+row],&pattern[at..at+row]);}
                }
                s.sparse_wire_destroy(sparse)?;s.sparse_explicit_heap_destroy(heap)?;
                s.image_destroy(dense)?;s.image_destroy(dest)?;
                s.destroy(staging)?;s.destroy(readback)?;
                assert_eq!((s.logical,s.allocated,s.evicted_bytes,s.allocation_slots()),base);s.audit_memory_accounting()?;
            }
            Ok(())
        }).unwrap();ctx.close().unwrap();
        println!("V07 MIXED_IMAGE_COPY_PHYSICAL PASS directions=2 formats=2 full_mips=1 dense_coverage=1 rollback=1 cleanup=1");
    }
    #[test]
    #[ignore="requires physical sparse image support"]
    fn native_sparse_guest_image_copy_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes,s.allocation_slots());
            for format in [28u32,71]{
                let src=s.sparse_wire_create(1024,512,1,11,format)?;
                let dst=s.sparse_wire_create(1024,512,1,11,format)?;
                let g=s.sparse_images[&src].geometry;
                let block=s.sparse_images[&src].block_bytes;
                let mut heaps=Vec::new();
                for id in [src,dst]{
                    let img=&s.sparse_images[&id];
                    let tail=img.tail.ok_or(Error::Invalid)?;
                    let mut keys=Vec::new();
                    for mip in 0..g.tail{
                        keys.extend(SparseViewRange{first_mip:mip,mips:1,first_layer:0,layers:1,arrayed:false}.read_tiles(g)?);
                    }
                    let heap=s.sparse_explicit_heap_create(id,keys.len() as u64*block+tail.size)?;
                    let mut maps=keys.iter().enumerate().map(|(i,&tile)|ExplicitRegion{
                        target:SparseBinding::Tile{image:id,tile},heap,offset:i as u64*block}).collect::<Vec<_>>();
                    maps.push(ExplicitRegion{target:SparseBinding::Tail{image:id,layer:0},heap,offset:keys.len() as u64*block});
                    s.sparse_explicit_regions(&maps)?;
                    heaps.push(heap);
                }
                let row=u64::from(g.width.div_ceil(g.block))*u64::from(g.element);
                let pitch=row.next_multiple_of(256) as u32;
                let bytes=u64::from(pitch)*u64::from(g.height.div_ceil(g.block));
                let staging=s.create(bytes)?;let readback=s.create(bytes)?;
                let source=(0..bytes).map(|i|((i*13+i/251)%251) as u8).collect::<Vec<_>>();
                let sentinel=vec![0x95;bytes as usize];
                s.write(staging,0,&source)?;
                assert!(s.sparse_guest_image_copy(dst,src,0,0,[0,0,g.width,g.height],[0,0]).is_err());
                s.sparse_guest_copy(src,staging,0,pitch,0,true)?;
                let rect=[g.gran.width-4,g.gran.height-4,8,8];
                assert!(s.sparse_guest_image_copy(dst,src,0,0,rect,[4,4]).is_err());
                assert!(s.sparse_images[&dst].pages.values().all(|p|!p.initialized));
                s.write(staging,0,&sentinel)?;
                s.sparse_guest_copy(dst,staging,0,pitch,0,true)?;
                // Invalid late mip in a full resource copy cannot modify mip zero.
                assert!(s.sparse_guest_image_copy(dst,src,u32::MAX,u32::MAX,[0;4],[0;2]).is_err());
                s.sparse_guest_copy(dst,readback,0,pitch,0,false)?;
                assert_eq!(s.read(readback,0,bytes as usize)?,sentinel);
                s.sparse_guest_image_copy(dst,src,0,0,rect,[4,4])?;
                s.sparse_guest_copy(dst,readback,0,pitch,0,false)?;
                let mut expected=sentinel.clone();
                for y in 0..8/g.block{
                    let begin=((rect[1]/g.block+y)*pitch+rect[0]/g.block*g.element) as usize;
                    let dest=((4/g.block+y)*pitch+4/g.block*g.element) as usize;
                    let n=(8/g.block*g.element) as usize;
                    expected[dest..dest+n].copy_from_slice(&source[begin..begin+n]);
                }
                assert_eq!(s.read(readback,0,bytes as usize)?,expected);
                assert!(s.sparse_guest_image_copy(dst,src,0,0,[g.width,0,8,8],[0,0]).is_err());
                assert!(s.sparse_guest_image_copy(src,src,0,0,rect,[0,0]).is_err());
                s.write(staging,0,&source)?;
                for mip in 1..g.mips{
                    let p=((g.width>>mip).max(1).div_ceil(g.block)*g.element).next_multiple_of(256);
                    s.sparse_guest_copy(src,staging,0,p,mip,true)?;
                }
                s.sparse_guest_image_copy(dst,src,u32::MAX,u32::MAX,[0;4],[0;2])?;
                for mip in 0..g.mips{
                    let row=((g.width>>mip).max(1).div_ceil(g.block)*g.element) as usize;
                    let h=(g.height>>mip).max(1).div_ceil(g.block) as usize;
                    let p=(row as u32).next_multiple_of(256);
                    s.sparse_guest_copy(dst,readback,0,p,mip,false)?;
                    let actual=s.read(readback,0,h*p as usize)?;
                    for y in 0..h{
                        let at=y*p as usize;assert_eq!(&actual[at..at+row],&source[at..at+row]);
                    }
                }
                s.sparse_wire_destroy(src)?;s.sparse_wire_destroy(dst)?;
                for heap in heaps{s.sparse_explicit_heap_destroy(heap)?;}
                s.destroy(staging)?;s.destroy(readback)?;
                assert_eq!((s.logical,s.allocated,s.evicted_bytes,s.allocation_slots()),base);s.audit_memory_accounting()?;
            }
            Ok(())
        }).unwrap();ctx.close().unwrap();
        println!("V07 SPARSE_IMAGE_COPY_PHYSICAL PASS formats=2 offset=1 full=1 tail=1 atomic_reject=1 cleanup=1");
    }
    #[test]
    #[ignore="requires physical sparse image support"]
    fn native_sparse_guest_texture_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes,s.allocation_slots());
            for dxgi in [28u32,71]{
                let id=s.sparse_wire_create(1024,512,1,11,dxgi)?;
                let img=&s.sparse_images[&id];let g=img.geometry;
                let block=img.block_bytes;assert_eq!(block,65536);
                let tail=img.tail.ok_or(Error::Invalid)?;
                let keys=SparseViewRange{first_mip:0,mips:1,first_layer:0,layers:1,arrayed:false}.read_tiles(g)?;
                let heap=s.sparse_explicit_heap_create(id,keys.len() as u64*block+tail.size)?;
                let mut maps=keys.iter().enumerate().map(|(i,&tile)|ExplicitRegion{
                    target:SparseBinding::Tile{image:id,tile},heap,offset:i as u64*block}).collect::<Vec<_>>();
                let last=maps.pop().unwrap();
                s.sparse_explicit_regions(&maps)?;
                let row=u64::from(g.width.div_ceil(g.block))*u64::from(g.element);
                let pitch=(row.next_multiple_of(256)+256) as u32;
                let rows=g.height.div_ceil(g.block) as usize;
                let bytes=512+u64::from(pitch)*rows as u64;
                let staging=s.create(bytes)?;let readback=s.create(bytes)?;
                let mut source=vec![0x21;bytes as usize];
                for y in 0..rows{for x in 0..row as usize{source[512+y*pitch as usize+x]=((x*13+y*7)%251) as u8;}}
                s.write(staging,0,&source)?;
                assert!(s.sparse_guest_copy(id,staging,512,pitch,0,true).is_err());
                assert!(s.sparse_images[&id].pages.values().all(|p|!p.initialized));
                s.sparse_explicit_regions(&[last,ExplicitRegion{target:SparseBinding::Tail{image:id,layer:0},
                    heap,offset:keys.len() as u64*block}])?;
                assert!(s.sparse_explicit_heap_destroy(heap).is_err());
                assert!(s.sparse_guest_copy(id,staging,4,pitch,0,true).is_err());
                assert!(s.sparse_guest_copy(id,staging,512,1,0,true).is_err());
                assert!(s.sparse_guest_region(id,staging,512,256,0,true,[0,0,4,4]).is_err());
                assert!(s.sparse_images[&id].pages.values().all(|p|!p.initialized));
                s.sparse_guest_copy(id,staging,512,pitch,0,true)?;
                s.write(readback,0,&vec![0xa5;bytes as usize])?;
                s.sparse_guest_copy(id,readback,512,pitch,0,false)?;
                let actual=s.read(readback,0,bytes as usize)?;
                let mut expected=vec![0xa5;bytes as usize];
                for y in 0..rows{let start=512+y*pitch as usize;expected[start..start+row as usize].copy_from_slice(&source[start..start+row as usize]);}
                assert_eq!(actual,expected);
                // Cross both tile boundaries. The same test operates on
                // RGBA texels or BC blocks, with nonzero linear offsets.
                let rect=[g.gran.width-4,g.gran.height-4,8,8];
                let patch_pitch=256u32;let patch_offset=1024u64;
                let patch_rows=(rect[3]/g.block) as usize;
                let patch_row=(rect[2]/g.block*g.element) as usize;
                let mut patch=vec![0x6d;patch_pitch as usize*patch_rows];
                for y in 0..patch_rows{for x in 0..patch_row{patch[y*patch_pitch as usize+x]=(x+3*y+77) as u8;}}
                s.write(staging,patch_offset,&patch)?;
                assert!(s.sparse_guest_region(id,staging,patch_offset,patch_pitch,0,true,[g.width,0,8,8]).is_err());
                s.sparse_guest_region(id,staging,patch_offset,patch_pitch,0,true,rect)?;
                s.write(readback,0,&vec![0xa5;bytes as usize])?;
                s.sparse_guest_copy(id,readback,512,pitch,0,false)?;
                for y in 0..patch_rows{
                    let at=512+(rect[1]/g.block) as usize*pitch as usize+y*pitch as usize+(rect[0]/g.block*g.element) as usize;
                    expected[at..at+patch_row].copy_from_slice(&patch[y*patch_pitch as usize..y*patch_pitch as usize+patch_row]);
                }
                assert_eq!(s.read(readback,0,bytes as usize)?,expected);
                s.write(readback,0,&vec![0xa5;bytes as usize])?;
                s.sparse_guest_region(id,readback,patch_offset,patch_pitch,0,false,rect)?;
                let got=s.read(readback,patch_offset,patch.len())?;
                for y in 0..patch_rows{
                    let at=y*patch_pitch as usize;
                    assert_eq!(&got[at..at+patch_row],&patch[at..at+patch_row]);
                    assert!(got[at+patch_row..at+patch_pitch as usize].iter().all(|&b|b==0xa5));
                }
                // Restore staging for the independent packed-mip test.
                s.write(staging,0,&source)?;
                let range=s.sparse_graphics_range(id,0,1)?;
                s.with_sparse_sampled_views(&[(id,range,false)],|s,views|{
                    assert_eq!(views[0],s.sparse_graphics_view(id,range)?);Ok(())
                })?;
                let mip=g.tail;
                let row=u64::from((g.width>>mip).max(1).div_ceil(g.block))*u64::from(g.element);
                let rows=(g.height>>mip).max(1).div_ceil(g.block) as usize;
                let pitch=row.next_multiple_of(256) as u32;
                s.sparse_guest_copy(id,staging,512,pitch,mip,true)?;
                s.write(readback,0,&vec![0xa5;bytes as usize])?;
                s.sparse_guest_copy(id,readback,512,pitch,mip,false)?;
                let actual=s.read(readback,0,bytes as usize)?;
                for y in 0..rows{let at=512+y*pitch as usize;assert_eq!(&actual[at..at+row as usize],&source[at..at+row as usize]);}
                s.sparse_explicit_regions(&[ExplicitRegion{target:SparseBinding::Tail{image:id,layer:0},heap:0,offset:0}])?;
                assert!(s.sparse_guest_copy(id,readback,512,pitch,mip,false).is_err());
                s.sparse_wire_destroy(id)?;s.sparse_explicit_heap_destroy(heap)?;
                s.destroy(staging)?;s.destroy(readback)?;
                assert_eq!((s.logical,s.allocated,s.evicted_bytes,s.allocation_slots()),base);s.audit_memory_accounting()?;
            }
            Ok(())
        }).unwrap();ctx.close().unwrap();
        println!("V07 RESERVED_TEXTURE_PHYSICAL PASS formats=2 pitched=1 tail=1 padding=1 rollback=1 sampled=1 cleanup=1");
        println!("V07 SPARSE_REGION_PHYSICAL PASS formats=2 cross_tiles=1 partial_undefined_reject=1 offset=1 padding=1 unchanged=1");
    }
    #[test]
    #[ignore="requires physical sparse image support"]
    fn native_sparse_explicit_heaps_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes,s.allocation_slots());
            let a=s.sparse_image_create(512,512,1,1,vk::Format::R8G8B8A8_UNORM)?;
            let b=s.sparse_image_create(512,512,1,1,vk::Format::R8G8B8A8_UNORM)?;
            let block=s.sparse_images[&a].block_bytes;
            let h=s.sparse_explicit_heap_create(a,block*4)?;
            let other=s.sparse_explicit_heap_create(b,block*2)?;
            let staging=s.create(block)?;
            let k=Tile{mip:0,layer:0,x:0,y:0};let k2=Tile{x:1,..k};
            let map=|image,tile,heap,offset|ExplicitMap{image,tile,heap,offset};
            let before=s.allocated;
            s.sparse_explicit_maps(&[map(a,k,h,0),map(b,k,h,block)])?;
            assert_eq!(s.allocated,before);s.audit_memory_accounting()?;
            for (id,v) in [(a,0x33),(b,0x77)]{
                s.write(staging,0,&vec![v;block as usize])?;s.sparse_image_transfer(id,k,staging,0,true)?;
            }
            let ticket=s.completed_timeline()?;
            assert!(s.sparse_explicit_maps(&[map(a,k2,h,block)]).is_err());
            assert!(s.sparse_explicit_maps(&[map(a,k2,h,1)]).is_err());
            assert!(s.sparse_explicit_maps(&[map(a,k2,h,2*block),map(b,k2,h,2*block)]).is_err());
            assert!(s.sparse_explicit_heap_destroy(h).is_err());
            assert!(s.sparse_image_set(a,k,false).is_err());
            assert!(s.sparse_image_set_batch(&[(SparseBinding::Tile{image:a,tile:k},false)]).is_err());
            assert!(s.sparse_image_evict(a,k).is_err());
            assert_eq!(s.completed_timeline()?,ticket);
            assert_eq!(s.sparse_explicit_maps(&[map(a,k,h,0)])?,ticket);
            assert!(s.sparse_images[&a].pages[&k].initialized);
            s.sparse_explicit_maps(&[map(a,k,other,0)])?;
            assert!(!s.sparse_images[&a].pages[&k].initialized);
            assert!(s.sparse_image_transfer(a,k,staging,0,false).is_err());
            s.sparse_image_transfer(b,k,staging,0,false)?;
            assert_eq!(s.read(staging,0,block as usize)?,vec![0x77;block as usize]);
            s.sparse_explicit_maps(&[map(b,k2,h,0),map(b,k,0,0)])?;
            s.sparse_image_destroy(b)?;s.sparse_explicit_heap_destroy(h)?;
            assert!(s.sparse_explicit_heap_destroy(other).is_err());
            s.sparse_image_destroy(a)?;s.sparse_explicit_heap_destroy(other)?;s.destroy(staging)?;
            assert_eq!((s.logical,s.allocated,s.evicted_bytes,s.allocation_slots()),base);s.audit_memory_accounting()
        }).unwrap();ctx.close().unwrap();
        println!("CORE SPARSE_EXPLICIT_HEAPS PASS shared=1 replacement=1 alias_reject=1 no_op=1 lifetime=1 cleanup=1");
    }
    #[test]
    fn explicit_sparse_interval_wire_checks(){
        let key=SparseBinding::Tail{image:1,layer:0};
        let ranges=BTreeMap::from([(65536,(131072,key))]);
        assert!(!explicit_overlap(&ranges,0,65536));
        assert!(explicit_overlap(&ranges,0,65537));
        assert!(explicit_overlap(&ranges,131072,196608));
        assert!(!explicit_overlap(&ranges,196608,262144));
        let mut r=vec![0u8;48];r[0]=1;r[8]=2;r[24]=1;
        assert_eq!(decode_explicit_sparse_regions(&r).unwrap()[0],ExplicitRegion{target:key,heap:2,offset:0});
        r[40]=1;assert!(decode_explicit_sparse_regions(&r).is_err());
        r[40]=0;r[44]=1;assert!(decode_explicit_sparse_regions(&r).is_err());
        assert!(decode_explicit_sparse_regions(&r[..47]).is_err());
    }
    #[test]
    #[ignore="requires physical sparse image support"]
    fn native_sparse_explicit_tail_heaps_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated,s.evicted_bytes,s.allocation_slots());
            let id=s.sparse_image_create(512,512,2,10,vk::Format::R8G8B8A8_UNORM)?;
            let img=&s.sparse_images[&id];let g=img.geometry;let t=img.tail.ok_or(Error::Invalid)?;
            let block=img.block_bytes;let size=t.size;
            let heap=s.sparse_explicit_heap_create(id,size*2+block*2)?;
            let staging=s.create(block*2)?;
            let k=Tile{mip:0,layer:0,x:0,y:0};
            let tile=SparseBinding::Tile{image:id,tile:k};
            let tail=SparseBinding::Tail{image:id,layer:0};
            let row=|target,offset|ExplicitRegion{target,heap,offset};
            let before=s.allocated;
            assert!(s.sparse_explicit_regions(&[row(tail,0),row(tile,size-block)]).is_err());
            if t.single{assert!(s.sparse_explicit_regions(&[row(tail,0),row(SparseBinding::Tail{image:id,layer:1},size)]).is_err());}
            s.sparse_explicit_regions(&[row(tail,0),row(tile,size)])?;
            assert_eq!(s.allocated,before);s.audit_memory_accounting()?;
            assert!(s.sparse_explicit_regions(&[row(tile,size-block)]).is_err());
            assert!(s.sparse_tail_set(id,0,false).is_err());
            assert!(s.sparse_image_set_batch(&[(tail,false)]).is_err());
            assert!(s.sparse_tail_evict(id,0).is_err());
            let tk=Tile{mip:g.mips-1,layer:0,x:0,y:0};
            let n=g.tail_mip(tk)?.2;
            s.write(staging,0,&vec![0x4d;n as usize])?;
            s.sparse_transfer_batch(&[SparseTransfer{image:id,tile:tk,staging,offset:0,upload:true},
                SparseTransfer{image:id,tile:tk,staging,offset:block,upload:false}])?;
            assert_eq!(s.read(staging,block,n as usize)?,vec![0x4d;n as usize]);
            let ticket=s.completed_timeline()?;
            assert_eq!(s.sparse_explicit_regions(&[row(tail,0)])?,ticket);
            assert!(s.sparse_images[&id].tail_initialized.contains(&(tk.mip,tk.layer)));
            assert!(s.sparse_explicit_heap_destroy(heap).is_err());
            s.sparse_explicit_regions(&[row(tail,size+block)])?;
            assert!(!s.sparse_images[&id].tail_initialized.contains(&(tk.mip,tk.layer)));
            assert!(s.sparse_image_transfer(id,tk,staging,0,false).is_err());
            s.sparse_image_destroy(id)?;s.sparse_explicit_heap_destroy(heap)?;s.destroy(staging)?;
            assert_eq!((s.logical,s.allocated,s.evicted_bytes,s.allocation_slots()),base);s.audit_memory_accounting()
        }).unwrap();ctx.close().unwrap();
        println!("CORE SPARSE_EXPLICIT_TAIL_HEAPS PASS mixed=1 interval_reject=1 initialization=1 readback=1 cleanup=1");
    }
    #[test]fn opaque_tail_ranges_checked(){
        let req=vk::MemoryRequirements{size:1024,alignment:64,memory_type_bits:1};
        let r=vk::SparseImageMemoryRequirements{image_mip_tail_offset:128,image_mip_tail_size:64,image_mip_tail_stride:128,..Default::default()};
        let t=Tail::checked(r,req,3).unwrap();
        assert_eq!(t.range(2,3).unwrap(),(2,384,64));
        assert!(t.range(3,3).is_err());
        assert!(Tail::checked(vk::SparseImageMemoryRequirements{image_mip_tail_stride:32,..r},req,3).is_err());
        assert!(Tail::checked(vk::SparseImageMemoryRequirements{image_mip_tail_offset:960,..r},req,3).is_err());
        let r=vk::SparseImageMemoryRequirements{format_properties:vk::SparseImageFormatProperties{flags:vk::SparseImageFormatFlags::SINGLE_MIPTAIL,..Default::default()},image_mip_tail_stride:0,..r};
        let t=Tail::checked(r,req,3).unwrap();
        assert_eq!(t.range(2,3).unwrap(),(0,128,64));
    }
    #[test]
    #[ignore="requires physical sparse image support; set WORMHOLE_NATIVE_SPARSE_IMAGES=1"]
    fn native_sparse_image_tails_vulkan(){
        let mut ctx=crate::host::Context::session(0).unwrap();
        ctx.buffer_op(|s|{
            let base=(s.logical,s.allocated);
            let id=s.sparse_image_create(512,512,2,10,vk::Format::R8G8B8A8_UNORM)?;
            let img=&s.sparse_images[&id];
            let t=img.tail.ok_or(Error::Invalid)?;
            let g=img.geometry;
            let staging=s.create(65536*2)?;
            let cap=s.allocation_limit;s.allocation_limit=s.allocated;
            assert!(matches!(s.sparse_tail_set(id,0,true),Err(Error::Limit)));
            assert!(s.sparse_images[&id].tails.is_empty());
            s.allocation_limit=cap;
            let physical=s.allocated;
            s.sparse_tail_set(id,0,true)?;
            if t.single{assert!(matches!(s.sparse_tail_set(id,1,true),Err(Error::Invalid)));}
            else{s.sparse_tail_set(id,1,true)?;}
            assert_eq!(s.allocated,physical+t.size*if t.single{1}else{2});
            let mip=g.mips-1;
            let a=Tile{mip,layer:0,x:0,y:0};let b=Tile{layer:1,..a};
            assert!(matches!(s.sparse_image_transfer(id,a,staging,0,false),Err(Error::Invalid)));
            for (k,byte) in [(a,0x39),(b,0x72)]{
                s.write(staging,0,&[byte;4])?;s.sparse_image_transfer(id,k,staging,0,true)?;
            }
            s.sparse_tail_set(id,0,false)?;
            assert!(matches!(s.sparse_image_transfer(id,a,staging,0,false),Err(Error::Invalid)));
            if !t.single{
                s.sparse_image_transfer(id,b,staging,4,false)?;
                assert_eq!(s.read(staging,4,4)?,vec![0x72;4]);
            }
            s.sparse_tail_set(id,0,true)?;
            assert!(matches!(s.sparse_image_transfer(id,a,staging,0,false),Err(Error::Invalid)));
            if t.single{assert!(matches!(s.sparse_image_transfer(id,b,staging,0,false),Err(Error::Invalid)));}
            s.write(staging,0,&[0x55;4])?;s.sparse_image_transfer(id,a,staging,0,true)?;
            s.sparse_image_transfer(id,a,staging,4,false)?;assert_eq!(s.read(staging,4,4)?,vec![0x55;4]);
            s.audit_memory_accounting()?;s.sparse_image_destroy(id)?;s.destroy(staging)?;
            assert_eq!((s.logical,s.allocated),base);s.audit_memory_accounting()
        }).unwrap();
        ctx.close().unwrap();
        println!("CORE SPARSE_IMAGE_TAILS PASS layers=2 rollback=1 remap=1");
    }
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
