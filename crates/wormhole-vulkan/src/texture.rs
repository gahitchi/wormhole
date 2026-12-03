// SPDX-License-Identifier: GPL-3.0-only
//! Bounded RGBA8/BGRA8 image descriptions, pitched transfers and subresource state.
use crate::{Result,runtime::BUDGET};
use std::collections::BTreeMap;
#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub struct Subresource{pub id:u32,pub mip:u32,pub layer:u32}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct ImageDesc{pub width:u32,pub height:u32,pub mips:u32,pub layers:u32,pub format:Format}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Format{Rgba8,Bgra8,Bc1,Bc3,Depth32,R8}
impl Format{pub fn parse(n:u32)->Result<Self>{match n{0=>Ok(Self::Rgba8),1=>Ok(Self::Bgra8),2=>Ok(Self::Bc1),3=>Ok(Self::Bc3),4=>Ok(Self::Depth32),5=>Ok(Self::R8),_=>Err("unsupported image format".into())}}}
impl Format{
    pub fn block(self)->(u32,u32){match self{Self::Rgba8|Self::Bgra8|Self::Depth32=>(1,4),Self::R8=>(1,1),Self::Bc1=>(4,8),Self::Bc3=>(4,16)}}
    pub fn compressed(self)->bool{matches!(self,Self::Bc1|Self::Bc3)}
}
impl ImageDesc{
    pub fn new(width:u32,height:u32,mips:u32,layers:u32)->Result<Self>{Self::with_format(width,height,mips,layers,Format::Rgba8)}
    pub fn with_format(width:u32,height:u32,mips:u32,layers:u32,format:Format)->Result<Self>{
        if width==0 || height==0 || width>2048 || height>2048 || layers==0 || layers>16 ||
            mips==0 || mips>32-width.max(height).leading_zeros(){return Err("invalid image dimensions or subresource count".into());}
        let d=Self{width,height,mips,layers,format};
        if d.total_bytes()?>BUDGET{return Err("image budget exceeded".into());}Ok(d)
    }
    pub fn extent(self,mip:u32)->Result<(u32,u32)>{
        if mip>=self.mips || mip>=32{return Err("image mip out of range".into());}
        Ok(((self.width>>mip).max(1),(self.height>>mip).max(1)))
    }
    pub fn bytes(self,mip:u32)->Result<u32>{
        let (w,h)=self.extent(mip)?;let (block,bytes)=self.format.block();
        w.div_ceil(block).checked_mul(h.div_ceil(block)).and_then(|n|n.checked_mul(bytes)).ok_or_else(||"image byte size overflow".into())
    }
    // Pitch zero means tightly packed. The final row needs only its pixels,
    // not trailing padding. All sizes remain bounded by the wire budget.
    pub fn transfer(self,mip:u32,pitch:u32)->Result<(u32,u32,u32)>{
        let (w,h)=self.extent(mip)?;
        let (block,bytes)=self.format.block();
        let row=w.div_ceil(block).checked_mul(bytes).ok_or("row byte overflow")?;
        let pitch=if pitch==0{row}else{pitch};
        if pitch<row || pitch%bytes!=0{return Err("invalid image row pitch".into());}
        let size=pitch.checked_mul(h.div_ceil(block)-1).and_then(|n|n.checked_add(row)).ok_or("image transfer size overflow")?;
        if size as u64>BUDGET{return Err("image transfer budget exceeded".into());}
        Ok((row,pitch,size))
    }
    pub fn total_bytes(self)->Result<u64>{
        let mut sum=0u64;for mip in 0..self.mips{sum+=self.bytes(mip)? as u64*self.layers as u64;}Ok(sum)
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum State{Undefined,TransferDst,Color,TransferSrc,Sampled,Depth}
impl State{pub fn parse(n:u32)->Result<Self>{match n{0=>Ok(Self::Undefined),1=>Ok(Self::TransferDst),2=>Ok(Self::Color),3=>Ok(Self::TransferSrc),4=>Ok(Self::Sampled),5=>Ok(Self::Depth),_=>Err("unknown image state".into())}}}
#[derive(Default)]
pub struct Tracker{
    descs:BTreeMap<u32,ImageDesc>,states:BTreeMap<Subresource,(State,bool)>,bytes:u64,
}
impl Tracker{
    pub fn create(&mut self,id:u32,d:ImageDesc)->Result<()>{
        if id==0 || self.descs.contains_key(&id) || self.descs.len()>=64{return Err("invalid or duplicate image identity".into());}
        ImageDesc::with_format(d.width,d.height,d.mips,d.layers,d.format)?;
        let next=self.bytes.checked_add(d.total_bytes()?).ok_or("image budget overflow")?;
        if next>BUDGET{return Err("image budget exceeded".into());}
        self.descs.insert(id,d);
        for mip in 0..d.mips{for layer in 0..d.layers{self.states.insert(Subresource{id,mip,layer},(State::Undefined,false));}}
        self.bytes=next;Ok(())
    }
    pub fn desc(&self,s:Subresource)->Result<ImageDesc>{
        let d=*self.descs.get(&s.id).ok_or("unknown image")?;
        if s.mip>=d.mips || s.layer>=d.layers{return Err("image subresource out of range".into());}Ok(d)
    }
    pub fn transition(&mut self,s:Subresource,before:State,after:State)->Result<()>{
        let desc=self.desc(s)?;
        if after==State::Color && desc.format!=Format::Rgba8{return Err("format is not a supported render target".into());}
        if after==State::Depth && desc.format!=Format::Depth32{return Err("format is not a supported depth target".into());}
        if after==State::Sampled && desc.format==Format::Depth32{return Err("depth sampling unsupported".into());}
        let v=self.states.get_mut(&s).unwrap();
        if v.0!=before || before==after || after==State::Undefined{return Err("image transition state mismatch".into());}
        if after!=State::TransferDst && !v.1{return Err("image subresource uninitialized".into());}
        v.0=after;Ok(())
    }
    pub fn read(&self,s:Subresource,state:State)->Result<()>{
        self.desc(s)?;let &(actual,valid)=&self.states[&s];
        if actual!=state{return Err("image access state mismatch".into());}
        if !valid{return Err("image subresource uninitialized".into());}Ok(())
    }
    pub fn write(&mut self,s:Subresource,state:State)->Result<()>{
        self.desc(s)?;let v=self.states.get_mut(&s).unwrap();
        if state!=State::TransferDst || v.0!=state{return Err("image access state mismatch".into());}
        v.1=true;Ok(())
    }
    pub fn bytes(&self)->u64{self.bytes}
    pub fn into_descs(self)->BTreeMap<u32,ImageDesc>{self.descs}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn independent_subresources(){
        let mut t=Tracker::default();t.create(1,ImageDesc::new(8,4,4,2).unwrap()).unwrap();
        assert_eq!(t.bytes(),344);
        let a=Subresource{id:1,mip:1,layer:0};let b=Subresource{id:1,mip:1,layer:1};
        t.transition(a,State::Undefined,State::TransferDst).unwrap();
        assert!(t.transition(a,State::TransferDst,State::Color).is_err());
        t.write(a,State::TransferDst).unwrap();t.transition(a,State::TransferDst,State::Color).unwrap();
        assert!(t.read(a,State::TransferSrc).is_err());assert!(t.read(b,State::Color).is_err());
        assert!(t.transition(a,State::Color,State::Undefined).is_err());t.read(a,State::Color).unwrap();
    }
    #[test]fn pitched_transfer(){
        let d=ImageDesc::with_format(4,2,2,1,Format::Bgra8).unwrap();
        assert_eq!(d.transfer(0,24).unwrap(),(16,24,40));
        assert_eq!(d.transfer(1,0).unwrap(),(8,8,8));
        assert!(d.transfer(0,12).is_err());assert!(d.transfer(0,17).is_err());
        assert!(d.transfer(0,u32::MAX-3).is_err());
        let mut t=Tracker::default();t.create(1,d).unwrap();
        let s=Subresource{id:1,mip:0,layer:0};
        t.transition(s,State::Undefined,State::TransferDst).unwrap();
        t.write(s,State::TransferDst).unwrap();
        assert!(t.transition(s,State::TransferDst,State::Color).is_err());
    }
    #[test]fn bounds(){
        assert!(ImageDesc::new(4,4,4,1).is_err());
        assert!(ImageDesc::new(2048,2048,2,1).is_err());
        assert!(ImageDesc::new(0,4,1,1).is_err());
    }
}

