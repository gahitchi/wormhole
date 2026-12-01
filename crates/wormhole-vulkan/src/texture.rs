// SPDX-License-Identifier: GPL-3.0-only
//! Bounded RGBA8 image descriptions and explicit per-mip/layer state.
use crate::{Result,runtime::BUDGET};
use std::collections::BTreeMap;
#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub struct Subresource{pub id:u32,pub mip:u32,pub layer:u32}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct ImageDesc{pub width:u32,pub height:u32,pub mips:u32,pub layers:u32}
impl ImageDesc{
    pub fn new(width:u32,height:u32,mips:u32,layers:u32)->Result<Self>{
        if width==0 || height==0 || width>2048 || height>2048 || layers==0 || layers>16 ||
            mips==0 || mips>32-width.max(height).leading_zeros(){return Err("invalid image dimensions or subresource count".into());}
        let d=Self{width,height,mips,layers};
        if d.total_bytes()?>BUDGET{return Err("image budget exceeded".into());}Ok(d)
    }
    pub fn extent(self,mip:u32)->Result<(u32,u32)>{
        if mip>=self.mips || mip>=32{return Err("image mip out of range".into());}
        Ok(((self.width>>mip).max(1),(self.height>>mip).max(1)))
    }
    pub fn bytes(self,mip:u32)->Result<u32>{
        let (w,h)=self.extent(mip)?;
        w.checked_mul(h).and_then(|n|n.checked_mul(4)).ok_or_else(||"image byte size overflow".into())
    }
    pub fn total_bytes(self)->Result<u64>{
        let mut sum=0u64;for mip in 0..self.mips{sum+=self.bytes(mip)? as u64*self.layers as u64;}Ok(sum)
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum State{Undefined,TransferDst,Color,TransferSrc,Sampled}
impl State{pub fn parse(n:u32)->Result<Self>{match n{0=>Ok(Self::Undefined),1=>Ok(Self::TransferDst),2=>Ok(Self::Color),3=>Ok(Self::TransferSrc),4=>Ok(Self::Sampled),_=>Err("unknown image state".into())}}}
#[derive(Default)]
pub struct Tracker{
    descs:BTreeMap<u32,ImageDesc>,states:BTreeMap<Subresource,(State,bool)>,bytes:u64,
}
impl Tracker{
    pub fn create(&mut self,id:u32,d:ImageDesc)->Result<()>{
        if id==0 || self.descs.contains_key(&id) || self.descs.len()>=64{return Err("invalid or duplicate image identity".into());}
        ImageDesc::new(d.width,d.height,d.mips,d.layers)?;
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
        self.desc(s)?;let v=self.states.get_mut(&s).unwrap();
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
    #[test]fn bounds(){
        assert!(ImageDesc::new(4,4,4,1).is_err());
        assert!(ImageDesc::new(2048,2048,2,1).is_err());
        assert!(ImageDesc::new(0,4,1,1).is_err());
    }
}
