// SPDX-License-Identifier: GPL-3.0-only
//! V04/V06: bounded, versioned synthetic wire decoder and backend contract.
//! No host pointer, Xbox COM object, or D3D12 dependency is exposed.
use crate::{memory::{AddressSpace,Span},shader::{self,ScalarAdd},Result};
use std::collections::BTreeMap;
use crate::texture::{Format,ImageDesc,Subresource,State,Tracker};
pub const MAGIC:u32=0x57484f4c;
pub const VERSION:u32=1;
pub const BUDGET:u64=16*1024*1024;
const MAX_RECORDS:usize=256;
#[derive(Clone,Copy,Debug)]
pub enum Command {
    Fill { dst:Span, value:u32 },
    Copy { src:Span, dst:Span },
    Dispatch { dst:Span, shader:ScalarAdd },
    Draw { dst:Span, width:u32, height:u32, rgba:u32 },
    Raster { dst:Span, width:u32, height:u32 },
    ImageTransition { sub:Subresource, before:State, after:State },
    ImageUpload { sub:Subresource, src:Span, pitch:u32 },
    ImageDraw { sub:Subresource, rgba:u32, left:bool },
    ImageStateDraw { sub:Subresource, rgba:u32, rect:crate::texture::DrawRect, state:u32 },
    ImageTranslatedDraw { sub:Subresource, rgba:u32, rect:crate::texture::DrawRect, smooth:bool },
    ImageVertexDraw { sub:Subresource, vertices:Span, rgba:u32 },
    ImageBindlessDraw { src:Subresource, dst:Subresource, mode:u32 },
    ImageMeshDraw { sub:Subresource, rgba:u32, rect:crate::texture::DrawRect },
    ImageDepthDraw { color:Subresource, depth:Subresource, rgba:u32, z:u32, rect:crate::texture::DrawRect, state:u32 },
    ImageMsaaResolve { sub:Subresource, background:u32, foreground:u32, rect:crate::texture::DrawRect, mask:u32 },
    ImageRead { sub:Subresource, dst:Span, pitch:u32 },
    ImageCopy { src:Subresource, dst:Subresource },
    ImageSample { src:Subresource, dst:Subresource },
    Detile { src:Span, dst:Span, sub:Subresource },
    AddressAdd { src:Span, dst:Span, delta:u32 },
    Upload { dst:Span, seed:u32 },
    Barrier { span:Span },
    Translated { dst:Span, wave:u32 },
}
pub struct Plan { memory:AddressSpace, commands:Vec<Command>, reads:Vec<Span>, submissions:Vec<(usize,bool)>, images:BTreeMap<u32,ImageDesc>, image_bytes:u64, xg:BTreeMap<Subresource,crate::xg::CopyPlan> }
impl Plan {
    pub fn memory(&self)->&AddressSpace { &self.memory }
    pub fn images(&self)->&BTreeMap<u32,ImageDesc>{&self.images}
    pub fn xg(&self)->&BTreeMap<Subresource,crate::xg::CopyPlan>{&self.xg}
    pub fn logical_bytes(&self)->u64{self.memory.resident_bytes()+self.image_bytes}
    pub fn commands(&self)->&[Command] { &self.commands }
    pub fn reads(&self)->&[Span] { &self.reads }
    /// End-command index and host-wait requirement, in submission order.
    pub fn submissions(&self)->&[(usize,bool)] { &self.submissions }
}
#[derive(Debug)]
pub struct Receipt {
    pub outputs:Vec<Vec<u8>>,
    pub elapsed_ns:u128,
    pub logical_resident_bytes:u64,
    pub physical_allocation_bytes:Option<u64>,
    pub commands:usize,
    pub pipeline_builds:usize,
}
pub trait Backend { fn execute(&mut self, plan:&Plan)->Result<Receipt>; }