// BC reference decoder for the byte-exact synthetic oracle. Intermediate
// interpolation rounding may differ by implementation; qualification uses
// exact endpoints. This is not a GPU decompression path.
fn rgb565(c:u16)->[u8;4]{
    let r=((c>>11)&31) as u8;let g=((c>>5)&63) as u8;let b=(c&31) as u8;
    [(r<<3)|(r>>2),(g<<2)|(g>>4),(b<<3)|(b>>2),255]
}
pub fn sample_pixel(format:Format,data:&[u8],width:u32,x:u32,y:u32)->[u8;4]{
    if format==Format::R8{return [data[(y*width+x) as usize],0,0,255];}
    if !format.compressed(){
        let i=((y*width+x)*4) as usize;let mut p:[u8;4]=data[i..i+4].try_into().unwrap();
        if format==Format::Bgra8{p.swap(0,2);}return p;
    }
    let (_,bytes)=format.block();
    let i=((y/4*width.div_ceil(4)+x/4)*bytes) as usize;
    let block=&data[i..i+bytes as usize];let pos=(y%4)*4+x%4;
    let c=if format==Format::Bc3{&block[8..]}else{block};
    let c0=u16::from_le_bytes(c[..2].try_into().unwrap());let c1=u16::from_le_bytes(c[2..4].try_into().unwrap());
    let a=rgb565(c0);let b=rgb565(c1);
    let selector=(u32::from_le_bytes(c[4..8].try_into().unwrap())>>(2*pos))&3;
    let four=c0>c1 || format==Format::Bc3;
    let mut p=match selector{
        0=>a,1=>b,2|3 if four=>{
            let mut q=[255;4];let k=selector-1;
            for j in 0..3{q[j]=(((3-k)*a[j] as u32+k*b[j] as u32)/3) as u8;}q
        },
        2=>{let mut q=[255;4];for j in 0..3{q[j]=((a[j] as u16+b[j] as u16)/2) as u8;}q},
        _=>[0;4],
    };
    if format==Format::Bc3{
        let mut bits=0u64;for j in 0..6{bits|=(block[2+j] as u64)<<(8*j);}
        let s=((bits>>(3*pos))&7) as u32;let a=block[0] as u32;let b=block[1] as u32;
        p[3]=match s{0=>a,1=>b,2..=7 if a>b=>((8-s)*a+(s-1)*b)/7,2..=5=>((6-s)*a+(s-1)*b)/5,6=>0,_=>255} as u8;
    }p
}
#[cfg(test)]
mod bc_tests{
    use super::*;
    #[test]fn r8_geometry_and_sampling(){
        let d=ImageDesc::with_format(256,128,1,1,Format::R8).unwrap();
        assert_eq!(Format::parse(5).unwrap(),Format::R8);
        assert_eq!(d.bytes(0).unwrap(),32768);
        assert_eq!(d.transfer(0,272).unwrap(),(256,272,34800));
        assert_eq!(sample_pixel(Format::R8,&[7,19,23,255],2,1,1),[255,0,0,255]);
        assert!(d.transfer(0,255).is_err());
    }
    #[test]fn block_geometry(){
        let d=ImageDesc::with_format(7,5,3,1,Format::Bc1).unwrap();
        assert_eq!(d.bytes(0).unwrap(),32);assert_eq!(d.bytes(1).unwrap(),8);assert_eq!(d.transfer(0,24).unwrap(),(16,24,40));
        assert!(d.transfer(0,20).is_err());
    }
    #[test]fn endpoints(){
        let b=[0,0xf8,0x1f,0,0x44,0x44,0x44,0x44];
        assert_eq!(sample_pixel(Format::Bc1,&b,4,0,0),[255,0,0,255]);
        assert_eq!(sample_pixel(Format::Bc1,&b,4,1,0),[0,0,255,255]);
        let transparent=[0,0,0xff,0xff,0xff,0xff,0xff,0xff];
        assert_eq!(sample_pixel(Format::Bc1,&transparent,4,0,0),[0,0,0,0]);
        let mut bc3=[0u8;16];bc3[0]=255;bc3[2]=8;bc3[8..].copy_from_slice(&b);
        assert_eq!(sample_pixel(Format::Bc3,&bc3,4,0,0),[255,0,0,255]);
        assert_eq!(sample_pixel(Format::Bc3,&bc3,4,1,0),[0,0,255,0]);
    }
}

