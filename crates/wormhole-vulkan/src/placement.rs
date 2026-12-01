// SPDX-License-Identifier: GPL-3.0-only
//! Explicit memory placement and conservative per-heap allocation accounting.
//! Host means a non-device-local heap, not an arbitrary host-visible type.
use crate::Result;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum MemoryKind{Host,DeviceLocal}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum PlacementMode{Default,Host,Local,Staged,Device}
impl PlacementMode{
    pub fn parse(raw:&str)->Result<Self>{match raw{
        "default"=>Ok(Self::Default),"host"=>Ok(Self::Host),"local"=>Ok(Self::Local),"staged"=>Ok(Self::Staged),"device"=>Ok(Self::Device),
        _=>Err("invalid WORMHOLE_BUFFER_PLACEMENT (expected default, host, local, staged or device)".into()),
    }}
    pub fn label(self)->&'static str{match self{Self::Default=>"default",Self::Host=>"host",Self::Local=>"local",Self::Staged=>"staged",Self::Device=>"device"}}
    pub fn staged(self)->bool{matches!(self,Self::Staged|Self::Device)}
    pub fn accepts(self,kind:MemoryKind)->bool{
        matches!((self,kind),(Self::Default,_)|(Self::Host,MemoryKind::Host)|(Self::Local|Self::Staged|Self::Device,MemoryKind::DeviceLocal))
    }
}
#[derive(Debug)]
pub struct HeapLimits{caps:Vec<u64>,used:Vec<u64>}
impl HeapLimits{
    pub fn new(caps:Vec<u64>)->Self{let used=vec![0;caps.len()];Self{caps,used}}
    pub fn used(&self)->&[u64]{&self.used}
    pub fn check(&self,heap:usize,size:u64)->Result<()>{
        let cap=*self.caps.get(heap).ok_or("unknown heap")?;
        let total=self.used[heap].checked_add(size).ok_or("heap allocation overflow")?;
        if total>cap{return Err(format!("heap allocation budget exceeded: heap={heap} requested={size} used={} cap={cap}",self.used[heap]));}
        Ok(())
    }
    pub fn record(&mut self,heap:usize,size:u64)->Result<()>{
        self.check(heap,size)?;self.used[heap]+=size;Ok(())
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn placement_is_explicit(){
        assert!(PlacementMode::Default.accepts(MemoryKind::Host));
        assert!(PlacementMode::Default.accepts(MemoryKind::DeviceLocal));
        assert!(!PlacementMode::Host.accepts(MemoryKind::DeviceLocal));
        assert!(!PlacementMode::Local.accepts(MemoryKind::Host));
        assert!(PlacementMode::Local.accepts(MemoryKind::DeviceLocal));
        assert!(PlacementMode::parse("automatic").is_err());
    }
    #[test] fn heap_budgets_are_independent_and_transactional(){
        let mut h=HeapLimits::new(vec![100,u64::MAX]);
        h.record(0,90).unwrap();h.record(1,u64::MAX).unwrap();
        assert!(h.check(0,11).is_err());assert!(h.record(1,1).is_err());
        assert!(h.record(2,1).is_err());assert_eq!(h.used(),&[90,u64::MAX]);
        h.record(0,10).unwrap();assert_eq!(h.used(),&[100,u64::MAX]);
    }
}