pub fn encode(records:&[[u32;8]])->Vec<u8> {
    let mut words=vec![MAGIC,VERSION,records.len() as u32];
    for record in records { words.extend_from_slice(record); }
    shader::bytes(&words)
}
pub fn decode(bytes:&[u8])->Result<Plan> {
    if bytes.len()<12 || bytes.len()>12+MAX_RECORDS*32 || bytes.len()%4!=0 { return Err("invalid wire size".into()); }
    let w:Vec<u32>=bytes.chunks_exact(4).map(|x|u32::from_le_bytes(x.try_into().unwrap())).collect();
    if w[0]!=MAGIC || w[1]!=VERSION || w[2] as usize != (w.len()-3)/8 || (w.len()-3)%8!=0 {
        return Err("invalid wire header".into());
    }
    let mut memory=AddressSpace::new(BUDGET);
    let mut handles=BTreeMap::<u32,u64>::new();
    let mut commands=Vec::new();
    let mut reads=Vec::new();
    let mut submissions:Vec<(usize,bool)>=Vec::new();
    let mut frozen=false;
    let mut images=Tracker::default();
    let mut layouts=BTreeMap::<u32,u32>::new();
    let mut xg=BTreeMap::<Subresource,crate::xg::CopyPlan>::new();
    let mut xg_runs=0usize;
    let mut read_bytes=0u64;
    let mut upload_bytes=0u64;
    let address=|handles:&BTreeMap<u32,u64>,h:u32,o:u32|->Result<u64>{
        handles.get(&h).ok_or_else(||"unknown handle".to_string())?.checked_add(o as u64).ok_or("address overflow".into())
    };
    // Guard against offset accidentally reaching another mapping.
    let mut sizes=BTreeMap::<u32,u32>::new();
    for r in w[3..].chunks_exact(8) {
        let (op,a,b,c,d,e,f,g)=(r[0],r[1],r[2],r[3],r[4],r[5],r[6],r[7]);
        let span=|h:u32,o:u32,n:u32|->Result<Span>{
            if n==0 || o%4!=0 || n%4!=0 || o.checked_add(n).ok_or("offset overflow")?>*sizes.get(&h).ok_or("unknown handle")? {
                return Err("unaligned or out-of-range span".into());
            }
            memory.resolve(address(&handles,h,o)?,n as u64)
        };
        match op {
            1 if !frozen && c==0 && d==0 && e==0 && f==0 && g==0 => {
                if a==0 || handles.contains_key(&a) || b%4!=0 { return Err("invalid allocation handle/size".into()); }
                handles.insert(a,memory.allocate(b as u64)?); sizes.insert(a,b);
            }
            2 if !frozen && e==0 && f==0 && g==0 => {
                if a==0 || handles.contains_key(&a) { return Err("invalid alias handle".into()); }
                let s=span(b,c,d)?;
                if s.offset%4!=0 { return Err("unaligned alias".into()); }
                handles.insert(a,memory.alias(address(&handles,b,c)?,d as u64)?); sizes.insert(a,d);
            }
            3 if !frozen && b<=1 && c==0 && d==0 && e==0 && f==0 && g==0 => {
                memory.set_resident(address(&handles,a,0)?,b==1)?;
            }
            4 if !frozen && b==0 && c==0 && d==0 && e==0 && f==0 && g==0 => {
                memory.unmap(address(&handles,a,0)?)?; handles.remove(&a); sizes.remove(&a);
            }
            5 if !frozen => {
                let desc=ImageDesc::with_format(b,c,d,e,Format::parse(f)?)?;
                if g!=0{crate::xg::plane(desc,g)?;layouts.insert(a,g);}
                images.create(a,desc)?;
            }
            10 if reads.is_empty() && e==0 && f==0 && g==0 => {
                frozen=true; commands.push(Command::Fill{dst:span(a,b,c)?,value:d});
            }
            11 if reads.is_empty() && f==0 && g==0 => {
                frozen=true; let src=span(a,b,e)?; let dst=span(c,d,e)?;
                if src.backing==dst.backing && src.offset<dst.offset+dst.size && dst.offset<src.offset+src.size {
                    return Err("overlapping buffer copy".into());
                }
                commands.push(Command::Copy{src,dst});
            }
            12 if reads.is_empty() && f==0 && g==0 => {
                frozen=true;
                if c/4>65535 { return Err("dispatch exceeds portable group count".into()); }
                commands.push(Command::Dispatch{dst:span(a,b,c)?,shader:ScalarAdd::decode(&[d,e])?});
            }
            13 if reads.is_empty() && f==0 && g==0 => {
                frozen=true;
                if c==0 || d==0 || c>2048 || d>2048 { return Err("invalid draw dimensions".into()); }
                commands.push(Command::Draw{dst:span(a,b,c*d*4)?,width:c,height:d,rgba:e});
            }
            14 if reads.is_empty() && g==0 => {
                frozen=true;
                if e/4>65535 {return Err("address dispatch exceeds portable group count".into());}
                let src=span(a,b,e)?;let dst=span(c,d,e)?;
                if src.backing==dst.backing && src.offset<dst.offset+dst.size && dst.offset<src.offset+src.size {
                    return Err("overlapping address dispatch".into());
                }
                commands.push(Command::AddressAdd{src,dst,delta:f});
            }
            15 if reads.is_empty() && e==0 && f==0 && g==0 => {
                frozen=true;
                upload_bytes+=c as u64;
                if upload_bytes>BUDGET {return Err("upload budget exceeded".into());}
                commands.push(Command::Upload{dst:span(a,b,c)?,seed:d});
            }
            16 if reads.is_empty() && d==0 && e==0 && f==0 && g==0 => {
                frozen=true;commands.push(Command::Barrier{span:span(a,b,c)?});
            }
            17 if reads.is_empty() && a==0 && b==0 && c==0 && d==0 && e==0 && f==0 && g==0 => {
                if commands.len()==submissions.last().map_or(0,|x|x.0){return Err("empty submission boundary".into());}
                submissions.push((commands.len(),false));
            }
            18 if reads.is_empty() && a==0 && b==0 && c==0 && d==0 && e==0 && f==0 && g==0 => {
                let last=submissions.last_mut().ok_or("host wait without submission")?;
                if last.0!=commands.len(){return Err("host wait must follow submission boundary".into());}
                last.1=true;
            }
            19 if reads.is_empty() && matches!(c,32|64) && d==0 && e==0 && f==0 && g==0 => {
                frozen=true;commands.push(Command::Translated{dst:span(a,b,c*4)?,wave:c});
            }
            20 if d==0 && e==0 && f==0 && g==0 => {
                frozen=true; read_bytes+=c as u64;
                if read_bytes>BUDGET { return Err("readback budget exceeded".into()); }
                reads.push(span(a,b,c)?);
            }
            21 if reads.is_empty() && e==0 && f==0 && g==0 => {
                frozen=true;
                if c<2 || c%2!=0 || d==0 || c>2048 || d>2048{return Err("invalid raster fixture extent".into());}
                commands.push(Command::Raster{dst:span(a,b,c*d*4)?,width:c,height:d});
            }
            22 if reads.is_empty() && f==0 && g==0=>{
                frozen=true;
                let sub=Subresource{id:a,mip:b,layer:c};let before=State::parse(d)?;let after=State::parse(e)?;
                images.transition(sub,before,after)?;
                commands.push(Command::ImageTransition{sub,before,after});
            },
            23 if reads.is_empty() && g==0=>{
                frozen=true;
                let sub=Subresource{id:a,mip:b,layer:c};
                let (_,pitch,size)=images.desc(sub)?.transfer(sub.mip,f)?;
                let src=span(d,e,size)?;
                if src.offset%images.desc(sub)?.format.block().1 as u64!=0{return Err("image block offset alignment".into());}
                images.write(sub,State::TransferDst)?;
                commands.push(Command::ImageUpload{sub,src,pitch});
            },
            24 if reads.is_empty() && e<=1 && f==0 && g==0=>{
                frozen=true;
                let sub=Subresource{id:a,mip:b,layer:c};
                images.read(sub,State::Color)?;
                if e==1 && images.desc(sub)?.extent(sub.mip)?.0<2{return Err("left draw requires width >= 2".into());}
                commands.push(Command::ImageDraw{sub,rgba:d,left:e==1});
            },
            25 if reads.is_empty() && g==0=>{
                frozen=true;
                let sub=Subresource{id:a,mip:b,layer:c};
                images.read(sub,State::TransferSrc)?;
                let (_,pitch,size)=images.desc(sub)?.transfer(sub.mip,f)?;
                let dst=span(d,e,size)?;
                if dst.offset%images.desc(sub)?.format.block().1 as u64!=0{return Err("image block offset alignment".into());}
                commands.push(Command::ImageRead{sub,dst,pitch});
            },
            26 if reads.is_empty() && g==0=>{
                frozen=true;
                let src=Subresource{id:a,mip:b,layer:c};let dst=Subresource{id:d,mip:e,layer:f};
                images.read(src,State::TransferSrc)?;
                if src==dst || images.desc(src)?.extent(src.mip)?!=images.desc(dst)?.extent(dst.mip)?{
                    return Err("image copy extent or identity mismatch".into());
                }
                if images.desc(src)?.format!=images.desc(dst)?.format{return Err("image copy format mismatch".into());}
                images.write(dst,State::TransferDst)?;
                commands.push(Command::ImageCopy{src,dst});
            },
            27 if reads.is_empty() && g==0=>{
                frozen=true;
                let src=Subresource{id:a,mip:b,layer:c};let dst=Subresource{id:d,mip:e,layer:f};
                if src==dst{return Err("image sampling feedback loop".into());}
                images.read(src,State::Sampled)?;images.read(dst,State::Color)?;
                let (sw,sh)=images.desc(src)?.extent(src.mip)?;
                let (dw,dh)=images.desc(dst)?.extent(dst.mip)?;
                if !matches!(dw/sw,1|2) || !matches!(dh/sh,1|2) || dw%sw!=0 || dh%sh!=0{
                    return Err("unsupported image sampling scale".into());
                }
                commands.push(Command::ImageSample{src,dst});
            },
            28 if reads.is_empty() && f==0 && g==0=>{
                frozen=true;
                let sub=Subresource{id:a,mip:b,layer:c};
                let desc=images.desc(sub)?;
                let layout=*layouts.get(&a).ok_or("image has no XG layout")?;
                if !xg.contains_key(&sub){xg.insert(sub,crate::xg::CopyPlan::build(desc,layout,b,c)?);}
                let plan=&xg[&sub];
                xg_runs=xg_runs.checked_add(plan.runs.len()).ok_or("XG run count overflow")?;
                if xg_runs>crate::xg::MAX_TOTAL_RUNS{return Err("XG total run budget exceeded".into());}
                let src=span(d,0,plan.source_bytes)?;let dst=span(e,0,plan.linear_bytes)?;
                if src.backing==dst.backing && src.offset<dst.offset+dst.size && dst.offset<src.offset+src.size{
                    return Err("overlapping XG detile ranges".into());
                }
                commands.push(Command::Detile{src,dst,sub});
            },
            29 if reads.is_empty()=>{
                frozen=true;
                let sub=Subresource{id:a,mip:b,layer:c};
                images.read(sub,State::Color)?;
                let (w,h)=images.desc(sub)?.extent(sub.mip)?;
                let rect=crate::texture::DrawRect::parse(e,f,w,h)?;
                crate::texture::validate_draw_state(g)?;
                commands.push(Command::ImageStateDraw{sub,rgba:d,rect,state:g});
            },
            30 if reads.is_empty() && g<=1=>{
                frozen=true;
                let sub=Subresource{id:a,mip:b,layer:c};images.read(sub,State::Color)?;
                let (w,h)=images.desc(sub)?.extent(sub.mip)?;
                let rect=crate::texture::DrawRect::parse(e,f,w,h)?;
                // Exact finite bit patterns for both strict and software profiles.
                if d.to_le_bytes().iter().any(|&v|v!=0 && v!=255){return Err("translated fixture color requires endpoints".into());}
                if g==1 && (!w.is_power_of_two() || !h.is_power_of_two() || w>64 || h>64){
                    return Err("smooth fixture requires power-of-two extent <=64".into());
                }
                commands.push(Command::ImageTranslatedDraw{sub,rgba:d,rect,smooth:g==1});
            },
            31 if reads.is_empty() && g==0=>{
                frozen=true;
                let sub=Subresource{id:a,mip:b,layer:c};images.read(sub,State::Color)?;
                let vertices=span(d,e,48)?;
                if vertices.offset%4!=0{return Err("vertex buffer offset alignment".into());}
                if f.to_le_bytes().iter().any(|&v|v!=0 && v!=255){return Err("translated fixture color requires endpoints".into());}
                commands.push(Command::ImageVertexDraw{sub,vertices,rgba:f});
            },
            32 if reads.is_empty() && g<=2=>{
                frozen=true;
                let src=Subresource{id:a,mip:b,layer:c};let dst=Subresource{id:d,mip:e,layer:f};
                if src==dst{return Err("image sampling feedback loop".into());}
                images.read(src,State::Sampled)?;images.read(dst,State::Color)?;
                if images.desc(src)?.format!=Format::Rgba8{return Err("bindless fixture requires RGBA8 source".into());}
                commands.push(Command::ImageBindlessDraw{src,dst,mode:g});
            },
            33 if reads.is_empty() && g==0=>{
                frozen=true;
                let sub=Subresource{id:a,mip:b,layer:c};images.read(sub,State::Color)?;
                let (w,h)=images.desc(sub)?.extent(sub.mip)?;
                let rect=crate::texture::DrawRect::parse(e,f,w,h)?;
                if d.to_le_bytes().iter().any(|&v|v!=0 && v!=255){return Err("translated fixture color requires endpoints".into());}
                commands.push(Command::ImageMeshDraw{sub,rgba:d,rect});
            },
            35 if reads.is_empty() && (1..=15).contains(&f) && g==0=>{
                frozen=true;
                let sub=Subresource{id:a,mip:0,layer:0};images.read(sub,State::Color)?;
                let (w,h)=images.desc(sub)?.extent(0)?;
                let rect=crate::texture::DrawRect::parse(d,e,w,h)?;
                // Exact integer average under UNORM resolve. No ambiguous half-LSB oracle.
                let n=f.count_ones();
                if b.to_le_bytes().iter().zip(c.to_le_bytes()).any(|(&bg,fg)|((4-n)*bg as u32+n*fg as u32)%4!=0){
                    return Err("multisample fixture requires integral resolve channels".into());
                }
                commands.push(Command::ImageMsaaResolve{sub,background:b,foreground:c,rect,mask:f});
            },
            34 if reads.is_empty() && g<=15=>{
                frozen=true;
                let color=Subresource{id:a,mip:0,layer:0};let depth=Subresource{id:b,mip:0,layer:0};
                images.read(color,State::Color)?;images.read(depth,State::Depth)?;
                let (w,h)=images.desc(color)?.extent(0)?;
                if images.desc(depth)?.extent(0)?!=(w,h){return Err("color/depth extent mismatch".into());}
                let rect=crate::texture::DrawRect::parse(e,f,w,h)?;
                crate::texture::depth_value(d)?;
                commands.push(Command::ImageDepthDraw{color,depth,rgba:c,z:d,rect,state:g});
            },
            _=>return Err(format!("unsupported, malformed or out-of-order wire opcode {op}")),
        }
    }
    if commands.is_empty() || reads.is_empty() { return Err("empty execution/readback".into()); }
    if submissions.last().map_or(0,|x|x.0)<commands.len(){submissions.push((commands.len(),false));}
    let image_bytes=images.bytes();
    if memory.resident_bytes().checked_add(image_bytes).ok_or("logical budget overflow")?>BUDGET{return Err("combined image/buffer budget exceeded".into());}
    Ok(Plan{memory,commands,reads,submissions,images:images.into_descs(),image_bytes,xg})
}