// V05D4 bounded native graphics state, not Xbox packed PSO fields.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct DrawRect{pub x:u32,pub y:u32,pub width:u32,pub height:u32}
impl DrawRect{
    pub fn parse(xy:u32,wh:u32,width:u32,height:u32)->Result<Self>{
        let r=Self{x:xy&65535,y:xy>>16,width:wh&65535,height:wh>>16};
        if r.width==0 || r.height==0 || r.x+r.width>width || r.y+r.height>height{
            return Err("scissor rectangle out of bounds".into());
        }
        Ok(r)
    }
}
pub fn validate_draw_state(state:u32)->Result<()>{
    if state&!31!=0 || state&15==0{return Err("unsupported graphics state".into());}Ok(())
}
pub fn blend_pixel(dst:&mut [u8],rgba:u32,state:u32){
    let src=rgba.to_le_bytes();
    for i in 0..4{
        if state&(1<<i)!=0{
            dst[i]=if state&16!=0 && i<3{dst[i].saturating_add(src[i])}else{src[i]};
        }
    }
}
#[cfg(test)]
mod draw_state_tests{
    use super::*;
    #[test]fn masked_add_and_rectangle(){
        let mut p=[250,20,30,40];blend_pixel(&mut p,0xff040a10,17);
        assert_eq!(p,[255,20,30,40]);
        blend_pixel(&mut p,0xff040a10,10);assert_eq!(p,[255,10,30,255]);
        assert!(validate_draw_state(16).is_err());assert!(validate_draw_state(32).is_err());
        assert_eq!(DrawRect::parse(1|(2<<16),3|(4<<16),4,6).unwrap(),DrawRect{x:1,y:2,width:3,height:4});
        assert!(DrawRect::parse(1,4|(1<<16),4,4).is_err());
    }
}

