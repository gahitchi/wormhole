// SPDX-License-Identifier: GPL-3.0-only
//! Checked adapter to the pinned TuxBox XG address tables. No new swizzle math.
//! Bounded transfer runs; no GPU/CPU mapping assumptions about the guest.
use crate::{Result,runtime::BUDGET,texture::{ImageDesc,Format}};
use tuxbox_xg_layout::{Desc,Plane,MipAddresses};
pub const MAX_TOTAL_RUNS:usize=262144;
const MAX_RUNS:usize=65536;
pub fn plane(desc:ImageDesc,layout:u32)->Result<Plane>{
    if !matches!(layout,256|261){return Err("unsupported XG layout".into());}
    let format=match desc.format{Format::Rgba8=>28,Format::Bgra8=>87,Format::Bc1=>71,Format::Bc3=>77,Format::R8=>61,Format::Depth32=>return Err("XG depth layout unsupported".into())};
    let d=Desc{dimension:3,alignment:0,width:desc.width as u64,height:desc.height,
        slices:desc.layers as u16,mips:desc.mips as u16,format,samples:1,quality:0,layout,flags:0};
    let p=Plane::compute(&d).map_err(|e|format!("XG plane unsupported HRESULT={e:#x}"))?;
    if p.size==0 || p.size>BUDGET || p.element_bytes()!=desc.format.block().1 ||
        p.array_size()!=desc.layers || p.mip_count()!=desc.mips{return Err("XG plane size or geometry mismatch".into());}
    Ok(p)
}
/// Canonical typed guest backing geometry, independent of native VkImage
/// memory requirements. The pinned XG library is the address authority.
/// This does not claim that CPU-visible backing is coherent with Vulkan.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct TypedLayout {
    pub width:u32,pub height:u32,pub layers:u32,pub mips:u32,
    pub format:u32,pub layout:u32,pub flags:u32,pub alignment:u64,
}
impl TypedLayout {
    fn plane(self)->Result<Plane>{
        let f=crate::retail_format::xg_format(self.format).ok_or("unsupported typed XG format")?;
        if !(1..=16384).contains(&self.width)||!(1..=16384).contains(&self.height)||
            !(1..=2048).contains(&self.layers)||self.mips==0||
            self.mips>32-self.width.max(self.height).leading_zeros(){
            return Err("invalid XG geometry".into());
        }
        let flags=match self.layout{
            256|257|258 if self.flags&!0x0030_0004==0&&(self.flags&4==0||crate::retail_format::xg_storage(self.format))=>self.flags,
            261 if matches!(self.flags,0|0x0030_0000)=>0,
            _=>return Err("unsupported typed XG layout/flags".into()),
        };
        let alignment=match self.layout{
            256|257|258=>256,261=>4096,_=>unreachable!(),
        };
        let envelope=self.small_aligned_envelope();
        if self.alignment!=0&&self.alignment!=alignment&&!envelope{return Err("unsupported XG alignment".into());}
        let d=Desc{dimension:3,alignment:if envelope{alignment}else{self.alignment},width:u64::from(self.width),height:self.height,
            slices:self.layers as u16,mips:self.mips as u16,format:self.format,samples:1,quality:0,layout:self.layout,flags};
        let p=if matches!(self.layout,257|258){Plane::compute_microtile(&d)}else{Plane::compute(&d)}
            .map_err(|e|format!("typed XG HRESULT={e:#x}"))?;
        if p.size==0||p.size%alignment!=0||p.alignment!=alignment||p.element_bytes()!=f.bytes||
            p.array_size()!=self.layers||p.mip_count()!=self.mips{
            return Err("XG backing geometry mismatch".into());
        }
        if envelope&&p.size>65536{return Err("small XG reservation exceeds 64 KiB".into());}
        let mut ranges=Vec::new();
        for layer in 0..self.layers{for mip in 0..self.mips{
            let w=(self.width>>mip).max(1);let h=(self.height>>mip).max(1);
            let (pw,ph,_,_)=p.mip_extent(mip).ok_or("missing mip")?;
            let range=p.mip_range_in_slice(layer,mip).ok_or("missing mip backing")?;
            if pw!=w||ph!=h||range.end>p.size||range.end<range.start||
                range.end-range.start<u64::from(w)*u64::from(h)*u64::from(f.bytes){
                return Err("invalid typed XG mip extent".into());
            }
            ranges.push((range.start,range.end));
        }}
        ranges.sort_unstable();
        if ranges.windows(2).any(|w|w[0].1>w[1].0){return Err("overlapping XG mip backing".into());}
        Ok(p)
    }
    fn small_aligned_envelope(self)->bool{
        self.alignment==4096&&matches!(self.layout,256|257|258)
    }
    pub fn requirements(self)->Result<(u64,u64)>{
        let p=self.plane()?;
        // Reserve the entire guest interval, but never expand a projected
        // subresource into its alignment padding. Plane geometry is unchanged.
        if self.small_aligned_envelope(){Ok((p.size.next_multiple_of(4096),4096))}
        else{Ok((p.size,p.alignment))}
    }
    /// Build a checked transfer plan for one subresource. A full allocation
    /// can exceed a transfer budget; do not allocate temporary buffers
    /// merely to answer a metadata query.
    // One dense projection must fit both the 16 MiB RPC payload and the
    // 256-page XMem lease, including an unaligned first page.
    pub(crate) fn projected_span(self,mip:u32,layer:u32)->Result<std::ops::Range<u64>>{
        let p=self.plane()?;
        Self::projected_span_in_plane(&p,mip,layer)
    }
    fn projected_span_in_plane(p:&Plane,mip:u32,layer:u32)->Result<std::ops::Range<u64>>{
        let span=p.mip_range_in_slice(layer,mip).ok_or("invalid projected subresource")?;
        if span.end>p.size||span.end<=span.start||span.end-span.start>16*1024*1024-65536{
            return Err("projected subresource exceeds transfer budget".into());
        }
        Ok(span)
    }
    pub(crate) fn projected_plan(self,mip:u32,layer:u32)->Result<(u64,ProjectedPlan)>{
        let p=self.plane()?;
        let span=Self::projected_span_in_plane(&p,mip,layer)?;
        if p.size>u64::from(u32::MAX){return Err("projected allocation address space".into());}
        let f=crate::retail_format::xg_format(self.format).ok_or("typed format")?;
        let w=(self.width>>mip).max(1);let h=(self.height>>mip).max(1);
        let linear=w.checked_mul(h).and_then(|n|n.checked_mul(f.bytes)).ok_or("projected transfer size")?;
        let plan=ProjectedPlan::checked(&p,mip,layer,w,h,f.bytes,linear,span.clone())?;
        Ok((span.start,plan))
    }
    pub fn subresource_plan(self,mip:u32,layer:u32)->Result<CopyPlan>{
        let p=self.plane()?;
        if mip>=self.mips||layer>=self.layers||p.size>u64::from(u32::MAX){
            return Err("XG transfer address space or subresource limit".into());
        }
        let f=crate::retail_format::xg_format(self.format).ok_or("typed format")?;
        let w=(self.width>>mip).max(1);let h=(self.height>>mip).max(1);
        let linear=w.checked_mul(h).and_then(|n|n.checked_mul(f.bytes)).ok_or("XG transfer size overflow")?;
        CopyPlan::from_plane_limit(p,self.layout,mip,layer,w,h,f.bytes,linear,MAX_TOTAL_RUNS)
    }
}
/// Guest backing requirements are independent of Vulkan optimal-image requirements.
/// This does not authorize an Xbox descriptor or normalize its flags.
/// Reviewed TuxBox 11a278a color_plane rule allows 0x300000 on layout 0x105.
/// Bounded typed single-tile resources and the previously qualified full R8 plane.
pub fn retail_requirements(width:u32,height:u32,format:u32,layout:u32,flags:u32,alignment:u64)->Result<(u64,u64)>{
    // Swizzle 2 uses 256-byte display microtiles. The four-byte typed
    // profile supports both sampled-only and eligible UAV resources.
    // Backing geometry is separate from native image allocation.
    if layout==258{return retail_microtile_requirements(width,height,format,flags,alignment);}
    if (layout,flags)!=(261,0x00300000){return Err("unsupported retail XG profile".into());}
    if !matches!(alignment,0|4096){return Err("unsupported XG backing alignment".into());}
    let (p,_,expected)=retail_plane(width,height,format)?;
    if (p.size,p.alignment)!=(expected,4096){return Err("unexpected retail XG extent".into());}
    Ok((p.size,p.alignment))
}
fn retail_microtile_requirements(width:u32,height:u32,format:u32,flags:u32,alignment:u64)->Result<(u64,u64)>{
    if !crate::retail_format::by_dxgi(format).is_some_and(|f|f.bytes==4)||
        !(flags==0x00300000||(flags==0x00300004&&!matches!(format,29|67)))||!matches!(alignment,0|256)||
        !(1..=16384).contains(&width)||!(1..=16384).contains(&height){
        return Err("unsupported typed four-byte microtile profile".into());
    }
    let p=TypedLayout{width,height,layers:1,mips:1,format,layout:258,flags,alignment}.plane()?;
    // Swizzle 2 for four-byte elements occupies an 8x8, 256-byte tile.
    // Validate the independent extent formula against the pinned XG table.
    let expected=u64::from(width.div_ceil(8))*u64::from(height.div_ceil(8))*256;
    if p.size!=expected||p.alignment!=256||p.element_bytes()!=4||p.array_size()!=1||p.mip_count()!=1||
        p.mip_extent(0)!=Some((width,height,1,false)){
        return Err("typed microtile extent mismatch".into());
    }
    println!("V07 MICROTILE_REQUIREMENTS format={format} layout=258 width={width} height={height} bytes={} alignment={}",p.size,p.alignment);
    Ok((p.size,p.alignment))
}
fn retail_plane(width:u32,height:u32,format:u32)->Result<(Plane,u32,u64)>{
    let f=crate::retail_format::by_dxgi(format).ok_or("unsupported typed XG format")?;
    let expected=if (width,height,format)==(256,128,61){32768}else if f.single_tile(width,height){4096}else{return Err("unsupported retail XG dimensions".into());};
    let d=Desc{dimension:3,alignment:0,width:u64::from(width),height,slices:1,mips:1,format,samples:1,quality:0,layout:261,flags:0};
    let p=Plane::compute(&d).map_err(|e|format!("typed XG plane HRESULT={e:#x}"))?;
    if p.size!=expected||p.alignment!=4096||p.element_bytes()!=f.bytes||p.array_size()!=1||p.mip_count()!=1{return Err("typed XG plane mismatch".into());}
    Ok((p,f.bytes,expected))
}
/// The XG 1D export at TuxBox 11a278a993652c6d0b39399531282d10705daddc
/// explicitly uses the linear plane with height one. Its differential receipt
/// covers 4,104 layouts and 45,144 sampled element addresses. Only layout
/// 0x100 uses this adapter. Each row describes one original guest subresource.
#[derive(Clone,Copy,Debug)]
pub struct LinearDesc {
    pub dimension:u32, pub width:u32, pub height:u32, pub layers:u32, pub mips:u32,
    pub format:u32, pub flags:u32, pub requested:u64,
}
pub(crate) struct LinearBacking {
    pub desc:LinearDesc, pub bytes:u64, pub alignment:u64, pub pitch:u64, pub rows:Vec<(u64,u32)>,
}
impl LinearDesc {
    pub(crate) fn plan(self)->Result<LinearBacking>{
        let Self{dimension,width,height,layers,mips,format,flags,requested}=self;
        // A8 is supported by the linear plane layout, not legacy tiled XG.
        let f=crate::retail_format::line_format(format).ok_or("linear format")?;
        if flags & !0x0030_0004 != 0 || (flags & 4 != 0 && matches!(format,29|65|67))
            || !matches!(requested,0|256|4096|65536) {
            return Err("unsupported linear usage or alignment".into());
        }
        match dimension {
            2 if height==1 && (1..=16384).contains(&width) && (1..=3).contains(&layers)
                && (1..=3).contains(&mips) && width>>(mips-1)!=0=>{},
            3 if layers==1 && mips==1 && (1..=16384).contains(&width) &&
                (1..=16384).contains(&height) && flags & 4 == 0 &&
                (u64::from(width)*u64::from(f.bytes)).next_multiple_of(256)*u64::from(height)<=16*1024*1024-256=>{},
            _=>return Err("unsupported linear shape".into()),
        }
        // Pinned d3d12/device/placement.rs color_plane adapts only the 1D
        // geometry to dimension 3, alignment 0. Keep the requested alignment
        // for D3D placement and preserve the resource flags in both cases.
        let plane=Plane::compute(&Desc{dimension:3,alignment:if dimension==2{0}else{requested},
            width:u64::from(width),height,slices:layers as u16,mips:mips as u16,format,
            samples:1,quality:0,layout:256,flags}).map_err(|_|"linear plane")?;
        if plane.size==0||plane.size>16*1024*1024-256||plane.size%256!=0||plane.alignment!=256||plane.element_bytes()!=f.bytes{
            return Err("linear backing extent".into());
        }
        let pitch=(u64::from(width)*u64::from(f.bytes)).next_multiple_of(256);
        let mut rows=Vec::new();
        for layer in 0..layers {for mip in 0..mips {
            let w=width>>mip;
            let range=plane.mip_range_in_slice(layer,mip).ok_or("linear mip range")?;
            let offset=plane.element_offset_in_slice(layer,mip,0,0).ok_or("linear address")?;
            let last=offset.checked_add(u64::from(height-1)*pitch)
                .and_then(|n|n.checked_add(u64::from(w-1)*u64::from(f.bytes))).ok_or("linear row overflow")?;
            if range.start!=offset||range.end>plane.size||last.checked_add(u64::from(f.bytes)).is_none_or(|end|end>range.end)||
                plane.element_offset_in_slice(layer,mip,u64::from(w-1),height-1)!=Some(last){
                return Err("linear row extent".into());
            }
            rows.push((offset,w));
        }}
        Ok(LinearBacking{desc:self,bytes:plane.size,alignment:requested.max(plane.alignment),pitch,rows})
    }
}
/// Single-mip 2D array, using the existing XG plane slice addressing.
pub fn retail_array_requirements(width:u32,height:u32,layers:u32,format:u32,layout:u32,flags:u32,alignment:u64)->Result<(u64,u64)>{
    if !(2..=64).contains(&layers){return Err("unsupported XG array layers".into());}
    let (slice,align)=retail_requirements(width,height,format,layout,flags,alignment)?;
    let d=Desc{dimension:3,alignment:0,width:u64::from(width),height,slices:layers as u16,mips:1,format,samples:1,quality:0,layout:261,flags:0};
    let p=Plane::compute(&d).map_err(|e|format!("XG array HRESULT={e:#x}"))?;
    if p.size!=slice*u64::from(layers)||p.alignment!=align||p.array_size()!=layers{return Err("XG array extent mismatch".into());}
    Ok((p.size,p.alignment))
}
/// True 3D single-mip guest backing, independent of host VkImage memory.
fn retail_volume_plane(width:u32,height:u32,depth:u32,format:u32)->Result<(Plane,u32)>{
    let f=crate::retail_format::by_dxgi(format).ok_or("unsupported XG volume format")?;
    if !f.single_volume_tile(width,height,depth){return Err("unsupported XG volume dimensions".into());}
    let d=Desc{dimension:3,alignment:0,width:u64::from(width),height,slices:depth as u16,mips:1,format,samples:1,quality:0,layout:261,flags:0};
    let p=Plane::compute_4k_volume(&d).map_err(|e|format!("XG volume HRESULT={e:#x}"))?;
    if p.size!=4096||p.alignment!=4096||p.element_bytes()!=f.bytes||p.mip_count()!=1||p.mip_extent(0)!=Some((width,height,depth,false)){
        return Err("XG volume extent mismatch".into());
    }
    Ok((p,f.bytes))
}
pub fn retail_volume_requirements(width:u32,height:u32,depth:u32,format:u32,layout:u32,flags:u32,alignment:u64)->Result<(u64,u64)>{
    if (layout,flags)!=(261,0x00300000)||!matches!(alignment,0|4096){return Err("unsupported XG volume profile".into());}
    let (p,_)=retail_volume_plane(width,height,depth,format)?;Ok((p.size,p.alignment))
}
pub fn backing_requirements(desc:ImageDesc,layout:u32,requested_alignment:u64)->Result<(u64,u64)>{
    let p=plane(desc,layout)?;
    if p.alignment==0 || !p.alignment.is_power_of_two() || p.size%p.alignment!=0{
        return Err("invalid XG backing requirements".into());
    }
    if requested_alignment!=0 && requested_alignment!=p.alignment{
        return Err("unsupported XG backing alignment".into());
    }
    Ok((p.size,p.alignment))
}
/// A transfer contract shared by the existing explicit-run reference and
/// the compact, checked projected-mip path.
pub(crate) trait MappedCopy {
    fn source_bytes(&self)->u32;
    fn linear_bytes(&self)->u32;
    fn copy(&self,source:&[u8],dest:&mut [u8])->Result<()>;
    fn retile(&self,linear:&[u8],tiled:&mut [u8])->Result<()>;
}
/// One bit per source byte, restricted to the actual projected span, not
/// the full guest allocation. Released before staging is allocated.
struct SourceCoverage { words:Vec<u64>,bytes:u64 }
impl SourceCoverage {
    fn new(bytes:u64)->Result<Self>{
        if bytes==0||bytes>16*1024*1024-65536{return Err("projected coverage extent".into());}
        let n=bytes.div_ceil(64) as usize;
        let mut words=Vec::new();
        words.try_reserve_exact(n).map_err(|_|"projected coverage allocation")?;
        words.resize(n,0);
        Ok(Self{words,bytes})
    }
    fn mark(&mut self,start:u64,bytes:u64)->Result<()>{
        let end=start.checked_add(bytes).ok_or("XG coverage overflow")?;
        if bytes==0||end>self.bytes{return Err("XG coverage bounds".into());}
        let mut at=start;
        while at<end{
            let bit=(at%64) as u32;
            let count=(end-at).min(u64::from(64-bit)) as u32;
            let mask=if count==64{u64::MAX}else{((1u64<<count)-1)<<bit};
            let word=&mut self.words[(at/64) as usize];
            if *word&mask!=0{return Err("XG source runs overlap".into());}
            *word|=mask;at+=u64::from(count);
        }
        Ok(())
    }
}
/// The exact vendored TuxBox row/column address table is retained instead
/// of expanding every contiguous run into an owned vector. The immutable
/// table is independently checked before any caller memory is modified.
pub(crate) struct ProjectedPlan {
    pub source_bytes:u32,pub linear_bytes:u32,
    origin:u64,row:u64,element:u32,table:MipAddresses,
}
impl ProjectedPlan {
    fn checked(p:&Plane,mip:u32,layer:u32,cols:u32,rows:u32,elem:u32,
        linear_bytes:u32,span:std::ops::Range<u64>)->Result<Self>{
        let row=u64::from(cols)*u64::from(elem);
        let (pw,ph,_,_)=p.mip_extent(mip).ok_or("XG mip out of range")?;
        if elem==0||cols!=pw||rows!=ph||span.end>p.size||span.end<=span.start{
            return Err("projected XG geometry mismatch".into());
        }
        let source_bytes=u32::try_from(span.end-span.start).map_err(|_|"projected span size")?;
        let table=p.mip_addresses(layer,mip,cols,rows).ok_or("XG address table unavailable")?;
        let mut coverage=SourceCoverage::new(u64::from(source_bytes))?;
        let mut end=0u64;let mut previous_source_end=None;let mut runs=0usize;
        table.try_for_each_run(|source,y,x,n|->Result<()>{
            let bytes=n as u64;
            let dest=u64::from(y)*row+u64::from(x)*u64::from(elem);
            let source_end=source.checked_add(bytes).ok_or("XG source overflow")?;
            let dest_end=dest.checked_add(bytes).ok_or("XG destination overflow")?;
            if bytes==0||source%u64::from(elem)!=0||bytes%u64::from(elem)!=0||
                source<span.start||source_end>span.end||dest!=end||dest_end>u64::from(linear_bytes){
                return Err("XG address run out of range or incomplete".into());
            }
            // Same merged-run admission limit as the old projected plan.
            if previous_source_end!=Some(source){runs+=1;}
            if runs>1048576{return Err("XG per-mip run budget exceeded".into());}
            coverage.mark(source-span.start,bytes)?;
            previous_source_end=Some(source_end);end=dest_end;Ok(())
        })?;
        if end!=u64::from(linear_bytes){return Err("XG destination coverage mismatch".into());}
        Ok(Self{source_bytes,linear_bytes,origin:span.start,row,element:elem,table})
    }
    pub fn copy(&self,source:&[u8],dest:&mut [u8])->Result<()>{
        if source.len()!=self.source_bytes as usize||dest.len()!=self.linear_bytes as usize{
            return Err("XG copy buffer length mismatch".into());
        }
        if !self.table.detile(source,self.origin,dest,self.row as usize){
            return Err("validated XG table copy failed".into());
        }
        Ok(())
    }
    pub fn retile(&self,linear:&[u8],tiled:&mut [u8])->Result<()>{
        if linear.len()!=self.linear_bytes as usize||tiled.len()!=self.source_bytes as usize{
            return Err("XG copy buffer length mismatch".into());
        }
        self.table.try_for_each_run(|source,y,x,n|->Result<()>{
            let at=usize::try_from(source.checked_sub(self.origin).ok_or("XG offset")?).map_err(|_|"XG source index overflow")?;
            let dest=usize::try_from(u64::from(y)*self.row+u64::from(x)*u64::from(self.element)).map_err(|_|"XG destination index overflow")?;
            let src=linear.get(dest..dest.checked_add(n).ok_or("XG linear overflow")?).ok_or("XG linear bounds")?;
            let dst=tiled.get_mut(at..at.checked_add(n).ok_or("XG tiled overflow")?).ok_or("XG tiled bounds")?;
            dst.copy_from_slice(src);Ok(())
        })
    }
}
impl MappedCopy for ProjectedPlan {
    fn source_bytes(&self)->u32{self.source_bytes}
    fn linear_bytes(&self)->u32{self.linear_bytes}
    fn copy(&self,source:&[u8],dest:&mut [u8])->Result<()>{ProjectedPlan::copy(self,source,dest)}
    fn retile(&self,linear:&[u8],tiled:&mut [u8])->Result<()>{ProjectedPlan::retile(self,linear,tiled)}
}
impl MappedCopy for CopyPlan {
    fn source_bytes(&self)->u32{self.source_bytes}
    fn linear_bytes(&self)->u32{self.linear_bytes}
    fn copy(&self,source:&[u8],dest:&mut [u8])->Result<()>{CopyPlan::copy(self,source,dest)}
    fn retile(&self,linear:&[u8],tiled:&mut [u8])->Result<()>{CopyPlan::retile(self,linear,tiled)}
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Run{pub source:u64,pub dest:u64,pub bytes:u64}
#[derive(Debug)]
pub struct CopyPlan{pub layout:u32,pub source_bytes:u32,pub linear_bytes:u32,pub runs:Vec<Run>}
impl CopyPlan{
    pub fn build(desc:ImageDesc,layout:u32,mip:u32,layer:u32)->Result<Self>{
        let p=plane(desc,layout)?;
        if layer>=desc.layers{return Err("XG layer out of range".into());}
        let (w,h)=desc.extent(mip)?;
        let (block,elem)=desc.format.block();
        let cols=w.div_ceil(block);let rows=h.div_ceil(block);
        let linear_bytes=desc.bytes(mip)?;
        Self::from_plane(p,layout,mip,layer,cols,rows,elem,linear_bytes)
    }
    // Bounded addressed microtile execution uses the existing general typed
    // layout planner, preserving its independent run budget.
    #[cfg(test)]
    pub(crate) fn microtile(width:u32,height:u32)->Result<Self>{
        Self::typed_microtile(width,height,42,0x00300004)
    }
    pub(crate) fn typed_microtile(width:u32,height:u32,format:u32,flags:u32)->Result<Self>{
        let (bytes,_)=retail_microtile_requirements(width,height,format,flags,0)?;
        let d=TypedLayout{width,height,layers:1,mips:1,format,layout:258,flags,alignment:0};
        if bytes>4*1024*1024{return Err("microtile transfer extent limit".into());}
        d.subresource_plan(0,0)
    }
    pub(crate) fn retail(width:u32,height:u32,dxgi:u32)->Result<Self>{
        let (p,elem,_)=retail_plane(width,height,dxgi)?;
        let linear=width.checked_mul(height).and_then(|n|n.checked_mul(elem)).ok_or("typed XG size overflow")?;
        Self::from_plane(p,261,0,0,width,height,elem,linear)
    }
    pub(crate) fn retail_array(width:u32,height:u32,layers:u32,format:u32)->Result<Self>{
        let (bytes,_)=retail_array_requirements(width,height,layers,format,261,0x00300000,0)?;
        let f=crate::retail_format::by_dxgi(format).ok_or("array format")?;
        let d=Desc{dimension:3,alignment:0,width:u64::from(width),height,slices:layers as u16,mips:1,format,samples:1,quality:0,layout:261,flags:0};
        let p=Plane::compute(&d).map_err(|e|format!("XG array HRESULT={e:#x}"))?;
        let linear=width.checked_mul(height).and_then(|v|v.checked_mul(f.bytes)).ok_or("array size")?;
        let mut runs=Vec::new();for layer in 0..layers{
            let slice=Self::from_plane(p,261,0,layer,width,height,f.bytes,linear)?;
            if runs.len()+slice.runs.len()>MAX_RUNS{return Err("XG array run budget".into());}
            runs.extend(slice.runs.into_iter().map(|mut r|{r.dest+=u64::from(linear)*u64::from(layer);r}));
        }
        Ok(Self{layout:261,source_bytes:bytes as u32,linear_bytes:linear.checked_mul(layers).ok_or("array size")?,runs})
    }
    pub(crate) fn retail_volume(width:u32,height:u32,depth:u32,format:u32)->Result<Self>{
        let (p,elem)=retail_volume_plane(width,height,depth,format)?;
        let linear_bytes=width.checked_mul(height).and_then(|v|v.checked_mul(depth)).and_then(|v|v.checked_mul(elem)).ok_or("XG volume size overflow")?;
        let mut runs=Vec::<Run>::new();let mut touched=[false;4096];let mut dest=0u64;
        for z in 0..depth{for y in 0..height{for x in 0..width{
            let source=p.element_offset_in_volume(z,0,u64::from(x),y).ok_or("XG volume address unavailable")?;
            let bytes=u64::from(elem);let end=source.checked_add(bytes).ok_or("XG volume address overflow")?;
            if source%bytes!=0||end>p.size||touched[source as usize..end as usize].iter().any(|v|*v){return Err("XG volume addresses overlap or escape tile".into());}
            touched[source as usize..end as usize].fill(true);
            if let Some(last)=runs.last_mut(){if last.source+last.bytes==source&&last.dest+last.bytes==dest{last.bytes+=bytes;dest+=bytes;continue;}}
            runs.push(Run{source,dest,bytes});dest+=bytes;
        }}}
        if dest!=u64::from(linear_bytes){return Err("XG volume coverage mismatch".into());}
        Ok(Self{layout:261,source_bytes:4096,linear_bytes,runs})
    }
    fn from_plane(p:Plane,layout:u32,mip:u32,layer:u32,cols:u32,rows:u32,elem:u32,linear_bytes:u32)->Result<Self>{
        Self::from_plane_limit(p,layout,mip,layer,cols,rows,elem,linear_bytes,MAX_RUNS)
    }
    fn from_plane_limit(p:Plane,layout:u32,mip:u32,layer:u32,cols:u32,rows:u32,elem:u32,linear_bytes:u32,run_limit:usize)->Result<Self>{
        let row=cols as u64*elem as u64;
        let (pw,ph,_,_)=p.mip_extent(mip).ok_or("XG mip out of range")?;
        if pw!=cols || ph!=rows{return Err("XG visible extent mismatch".into());}
        let range=p.mip_range_in_slice(layer,mip).ok_or("XG mip range unavailable")?;
        if range.end>p.size{return Err("XG mip exceeds plane".into());}
        let table=p.mip_addresses(layer,mip,cols,rows).ok_or("XG address table unavailable")?;
        let mut runs=Vec::<Run>::new();let mut end=0u64;
        table.try_for_each_run(|source,y,x,n|->Result<()>{
            let bytes=n as u64;let dest=y as u64*row+x as u64*elem as u64;
            let source_end=source.checked_add(bytes).ok_or("XG source overflow")?;
            let dest_end=dest.checked_add(bytes).ok_or("XG destination overflow")?;
            if bytes==0 || source%elem as u64!=0 || bytes%elem as u64!=0 ||
                source<range.start || source_end>range.end || dest!=end || dest_end>linear_bytes as u64{
                return Err("XG address run out of range or incomplete".into());
            }
            end=dest_end;
            // Merge contiguous runs when both source and destination agree.
            if let Some(last)=runs.last_mut(){
                if last.source+last.bytes==source && last.dest+last.bytes==dest{last.bytes+=bytes;return Ok(());}
            }
            if runs.len()>=run_limit{return Err("XG per-mip run budget exceeded".into());}
            runs.push(Run{source,dest,bytes});Ok(())
        })?;
        if end!=linear_bytes as u64{return Err("XG destination coverage mismatch".into());}
        let mut intervals:Vec<_>=runs.iter().map(|r|(r.source,r.source+r.bytes)).collect();
        intervals.sort_unstable();
        if intervals.windows(2).any(|w|w[0].1>w[1].0){return Err("XG source runs overlap".into());}
        Ok(Self{layout,source_bytes:p.size as u32,linear_bytes,runs})
    }
    // Reverse the same checked, disjoint runs. Preserve unmapped guest padding.
    pub fn retile(&self,linear:&[u8],tiled:&mut [u8])->Result<()>{
        if linear.len()!=self.linear_bytes as usize || tiled.len()!=self.source_bytes as usize{return Err("XG copy buffer length mismatch".into());}
        for r in &self.runs{
            let s=r.source as usize;let d=r.dest as usize;let n=r.bytes as usize;
            tiled[s..s+n].copy_from_slice(&linear[d..d+n]);
        }Ok(())
    }
    pub fn copy(&self,source:&[u8],dest:&mut [u8])->Result<()>{
        if source.len()!=self.source_bytes as usize || dest.len()!=self.linear_bytes as usize{return Err("XG copy buffer length mismatch".into());}
        for r in &self.runs{
            let s=r.source as usize;let d=r.dest as usize;let n=r.bytes as usize;
            dest[d..d+n].copy_from_slice(&source[s..s+n]);
        }Ok(())
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn compact_coverage_matches_byte_oracle(){
        for size in [1u64,63,64,65,129,257]{
            let mut proof=SourceCoverage::new(size).unwrap();
            let mut oracle=vec![false;size as usize];let mut seed=17u32;
            for _ in 0..1024{
                seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let start=u64::from(seed)%size;
                let n=(u64::from(seed>>16)%80+1).min(size-start);
                let wanted=oracle[start as usize..(start+n) as usize].iter().all(|v|!*v);
                // Failed validation abandons the proof; use a fresh copy
                // for each candidate so a partial mark cannot affect it.
                let mut candidate=SourceCoverage{words:proof.words.clone(),bytes:size};
                assert_eq!(candidate.mark(start,n).is_ok(),wanted);
                if wanted{oracle[start as usize..(start+n) as usize].fill(true);proof=candidate;}
            }
            assert!(proof.mark(size,1).is_err());
            assert!(proof.mark(0,0).is_err());
            assert!(proof.mark(u64::MAX,2).is_err());
        }
        assert!(SourceCoverage::new(16*1024*1024).is_err());
    }
    #[test]fn compact_projected_matches_previous_run_plan(){
        for (format,w,h,layers,mips) in [(42,33u32,19u32,2,6),(67,33,19,2,6),(26,2560,1440,1,1)]{
            let d=TypedLayout{width:w,height:h,layers,mips,format,layout:258,flags:0x00300000,alignment:0};
            let p=d.plane().unwrap();let elem=crate::retail_format::xg_format(format).unwrap().bytes;
            for layer in 0..layers{for mip in 0..mips{
                let (off,plan)=d.projected_plan(mip,layer).unwrap();
                let mw=(w>>mip).max(1);let mh=(h>>mip).max(1);
                let mut old=CopyPlan::from_plane_limit(p,d.layout,mip,layer,mw,mh,elem,mw*mh*elem,1048576).unwrap();
                for r in &mut old.runs{r.source-=off;}
                old.source_bytes=plan.source_bytes;
                let input=(0..plan.linear_bytes).map(|i|(i%251) as u8).collect::<Vec<_>>();
                let mut expected=vec![0xa7;plan.source_bytes as usize];let mut actual=expected.clone();
                old.retile(&input,&mut expected).unwrap();plan.retile(&input,&mut actual).unwrap();
                assert_eq!(actual,expected);
                let mut out=vec![0;input.len()];plan.copy(&actual,&mut out).unwrap();assert_eq!(out,input);
                assert!(plan.copy(&actual[..actual.len()-1],&mut out).is_err());
            }}
        }
    }
    #[test]fn alpha_linear_1d_geometry(){
        for width in [1u32,37,128,256,1024]{
            for layers in 1..=3{
                for mips in 1..=3{
                    if width>>(mips-1)==0{continue;}
                    for requested in [0,256,4096,65536]{
                        let d=LinearDesc{dimension:2,width,height:1,layers,mips,format:65,flags:0x300000,requested};
                        let p=d.plan().unwrap();
                        let r=LinearDesc{format:61,..d}.plan().unwrap();
                        assert_eq!((p.bytes,p.alignment,p.pitch,p.rows),(r.bytes,r.alignment,r.pitch,r.rows));
                        assert!(LinearDesc{flags:0x300004,..d}.plan().is_err());
                    }
                }
            }
        }
        // Alpha-only 2D is now independently supported in layout 256.
        for (width,height) in [(128,1),(257,13),(2048,2048)]{
            let d=LinearDesc{dimension:3,width,height,layers:1,mips:1,format:65,flags:0x300000,requested:0};
            let a=d.plan().unwrap();let r=LinearDesc{format:61,..d}.plan().unwrap();
            assert_eq!((a.bytes,a.alignment,a.pitch,a.rows),(r.bytes,r.alignment,r.pitch,r.rows));
            assert_eq!(a.bytes,a.pitch*u64::from(height));assert_eq!(a.alignment,256);
            assert!(LinearDesc{flags:0x300004,..d}.plan().is_err());
            assert!(LinearDesc{layers:2,..d}.plan().is_err());
            assert!(LinearDesc{width:4096,height:4096,..d}.plan().is_err());
        }
    }
    #[test]fn r8_linear_rows_and_padding(){
        let d=ImageDesc::with_format(3,2,1,1,Format::R8).unwrap();
        let p=CopyPlan::build(d,256,0,0).unwrap();
        assert_eq!(p.linear_bytes,6);
        assert_eq!(p.runs,[Run{source:0,dest:0,bytes:3},Run{source:256,dest:3,bytes:3}]);
        let mut tiled=vec![0xa7;p.source_bytes as usize];
        let data=[1,2,3,4,5,6];p.retile(&data,&mut tiled).unwrap();
        assert_eq!(&tiled[..4],&[1,2,3,0xa7]);
        assert_eq!(&tiled[255..260],&[0xa7,4,5,6,0xa7]);
        let mut result=[0;6];p.copy(&tiled,&mut result).unwrap();assert_eq!(result,data);
        assert!(p.retile(&data[..5],&mut tiled).is_err());
    }
    // Metadata admission is intentionally much wider than execution admission.
    // Test the full cross product without allocating GPU or texture buffers.
    #[test]fn general_xg_metadata_cross_product(){
        use crate::retail_format::ALL_FORMATS;
        let mut accepted=0usize;let mut rejected=0usize;
        for f in ALL_FORMATS{
            for layout in [256,257,258,261]{
                for (width,height) in [(1u32,1u32),(9,9),(33,19),(2560,1440),(16384,1),(1,16384)]{
                    for layers in [1,3,6]{
                        for mips in [1,3,6,15]{
                            for flags in [0,4,0x00300000,0x00300004,0x80300004]{
                                for alignment in [0,256,4096]{
                                    let d=TypedLayout{width,height,layers,mips,format:f.typed.dxgi,layout,flags,alignment};
                                    let envelope=matches!(layout,256|257|258)&&alignment==4096;
                                    let expected_alignment=if layout==261||envelope{4096}else{256};
                                    let microtile_bytes=if matches!(layout,257|258)&&mips<=32-width.max(height).leading_zeros(){
                                        let (tw,th)=match f.typed.bytes{1=>(16u32,16u32),2=>(16,8),4=>(8,8),8=>(8,4),16=>(4,4),_=>unreachable!()};
                                        (0..mips).map(|m|u64::from(width.div_ceil((1<<m)*tw))*u64::from(height.div_ceil((1<<m)*th))*256*u64::from(layers)).sum::<u64>()
                                    }else{0};
                                    let linear_bytes=if layout==256&&mips<=32-width.max(height).leading_zeros(){
                                        (0..mips).map(|m|{
                                            let pitch=(width.div_ceil(1<<m)*f.typed.bytes).next_multiple_of(256);
                                            u64::from(pitch)*u64::from(height.div_ceil(1<<m))*u64::from(layers)
                                        }).sum::<u64>()
                                    }else{0};
                                    let backing_bytes=if layout==256{linear_bytes}else{microtile_bytes};
                                    let valid=f.xg&&mips<=32-width.max(height).leading_zeros()&&
                                        (alignment==0||alignment==expected_alignment)&&(!envelope||backing_bytes<=65536)&&
                                        (if layout==261{matches!(flags,0|0x00300000)}
                                        else{flags&!0x00300004==0&&(flags&4==0||f.xg_storage)});
                                    let got=d.requirements();
                                    if !valid{assert!(got.is_err(),"{d:?}");rejected+=1;continue;}
                                    let (bytes,align)=got.unwrap_or_else(|e|panic!("{d:?}: {e}"));
                                    assert_eq!(align,expected_alignment);
                                    let minimum=(0..mips).map(|m|u64::from((width>>m).max(1))*u64::from((height>>m).max(1))*u64::from(f.typed.bytes)*u64::from(layers)).sum::<u64>();
                                    assert!(bytes>=minimum&&bytes%align==0,"{d:?}");
                                    if matches!(layout,256|257|258){
                                        // Independent pitch/tile geometry oracle.
                                        let expected=if envelope{backing_bytes.next_multiple_of(4096)}else{backing_bytes};
                                        assert_eq!(bytes,expected,"{d:?}");
                                    }
                                    accepted+=1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(accepted+rejected,44*4*6*3*4*5*3);
        assert!(accepted>10000&&rejected>10000);
        println!("G02 XG_METADATA_MATRIX PASS accepted={accepted} rejected={rejected} total={}",accepted+rejected);
    }
    #[test]fn packed_hdr_six_mip_backing(){
        let d=TypedLayout{width:2560,height:1440,layers:1,mips:6,format:26,layout:258,flags:0x00300004,alignment:0};
        assert_eq!(d.requirements().unwrap(),(19665920,256));
        let p=d.plane().unwrap();
        let mut offset=0;
        for m in (0..6).rev(){
            let size=u64::from((2560u32>>m).div_ceil(8))*u64::from((1440u32>>m).div_ceil(8))*256;
            assert_eq!(p.mip_range_in_slice(0,m).unwrap(),offset..offset+size);
            offset+=size;
        }
        assert_eq!(offset,19665920);
    }
    #[test]fn aligned_reservation_preserves_projection_matrix(){
        let mut cases=0;
        for f in crate::retail_format::ALL_FORMATS.into_iter().filter(|f|f.xg){
            for layout in [256,257,258]{
                for flags in [0x00300000,0x00300004]{
                    if flags&4!=0&&!f.xg_storage{continue;}
                    for (width,height,layers,mips) in [(17,9,1,4),(33,19,2,5),(160,90,1,5),(160,90,1,1)]{
                        let base=TypedLayout{width,height,layers,mips,format:f.typed.dxgi,layout,flags,alignment:0};
                        let aligned=TypedLayout{alignment:4096,..base};
                        let (bytes,alignment)=base.requirements().unwrap();
                        assert_eq!(alignment,256);
                        if bytes>65536{assert!(aligned.requirements().is_err());continue;}
                        let (reserved,a)=aligned.requirements().unwrap();
                        assert_eq!((reserved,a),(bytes.next_multiple_of(4096),4096));
                        for layer in 0..layers{for mip in 0..mips{
                            assert_eq!(base.projected_span(mip,layer).unwrap(),aligned.projected_span(mip,layer).unwrap());
                            let (off,plan)=aligned.projected_plan(mip,layer).unwrap();
                            assert!(off+u64::from(plan.source_bytes)<=bytes);
                            let mut backing=vec![0xa7;reserved as usize];
                            let input=vec![0x51;plan.linear_bytes as usize];
                            plan.retile(&input,&mut backing[off as usize..off as usize+plan.source_bytes as usize]).unwrap();
                            assert!(backing[bytes as usize..].iter().all(|&b|b==0xa7));
                        }}
                        cases+=1;
                    }
                }
            }
        }
        let exact=TypedLayout{width:160,height:90,layers:1,mips:5,format:54,layout:258,flags:0x00300004,alignment:4096};
        assert_eq!(exact.requirements().unwrap(),(45056,4096));
        assert!(TypedLayout{width:1024,..exact}.requirements().is_err());
        assert_eq!(TypedLayout{mips:1,..exact}.requirements().unwrap(),(32768,4096));
        assert!(TypedLayout{alignment:8192,..exact}.requirements().is_err());
        let linear=TypedLayout{width:128,height:72,layers:1,mips:7,format:41,layout:256,flags:0x00300000,alignment:4096};
        let (reserved,align)=linear.requirements().unwrap();
        assert_eq!(align,4096);
        let (payload,_)=TypedLayout{alignment:0,..linear}.requirements().unwrap();
        assert_eq!(reserved,payload.next_multiple_of(4096));
        assert!(payload<=65536);
        for m in 0..7{
            assert_eq!(linear.projected_span(m,0).unwrap(),TypedLayout{alignment:0,..linear}.projected_span(m,0).unwrap());
        }
        assert!(cases>100);
        println!("P0 XG_RESERVATION_MATRIX PASS cases={cases}");
    }
    #[test]fn single_mip_projection_matrix(){
        let mut cases=0;
        for f in crate::retail_format::ALL_FORMATS.into_iter().filter(|f|f.xg){
            for flags in [0x00300000,0x00300004]{
                if flags&4!=0&&!f.xg_storage{continue;}
                let desc=TypedLayout{width:160,height:90,layers:2,mips:1,format:f.typed.dxgi,layout:258,flags,alignment:0};
                let p=desc.plane().unwrap();let (bytes,alignment)=desc.requirements().unwrap();
                assert_eq!(alignment,256);
                if f.typed.dxgi==16{assert_eq!(bytes,2*117760);}
                let mut expected=vec![0xa7;bytes as usize];let mut actual=expected.clone();
                for layer in 0..desc.layers{
                    let (off,plan)=desc.projected_plan(0,layer).unwrap();
                    let n=f.typed.bytes as usize;
                    let data:Vec<u8>=(0..plan.linear_bytes).map(|i|((i*13+layer*7)%127) as u8).collect();
                    for y in 0..desc.height{for x in 0..desc.width{
                        let at=p.element_offset_in_slice(layer,0,u64::from(x),y).unwrap() as usize;
                        let pos=(y*desc.width+x) as usize*n;
                        expected[at..at+n].copy_from_slice(&data[pos..pos+n]);
                    }}
                    let span=&mut actual[off as usize..off as usize+plan.source_bytes as usize];
                    plan.retile(&data,span).unwrap();
                    let mut read=vec![0;data.len()];plan.copy(span,&mut read).unwrap();assert_eq!(read,data);
                }
                assert_eq!(actual,expected);
                assert!(desc.projected_plan(1,0).is_err());
                assert!(desc.projected_plan(0,2).is_err());cases+=1;
            }
        }
        assert!(cases>60);
    }
    #[test]fn general_typed_layout_roundtrip_matrix(){
        for f in crate::retail_format::ALL_FORMATS.into_iter().filter(|f|f.xg).map(|f|f.typed) {
            for layout in [256,257,258,261]{
                // Exercise odd extents, mip chains and multiple slices.
                let d=TypedLayout{width:33,height:19,layers:3,mips:3,format:f.dxgi,layout,flags:0,alignment:0};
                let p=d.plane().unwrap();let (bytes,alignment)=d.requirements().unwrap();
                assert_eq!(alignment,if layout==261{4096}else{256});
                assert_eq!(bytes,p.size);
                let mut tiled=vec![0xa7;bytes as usize];
                let mut expected=tiled.clone();
                let mut inputs=Vec::new();
                for layer in 0..3{for mip in 0..3{
                    let plan=d.subresource_plan(mip,layer).unwrap();
                    let w=(33u32>>mip).max(1);let h=(19u32>>mip).max(1);
                    let input:Vec<u8>=(0..plan.linear_bytes).map(|i|((i*37+layer*11+mip*19)%251) as u8).collect();
                    // Cross-check the accelerated run table against each
                    // independently addressed element, preserving padding.
                    for y in 0..h{for x in 0..w{
                        let off=p.element_offset_in_slice(layer,mip,u64::from(x),y).unwrap() as usize;
                        let n=f.bytes as usize;let at=((y*w+x)*f.bytes) as usize;
                        expected[off..off+n].copy_from_slice(&input[at..at+n]);
                    }}
                    plan.retile(&input,&mut tiled).unwrap();
                    inputs.push((plan,input));
                }}
                assert_eq!(tiled,expected);
                for (plan,input) in inputs{
                    let mut decoded=vec![0;input.len()];plan.copy(&tiled,&mut decoded).unwrap();assert_eq!(decoded,input);
                }
            }
        }
        let d=TypedLayout{width:1280,height:720,layers:1,mips:1,format:42,layout:258,flags:0x00300004,alignment:0};
        assert_eq!(d.requirements().unwrap(),(3686400,256));
        let plan=d.subresource_plan(0,0).unwrap();
        assert_eq!(plan.linear_bytes,3686400);assert!(plan.runs.len()<=MAX_TOTAL_RUNS);
        assert!(TypedLayout{mips:32,..d}.requirements().is_err());
        assert!(TypedLayout{flags:0x80000000,..d}.requirements().is_err());
        assert!(TypedLayout{layout:0,..d}.requirements().is_err());
    }
    #[test]fn retail_microtile_transfer_contract(){
        for (w,h) in [(9,9),(1280,720)]{
            let plan=CopyPlan::microtile(w,h).unwrap();
            assert!(plan.runs.len()<=MAX_TOTAL_RUNS);
            let mut original=vec![0xa7;plan.source_bytes as usize];
            let mut expected=original.clone();
            let linear:Vec<u8>=(0..plan.linear_bytes).map(|i|(i.wrapping_mul(37)%251) as u8).collect();
            // Independent swizzle-2 address check, including the tile boundary.
            for y in 0..h{for x in 0..w{
                let base=((y/8)*w.div_ceil(8)+x/8)*256;
                let within=((x&3)<<2)|((x&4)<<4)|((y&3)<<4)|((y&4)<<5);
                let a=(base+within) as usize;let b=((y*w+x)*4) as usize;
                expected[a..a+4].copy_from_slice(&linear[b..b+4]);
            }}
            plan.retile(&linear,&mut original).unwrap();assert_eq!(original,expected);
            let mut decoded=vec![0;linear.len()];plan.copy(&original,&mut decoded).unwrap();assert_eq!(decoded,linear);
        }
        assert!(CopyPlan::microtile(4096,4096).is_err());
    }
    #[test]fn retail_microtile_metadata_contract(){
        for (w,h,size) in [(1,1,256),(8,8,256),(9,9,1024),(1280,720,3686400)]{
            for a in [0,256]{
                assert_eq!(retail_requirements(w,h,42,258,0x00300004,a).unwrap(),(size,256));
            }
        }
        for (w,h,f,l,flags,a) in [(0,720,42,258,0x00300004,0),(1280,0,42,258,0x00300004,0),
            (16385,720,42,258,0x00300004,0),(1280,720,67,258,0x00300004,0),
            (1280,720,42,257,0x00300004,0),(1280,720,61,258,0x00300000,0),
            (1280,720,42,258,0x00300005,0),(1280,720,42,258,0x00300004,4096)]{
            assert!(retail_requirements(w,h,f,l,flags,a).is_err());
        }
        for f in crate::retail_format::FORMATS.into_iter().filter(|f|f.bytes==4){
            assert_eq!(retail_requirements(1280,720,f.dxgi,258,0x00300000,0).unwrap(),(3686400,256));
            assert_eq!(retail_requirements(9,9,f.dxgi,258,0x00300004,0).is_ok(),!matches!(f.dxgi,29|67));
            let p=CopyPlan::typed_microtile(9,9,f.dxgi,0x00300000).unwrap();
            assert_eq!((p.source_bytes,p.linear_bytes),(1024,324));
        }
        assert!(CopyPlan::retail(1280,720,42).is_err());
    }
    #[test]fn retail_r8_admission_contract(){
        for a in [0,4096]{assert_eq!(retail_requirements(256,128,61,261,0x00300000,a).unwrap(),(32768,4096));}
        for (f,l,a) in [(0,261,0),(0x00300004,261,0),(0x00300000,256,0),(0x00300000,261,65536)]{
            assert!(retail_requirements(256,128,61,l,f,a).is_err());
        }
    }
    #[test]fn retail_typed_single_tile_matrix(){
        for f in crate::retail_format::FORMATS {
            for (w,h) in [(1,1),(3,2)] {
                for a in [0,4096]{assert_eq!(retail_requirements(w,h,f.dxgi,261,0x00300000,a).unwrap(),(4096,4096));}
                let plan=CopyPlan::retail(w,h,f.dxgi).unwrap();
                assert_eq!((plan.source_bytes,plan.linear_bytes),(4096,w*h*f.bytes));
                let input:Vec<u8>=(0..plan.linear_bytes).map(|i|(i%251) as u8).collect();
                let mut tile=vec![0xa7;4096];let mut touched=vec![false;4096];
                plan.retile(&input,&mut tile).unwrap();
                for run in &plan.runs{touched[run.source as usize..(run.source+run.bytes) as usize].fill(true);}
                assert_eq!(touched.iter().filter(|v|**v).count(),input.len());
                assert!(tile.iter().zip(touched).all(|(&b,t)|t||b==0xa7));
                let mut output=vec![0;input.len()];plan.copy(&tile,&mut output).unwrap();assert_eq!(input,output);
            }
        }
        assert!(CopyPlan::retail(65,1,30).is_err());assert!(CopyPlan::retail(1,1,27).is_err());
    }
    #[test]fn retail_array_single_tile_matrix(){
        for f in crate::retail_format::FORMATS{
            let p=CopyPlan::retail_array(1,1,6,f.dxgi).unwrap();assert_eq!(p.source_bytes,24576);
            let input:Vec<u8>=(0..p.linear_bytes).map(|i|(i%251) as u8).collect();let mut tile=vec![0xa7;24576];
            p.retile(&input,&mut tile).unwrap();for i in 0..6{let n=f.bytes as usize;assert_eq!(&tile[i*4096..i*4096+n],&input[i*n..(i+1)*n]);assert!(tile[i*4096+n..(i+1)*4096].iter().all(|v|*v==0xa7));}
            let mut out=vec![0;input.len()];p.copy(&tile,&mut out).unwrap();assert_eq!(out,input);
        }
        assert!(CopyPlan::retail_array(1,1,0,28).is_err());assert!(CopyPlan::retail_array(1,1,65,28).is_err());
    }
    #[test]fn retail_volume_single_tile_matrix(){
        for f in crate::retail_format::FORMATS{
            for (w,h,d) in [(1,1,1),(3,2,2)]{
                for a in [0,4096]{assert_eq!(retail_volume_requirements(w,h,d,f.dxgi,261,0x00300000,a).unwrap(),(4096,4096));}
                let plan=CopyPlan::retail_volume(w,h,d,f.dxgi).unwrap();
                assert_eq!(plan.linear_bytes,w*h*d*f.bytes);
                let input:Vec<u8>=(0..plan.linear_bytes).map(|i|(i%251) as u8).collect();
                let mut tile=vec![0xa7;4096];let mut mask=[false;4096];
                plan.retile(&input,&mut tile).unwrap();
                for r in &plan.runs{mask[r.source as usize..(r.source+r.bytes) as usize].fill(true);}
                assert_eq!(mask.iter().filter(|v|**v).count(),input.len());
                assert!(tile.iter().zip(mask).all(|(&b,t)|t||b==0xa7));
                let mut output=vec![0;input.len()];plan.copy(&tile,&mut output).unwrap();assert_eq!(input,output);
            }
        }
        let p=CopyPlan::retail_volume(1,1,2,28).unwrap();
        assert_eq!(p.runs,[Run{source:0,dest:0,bytes:4},Run{source:16,dest:4,bytes:4}]);
        assert!(CopyPlan::retail_volume(1,1,0,28).is_err());
        assert!(CopyPlan::retail_volume(9,1,1,28).is_err());
        assert!(retail_volume_requirements(1,1,1,28,261,0x00300000,65536).is_err());
    }
    #[test]fn retail_rgba_partial_tile(){
        for a in [0,4096]{assert_eq!(retail_requirements(1,1,28,261,0x00300000,a).unwrap(),(4096,4096));}
        for (w,h,f,l,flags,a) in [(65,1,28,261,0x00300000,0),(1,1,27,261,0x00300000,0),
            (1,1,28,0,0x00300000,0),(1,1,28,261,0x00300000,65536),(1,1,28,261,0,0)]{
            assert!(retail_requirements(w,h,f,l,flags,a).is_err());
        }
        let d=ImageDesc::new(1,1,1,1).unwrap();
        let plan=CopyPlan::build(d,261,0,0).unwrap();
        assert_eq!((plan.source_bytes,plan.linear_bytes),(4096,4));
        assert_eq!(plan.runs,[Run{source:0,dest:0,bytes:4}]);
        let mut tile=vec![0xa7;4096];let pixel=[0x12,0x34,0x56,0x78];
        plan.retile(&pixel,&mut tile).unwrap();assert_eq!(&tile[..4],&pixel);
        assert!(tile[4..].iter().all(|&b|b==0xa7));
        let mut result=[0;4];plan.copy(&tile,&mut result).unwrap();assert_eq!(result,pixel);
    }
    #[test]fn retail_r8_tiled_extent_and_roundtrip(){
        let d=ImageDesc::with_format(256,128,1,1,Format::R8).unwrap();
        let p=CopyPlan::build(d,261,0,0).unwrap();
        assert_eq!(p.linear_bytes,32768);
        assert_eq!(p.source_bytes,32768);
        assert_eq!(backing_requirements(d,261,0).unwrap(),(32768,4096));
        assert_eq!(backing_requirements(d,261,4096).unwrap(),(32768,4096));
        assert!(backing_requirements(d,261,65536).is_err());
        assert!(backing_requirements(d,261,3).is_err());
        let data:Vec<u8>=(0..p.linear_bytes).map(|i|((i*13+i/256*7)&255) as u8).collect();
        let mut tiled=vec![0xa7;p.source_bytes as usize];
        let mut touched=vec![false;tiled.len()];
        p.retile(&data,&mut tiled).unwrap();
        for r in &p.runs{
            let s=r.source as usize;let n=r.bytes as usize;
            assert!(touched[s..s+n].iter().all(|v|!*v));touched[s..s+n].fill(true);
        }
        assert_eq!(touched.iter().filter(|v|**v).count(),32768);
        assert!(tiled.iter().zip(touched).all(|(&b,t)|t||b==0xa7));
        let mut result=vec![0;p.linear_bytes as usize];p.copy(&tiled,&mut result).unwrap();assert_eq!(result,data);
        assert!(CopyPlan::build(d,999,0,0).is_err());
    }
    #[test]fn known_linear_rows(){
        let d=ImageDesc::with_format(3,2,1,1,Format::Bgra8).unwrap();
        let p=CopyPlan::build(d,256,0,0).unwrap();
        assert_eq!(p.source_bytes,512);assert_eq!(p.linear_bytes,24);
        assert_eq!(p.runs,[Run{source:0,dest:0,bytes:12},Run{source:256,dest:12,bytes:12}]);
    }
    #[test]fn known_4k_layer_and_bc_tail(){
        let d=ImageDesc::new(7,5,1,2).unwrap();
        let p=CopyPlan::build(d,261,0,1).unwrap();
        assert_eq!(p.source_bytes,8192);
        // Independent expected byte addresses for a small window of a
        // 32x32 RGBA8 tile, slice 1. No call to the upstream address API.
        let mut source=vec![0;8192];
        for (i,w) in source.chunks_exact_mut(4).enumerate(){w.copy_from_slice(&(i as u32).to_le_bytes());}
        let mut dest=vec![0;140];p.copy(&source,&mut dest).unwrap();
        let xs=[0,4,8,12,128,132,136];let ys=[0,16,32,48,64];
        let expected:Vec<u8>=ys.into_iter().flat_map(|y|xs.into_iter().flat_map(move|x|((4096u32+x+y)/4).to_le_bytes())).collect();
        assert_eq!(dest,expected);
        let bc=ImageDesc::with_format(7,5,2,1,Format::Bc1).unwrap();
        let p=CopyPlan::build(bc,261,1,0).unwrap();
        assert_eq!(p.source_bytes,4096);assert_eq!(p.runs,[Run{source:1536,dest:0,bytes:8}]);
        assert!(CopyPlan::build(bc,999,1,0).is_err());assert!(CopyPlan::build(bc,261,1,1).is_err());
    }
}
