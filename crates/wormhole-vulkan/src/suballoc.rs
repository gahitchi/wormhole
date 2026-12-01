// SPDX-License-Identifier: GPL-3.0-only
//! V02 deterministic batch allocator. Pool only compatible buffers; images and
//! dedicated resources have separate allocations. No in-flight recycling yet.
use crate::Result;
use std::collections::{BTreeMap,BTreeSet};

#[derive(Clone,Copy,Debug)]
pub struct Request {pub id:u64,pub size:u64,pub alignment:u64,pub memory_type:u32,pub dedicated:bool}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Placement {pub id:u64,pub offset:u64,pub size:u64}
#[derive(Debug)]
pub struct Block {pub size:u64,pub memory_type:u32,pub dedicated:Option<u64>,pub placements:Vec<Placement>}
#[derive(Default,Debug)]
pub struct PoolPlan {
    blocks:Vec<Block>, shared:BTreeMap<u32,usize>, ids:BTreeSet<u64>,
}
impl PoolPlan {
    pub fn blocks(&self)->&[Block]{&self.blocks}
    pub fn total_bytes(&self)->Result<u64>{
        self.blocks.iter().try_fold(0u64,|sum,b|sum.checked_add(b.size).ok_or_else(||"pool size overflow".into()))
    }
    pub fn insert(&mut self,r:Request)->Result<()> {
        if r.size==0 || !r.alignment.is_power_of_two() || r.memory_type>=32 || self.ids.contains(&r.id){
            return Err("invalid or duplicate allocation request".into());
        }
        let existing=if r.dedicated {None}else{self.shared.get(&r.memory_type).copied()};
        let size=existing.map_or(0,|i|self.blocks[i].size);
        let offset=size.checked_add(r.alignment-1).ok_or("alignment overflow")? & !(r.alignment-1);
        let end=offset.checked_add(r.size).ok_or("pool end overflow")?;
        self.total_bytes()?.checked_add(end-size).ok_or("total pool size overflow")?;
        let placement=Placement{id:r.id,offset,size:r.size};
        if let Some(i)=existing {
            self.blocks[i].size=end;self.blocks[i].placements.push(placement);
        }else{
            let i=self.blocks.len();
            self.blocks.push(Block{size:end,memory_type:r.memory_type,dedicated:r.dedicated.then_some(r.id),placements:vec![placement]});
            if !r.dedicated {self.shared.insert(r.memory_type,i);}
        }
        self.ids.insert(r.id);
        Ok(())
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn req(id:u64,size:u64,alignment:u64,memory_type:u32,dedicated:bool)->Request{
        Request{id,size,alignment,memory_type,dedicated}
    }
    #[test] fn alignment_and_isolation(){
        let mut p=PoolPlan::default();
        for r in [req(1,17,16,0,false),req(2,32,64,0,false),req(3,8,8,1,false),
            req(4,128,64,0,true),req(5,1,128,0,false)]{p.insert(r).unwrap();}
        assert_eq!(p.blocks().len(),3);
        assert_eq!(p.blocks()[0].placements.iter().map(|x|x.offset).collect::<Vec<_>>(),[0,64,128]);
        assert_eq!(p.blocks()[0].size,129);
        assert_eq!(p.blocks()[2].dedicated,Some(4));
        assert_eq!(p.total_bytes().unwrap(),265);
    }
    #[test] fn invalid_requests_are_transactional(){
        let mut p=PoolPlan::default();
        p.insert(req(1,u64::MAX-7,1,0,false)).unwrap();
        for r in [req(2,1,16,0,false),req(2,8,1,1,false),req(1,1,1,0,true),
            req(2,0,1,0,false),req(2,1,3,0,false),req(2,1,1,32,false)]{
            assert!(p.insert(r).is_err());
            assert_eq!(p.blocks().len(),1);assert_eq!(p.total_bytes().unwrap(),u64::MAX-7);
        }
        p.insert(req(2,1,1,0,false)).unwrap();
        assert_eq!(p.blocks()[0].placements.len(),2);
    }
}