// Independent bounded triangle oracle: integer clip-space XY, z=0,w=1.
// Edge ties reject rather than guessing Vulkan's subpixel edge rules.
pub fn raster_triangle(vertices:&[u8],image:&mut [u8],w:u32,h:u32,rgba:u32)->Result<()>{
    if vertices.len()!=48 || image.len()!=w as usize*h as usize*4{return Err("vertex fixture size mismatch".into());}
    let mut xy=[(0i64,0i64);3];
    for (i,v) in vertices.chunks_exact(16).enumerate(){
        let f=|j:usize|f32::from_le_bytes(v[j*4..j*4+4].try_into().unwrap());
        let (x,y)=(f(0),f(1));
        if !(-4.0..=4.0).contains(&x)||!(-4.0..=4.0).contains(&y)||x.fract()!=0.0||y.fract()!=0.0||f(2)!=0.0||f(3)!=1.0{
            return Err("unsupported vertex oracle geometry".into());
        }
        xy[i]=(x as i64*w as i64,y as i64*h as i64);
    }
    let edge=|a:(i64,i64),b:(i64,i64),p:(i64,i64)|(b.0-a.0)*(p.1-a.1)-(b.1-a.1)*(p.0-a.0);
    let area=edge(xy[0],xy[1],xy[2]);if area==0{return Err("degenerate vertex fixture".into());}
    for y in 0..h{for x in 0..w{
        let p=(2*x as i64+1-w as i64,2*y as i64+1-h as i64);
        let es=[edge(xy[0],xy[1],p),edge(xy[1],xy[2],p),edge(xy[2],xy[0],p)];
        if es.iter().all(|e|e*area.signum()>=0){
            if es.contains(&0){return Err("vertex oracle edge tie".into());}
            let i=((y*w+x)*4) as usize;image[i..i+4].copy_from_slice(&rgba.to_le_bytes());
        }
    }}Ok(())
}
#[cfg(test)]
mod vertex_oracle_tests{
    use super::*;
    #[test]fn right_half(){
        let v:Vec<u8>=[0f32,-1.,0.,1.,4.,-1.,0.,1.,0.,3.,0.,1.].into_iter().flat_map(f32::to_le_bytes).collect();
        let mut p=vec![0;64];raster_triangle(&v,&mut p,4,4,0xff00ff00).unwrap();
        assert_eq!(p,[0,0,0,0,0,0,0,0,0,255,0,255,0,255,0,255].repeat(4));
    }
}

// D32 float attachment compare/write state. Bits 0..2 are the native
// compare operation, bit 3 enables writes on successful depth tests.
pub fn depth_value(bits:u32)->Result<f32>{
    let z=f32::from_bits(bits);
    if !z.is_finite() || !(0.0..=1.0).contains(&z){return Err("invalid normalized depth".into());}
    Ok(z)
}
pub fn depth_pass(state:u32,new:f32,old:f32)->bool{
    match state&7{0=>false,1=>new<old,2=>new==old,3=>new<=old,4=>new>old,
        5=>new!=old,6=>new>=old,_=>true}
}
#[cfg(test)]
mod depth_tests{
    use super::*;
    #[test]fn compare_ops(){
        for (i,p) in [false,true,false,true,false,true,false,true].into_iter().enumerate(){assert_eq!(depth_pass(i as u32,0.25,0.5),p);}
        assert!(depth_pass(2,0.5,0.5));assert!(depth_value(f32::NAN.to_bits()).is_err());
    }
}