pub fn fixture()->Vec<u8> {
    encode(&[
        [1,1,256,0,0,0,0,0], [2,2,1,0,256,0,0,0],
        [1,3,256,0,0,0,0,0], [1,4,256,0,0,0,0,0],
        [10,1,0,256,0xffff_fffe,0,0,0],
        [12,2,0,256,0x80008500,shader::END,0,0],
        [11,2,0,3,0,256,0,0],
        [12,3,0,256,0x8000c100,shader::END,0,0],
        [12,3,0,256,0x80008500,shader::END,0,0],
        [13,4,0,8,8,0xff00ff00,0,0],
        [20,1,0,256,0,0,0,0], [20,3,0,256,0,0,0,0], [20,4,0,256,0,0,0,0],
    ])
}
pub struct Reference;
impl Backend for Reference {
    fn execute(&mut self,plan:&Plan)->Result<Receipt>{
        let start=std::time::Instant::now();
        let mut storage:BTreeMap<u64,Vec<u8>>=plan.memory.resident_backings().map(|(id,size)|(id,vec![0;size as usize])).collect();
        fn read(storage:&BTreeMap<u64,Vec<u8>>,s:Span)->&[u8] {
            &storage[&s.backing][s.offset as usize..(s.offset+s.size) as usize]
        }
        fn write(storage:&mut BTreeMap<u64,Vec<u8>>,s:Span)->&mut [u8] {
            &mut storage.get_mut(&s.backing).unwrap()[s.offset as usize..(s.offset+s.size) as usize]
        }
        let mut pixels=BTreeMap::<Subresource,Vec<u8>>::new();
        for (&id,desc) in plan.images(){
            for mip in 0..desc.mips{for layer in 0..desc.layers{
                pixels.insert(Subresource{id,mip,layer},vec![0;desc.bytes(mip)? as usize]);
            }}
        }
        for &c in plan.commands() {
            match c {
                Command::Fill{dst,value}=>for x in write(&mut storage,dst).chunks_exact_mut(4){x.copy_from_slice(&value.to_le_bytes())},
                Command::Copy{src,dst}=>{let data=read(&storage,src).to_vec();write(&mut storage,dst).copy_from_slice(&data);},
                Command::Dispatch{dst,shader}=>for x in write(&mut storage,dst).chunks_exact_mut(4){
                    let old=u32::from_le_bytes(x.try_into().unwrap()); x.copy_from_slice(&shader.evaluate(old).to_le_bytes());
                },
                Command::Upload{dst,seed}=>for (i,x) in write(&mut storage,dst).chunks_exact_mut(4).enumerate(){
                    x.copy_from_slice(&seed.wrapping_add(i as u32).to_le_bytes());
                },
                Command::AddressAdd{src,dst,delta}=>{
                    let data=read(&storage,src).to_vec();
                    for (input,output) in data.chunks_exact(4).zip(write(&mut storage,dst).chunks_exact_mut(4)){
                        let value=u32::from_le_bytes(input.try_into().unwrap()).wrapping_add(delta);
                        output.copy_from_slice(&value.to_le_bytes());
                    }
                },
                Command::Barrier{..}=>{},
                Command::Translated{dst,wave}=>for (i,x) in write(&mut storage,dst).chunks_exact_mut(4).enumerate(){
                    let value=if wave==32{i as u32}else{40};
                    x.copy_from_slice(&value.to_le_bytes());
                },
                Command::Detile{src,dst,sub}=>{
                    let source=read(&storage,src).to_vec();
                    plan.xg[&sub].copy(&source,write(&mut storage,dst))?;
                },
                Command::ImageTransition{..}=>{},
                Command::ImageUpload{sub,src,pitch}=>{
                    let (row,_,_)=plan.images[&sub.id].transfer(sub.mip,pitch)?;
                    let source=read(&storage,src);
                    for (y,dest) in pixels.get_mut(&sub).unwrap().chunks_exact_mut(row as usize).enumerate(){
                        let start=y*pitch as usize;dest.copy_from_slice(&source[start..start+row as usize]);
                    }
                },
                Command::ImageRead{sub,dst,pitch}=>{
                    let (row,_,_)=plan.images[&sub.id].transfer(sub.mip,pitch)?;
                    let dest=write(&mut storage,dst);
                    for (y,source) in pixels[&sub].chunks_exact(row as usize).enumerate(){
                        let start=y*pitch as usize;dest[start..start+row as usize].copy_from_slice(source);
                    }
                },
                Command::ImageCopy{src,dst}=>{let data=pixels[&src].clone();pixels.get_mut(&dst).unwrap().copy_from_slice(&data);},
                Command::ImageSample{src,dst}=>{
                    let (sw,sh)=plan.images[&src.id].extent(src.mip)?;
                    let (dw,dh)=plan.images[&dst.id].extent(dst.mip)?;
                    let source=pixels[&src].clone();
                    let dest=pixels.get_mut(&dst).unwrap();
                    for y in 0..dh{for x in 0..dw{
                        let di=(y*dw+x) as usize*4;
                        let pixel=crate::texture::sample_pixel(plan.images[&src.id].format,&source,sw,x*sw/dw,y*sh/dh);
                        dest[di..di+4].copy_from_slice(&pixel);
                    }}
                },
                Command::ImageMsaaResolve{sub,background,foreground,rect,mask}=>{
                    let (w,h)=plan.images[&sub.id].extent(0)?;
                    let image=pixels.get_mut(&sub).unwrap();
                    let bg=background.to_le_bytes();let fg=foreground.to_le_bytes();let n=mask.count_ones();
                    let average=std::array::from_fn::<u8,4,_>(|i|(((4-n)*bg[i] as u32+n*fg[i] as u32)/4) as u8);
                    for y in 0..h{for x in 0..w{
                        let i=((y*w+x)*4) as usize;
                        let inside=x>=rect.x && x<rect.x+rect.width && y>=rect.y && y<rect.y+rect.height;
                        image[i..i+4].copy_from_slice(if inside{&average}else{&bg});
                    }}
                },
                Command::ImageDepthDraw{color,depth,rgba,z,rect,state}=>{
                    let (w,_)=plan.images[&color.id].extent(0)?;
                    let mut db=pixels.remove(&depth).ok_or("missing depth image")?;
                    let cb=pixels.get_mut(&color).ok_or("missing color image")?;
                    let new=crate::texture::depth_value(z)?;
                    for y in rect.y..rect.y+rect.height{for x in rect.x..rect.x+rect.width{
                        let i=((y*w+x)*4) as usize;
                        let old=crate::texture::depth_value(u32::from_le_bytes(db[i..i+4].try_into().unwrap()))?;
                        if crate::texture::depth_pass(state,new,old){
                            cb[i..i+4].copy_from_slice(&rgba.to_le_bytes());
                            if state&8!=0{db[i..i+4].copy_from_slice(&z.to_le_bytes());}
                        }
                    }}
                    pixels.insert(depth,db);
                },
                Command::ImageMeshDraw{sub,rgba,rect}=>{
                    let (width,_)=plan.images[&sub.id].extent(sub.mip)?;
                    let image=pixels.get_mut(&sub).unwrap();
                    for y in rect.y..rect.y+rect.height{for x in rect.x..rect.x+rect.width{
                        let i=((y*width+x)*4) as usize;image[i..i+4].copy_from_slice(&rgba.to_le_bytes());
                    }}
                },
                Command::ImageBindlessDraw{src,dst,mode}=>{
                    let rgba=match mode{0=>pixels[&src][..4].try_into().unwrap(),1=>[255;4],2=>[0,0,255,255],_=>unreachable!()};
                    for p in pixels.get_mut(&dst).unwrap().chunks_exact_mut(4){p.copy_from_slice(&rgba);}
                },
                Command::ImageVertexDraw{sub,vertices,rgba}=>{
                    let (w,h)=plan.images[&sub.id].extent(sub.mip)?;
                    crate::texture::raster_triangle(read(&storage,vertices),pixels.get_mut(&sub).unwrap(),w,h,rgba)?;
                },
                Command::ImageTranslatedDraw{sub,rgba,rect,smooth}=>{
                    let (width,height)=plan.images[&sub.id].extent(sub.mip)?;
                    let image=pixels.get_mut(&sub).unwrap();
                    for y in rect.y..rect.y+rect.height{for x in rect.x..rect.x+rect.width{
                        let i=((y*width+x)*4) as usize;
                        let mut p=rgba.to_le_bytes();
                        if smooth{
                            p[0]=((255*(2*x+1)+2*width)/(4*width)) as u8;
                            p[1]=((255*(2*y+1)+2*height)/(4*height)) as u8;
                        }
                        image[i..i+4].copy_from_slice(&p);
                    }}
                },
                Command::ImageStateDraw{sub,rgba,rect,state}=>{
                    let (width,_)=plan.images[&sub.id].extent(sub.mip)?;
                    let image=pixels.get_mut(&sub).unwrap();
                    for y in rect.y..rect.y+rect.height{for x in rect.x..rect.x+rect.width{
                        let i=((y*width+x)*4) as usize;
                        crate::texture::blend_pixel(&mut image[i..i+4],rgba,state);
                    }}
                },
                Command::ImageDraw{sub,rgba,left}=>{
                    let (width,_)=plan.images[&sub.id].extent(sub.mip)?;
                    for (i,pixel) in pixels.get_mut(&sub).unwrap().chunks_exact_mut(4).enumerate(){
                        if !left || i%(width as usize)<(width/2) as usize{pixel.copy_from_slice(&rgba.to_le_bytes());}
                    }
                },
                Command::Raster{dst,width,height:_}=>{
                    for (i,pixel) in write(&mut storage,dst).chunks_exact_mut(4).enumerate(){
                        pixel.copy_from_slice(if i%(width as usize)<width as usize/2{&[0,255,255,255]}else{&[0,0,255,255]});
                    }
                },
                Command::Draw{dst,rgba,..}=>for x in write(&mut storage,dst).chunks_exact_mut(4){x.copy_from_slice(&rgba.to_le_bytes())},
            }
        }
        Ok(Receipt{outputs:plan.reads.iter().map(|&s|read(&storage,s).to_vec()).collect(),elapsed_ns:start.elapsed().as_nanos(),
            logical_resident_bytes:plan.logical_bytes(),physical_allocation_bytes:None,commands:plan.commands.len(),pipeline_builds:0})
    }
}
pub fn compare(expected:&Receipt,actual:&Receipt)->Result<()> {
    if expected.outputs!=actual.outputs {
        for (i,(e,a)) in expected.outputs.iter().zip(&actual.outputs).enumerate(){
            if e!=a{
                let diffs:Vec<_>=e.iter().zip(a).enumerate().filter(|(_, (x,y))|x!=y)
                    .take(32).map(|(off,(x,y))|(off,*x,*y)).collect();
                return Err(format!("backend readback mismatch output={i} expected_len={} actual_len={} first_byte_diffs={diffs:?}",e.len(),a.len()).into());
            }
        }
        return Err(format!("backend readback mismatch output_count expected={} actual={}",expected.outputs.len(),actual.outputs.len()).into());
    }
    if expected.commands!=actual.commands || expected.logical_resident_bytes!=actual.logical_resident_bytes {
        return Err("backend accounting mismatch".into());
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn fixture_oracle() {
        let p=decode(&fixture()).unwrap();
        let r=Reference.execute(&p).unwrap();
        assert_eq!(r.outputs,vec![[3,0,0,0].repeat(64),[7,0,0,0].repeat(64),[0,255,0,255].repeat(64)]);
        assert_eq!(r.logical_resident_bytes,768);
        assert_eq!(r.commands,6);
    }
    #[test] fn upload_pattern_and_guards(){
        let p=decode(&encode(&[[1,1,32,0,0,0,0,0],[15,1,8,12,u32::MAX,0,0,0],[20,1,0,32,0,0,0,0]])).unwrap();
        let data=Reference.execute(&p).unwrap().outputs.remove(0);
        let words:Vec<u32>=data.chunks_exact(4).map(|w|u32::from_le_bytes(w.try_into().unwrap())).collect();
        assert_eq!(words,[0,0,u32::MAX,0,1,0,0,0]);
        assert!(decode(&encode(&[[1,1,32,0,0,0,0,0],[15,1,28,8,0,0,0,0],[20,1,0,32,0,0,0,0]])).is_err());
    }
    #[test] fn address_dispatch_checks() {
        let alloc=[1,1,64,0,0,0,0,0];
        let read=[20,1,0,64,0,0,0,0];
        for bad in [[14,1,0,1,4,16,5,0],[14,1,1,1,32,4,5,0],[14,1,0,1,64,4,5,0],[14,2,0,1,32,4,5,0],[14,1,0,1,32,4,5,1]] {
            assert!(decode(&encode(&[alloc,bad,read])).is_err());
        }
        let p=decode(&encode(&[alloc,[10,1,0,16,u32::MAX,0,0,0],[14,1,0,1,32,16,2,0],read])).unwrap();
        let data=Reference.execute(&p).unwrap().outputs.remove(0);
        assert_eq!(&data[32..48],&1u32.to_le_bytes().repeat(4));
        assert_eq!(&data[48..64],&[0;16]);
    }
    #[test] fn raster_guard_oracle(){
        let p=decode(&encode(&[[1,1,40,0,0,0,0,0],[10,1,0,40,0xdeadbeef,0,0,0],
            [21,1,4,4,2,0,0,0],[20,1,0,40,0,0,0,0]])).unwrap();
        let data=Reference.execute(&p).unwrap().outputs.remove(0);
        let row=[0,255,255,255,0,255,255,255,0,0,255,255,0,0,255,255];
        assert_eq!(&data[4..36],&row.repeat(2));
        assert_eq!(&data[..4],&0xdeadbeefu32.to_le_bytes());assert_eq!(&data[36..],&0xdeadbeefu32.to_le_bytes());
        assert!(decode(&encode(&[[1,1,40,0,0,0,0,0],[21,1,0,3,2,0,0,0],[20,1,0,40,0,0,0,0]])).is_err());
    }
    #[test] fn submissions_and_translated_oracle(){
        let records=[[1,1,512,0,0,0,0,0],[10,1,0,512,7,0,0,0],[17,0,0,0,0,0,0,0],
            [18,0,0,0,0,0,0,0],[16,1,0,512,0,0,0,0],[19,1,128,64,0,0,0,0],
            [17,0,0,0,0,0,0,0],[20,1,0,512,0,0,0,0]];
        let p=decode(&encode(&records)).unwrap();assert_eq!(p.submissions(),&[(1,true),(3,false)]);
        let r=Reference.execute(&p).unwrap();assert_eq!(&r.outputs[0][128..384],&40u32.to_le_bytes().repeat(64));
        assert_eq!(&r.outputs[0][384..],&7u32.to_le_bytes().repeat(32));
        assert!(decode(&encode(&[[1,1,4,0,0,0,0,0],[17,0,0,0,0,0,0,0],[20,1,0,4,0,0,0,0]])).is_err());
    }
    #[test] fn invalid_packets() {
        let base=[1,1,64,0,0,0,0,0];
        for bad in [[10,1,0,68,0,0,0,0],[11,1,0,1,4,16,0,0],[12,1,0,4,0,0,0,0],[13,1,0,0,4,0,0,0],[99,0,0,0,0,0,0,0]] {
            assert!(decode(&encode(&[base,bad,[20,1,0,4,0,0,0,0]])).is_err());
        }
        let mut bad=fixture();bad[4]=2;assert!(decode(&bad).is_err());
        assert!(decode(&fixture()[..11]).is_err());
        assert!(decode(&encode(&[base,[3,1,0,0,0,0,0,0],[10,1,0,4,0,0,0,0],[20,1,0,4,0,0,0,0]])).is_err());
    }
}
