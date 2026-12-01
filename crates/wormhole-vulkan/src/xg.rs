// SPDX-License-Identifier: GPL-3.0-only
//! Checked adapter to the pinned TuxBox XG address tables. No new swizzle math.
//! Bounded transfer runs; no GPU/CPU mapping assumptions about the guest.
use crate::{Result,runtime::BUDGET,texture::{ImageDesc,Format}};
use tuxbox_xg_layout::{Desc,Plane};
pub const MAX_TOTAL_RUNS:usize=262144;
const MAX_RUNS:usize=65536;
pub fn plane(desc:ImageDesc,layout:u32)->Result<Plane>{
    if !matches!(layout,256|261){return Err("unsupported XG layout".into());}
    let format=match desc.format{Format::Rgba8=>28,Format::Bgra8=>87,Format::Bc1=>71,Format::Bc3=>77,Format::Depth32=>return Err("XG depth layout unsupported".into())};
    let d=Desc{dimension:3,alignment:0,width:desc.width as u64,height:desc.height,
        slices:desc.layers as u16,mips:desc.mips as u16,format,samples:1,quality:0,layout,flags:0};
    let p=Plane::compute(&d).map_err(|e|format!("XG plane unsupported HRESULT={e:#x}"))?;
    if p.size==0 || p.size>BUDGET || p.element_bytes()!=desc.format.block().1 ||
        p.array_size()!=desc.layers || p.mip_count()!=desc.mips{return Err("XG plane size or geometry mismatch".into());}
    Ok(p)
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
        let row=cols as u64*elem as u64;
        let linear_bytes=desc.bytes(mip)?;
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
            if runs.len()>=MAX_RUNS{return Err("XG per-mip run budget exceeded".into());}
            runs.push(Run{source,dest,bytes});Ok(())
        })?;
        if end!=linear_bytes as u64{return Err("XG destination coverage mismatch".into());}
        let mut intervals:Vec<_>=runs.iter().map(|r|(r.source,r.source+r.bytes)).collect();
        intervals.sort_unstable();
        if intervals.windows(2).any(|w|w[0].1>w[1].0){return Err("XG source runs overlap".into());}
        Ok(Self{layout,source_bytes:p.size as u32,linear_bytes,runs})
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
