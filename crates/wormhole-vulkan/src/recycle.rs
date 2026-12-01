// SPDX-License-Identifier: GPL-3.0-only
//! Single-queue timeline-retired range allocator. A retired range is not free
//! until its resource has been destroyed after observed GPU completion.
use crate::Result;
use std::collections::BTreeMap;

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Allocation {pub id:u64,pub offset:u64,pub size:u64}
#[derive(Debug)]
pub struct Arena {
    free:BTreeMap<u64,u64>,
    live:BTreeMap<u64,Allocation>,
    pending:BTreeMap<(u64,u64),Allocation>,
    next:u64,
    completed:u64,
}
impl Arena {
    pub fn new(size:u64)->Result<Self>{
        if size==0{return Err("zero arena capacity".into());}
        Ok(Self{free:BTreeMap::from([(0,size)]),live:BTreeMap::new(),pending:BTreeMap::new(),next:1,completed:0})
    }
    pub fn allocate(&mut self,size:u64,alignment:u64)->Result<Allocation>{
        if size==0 || !alignment.is_power_of_two(){return Err("invalid size or alignment".into());}
        let (base,len,offset,end)=self.free.iter().find_map(|(&base,&len)|{
            let offset=base.checked_add(alignment-1)? & !(alignment-1);
            let end=offset.checked_add(size)?;
            (end<=base.checked_add(len)?).then_some((base,len,offset,end))
        }).ok_or("no available arena range")?;
        let next=self.next.checked_add(1).ok_or("allocation generation exhausted")?;
        let a=Allocation{id:self.next,offset,size};
        self.free.remove(&base);
        if offset>base{self.free.insert(base,offset-base);}
        let limit=base+len;
        if end<limit{self.free.insert(end,limit-end);}
        self.next=next;
        self.live.insert(a.id,a);
        Ok(a)
    }
    pub fn resolve(&self,id:u64)->Result<Allocation>{
        self.live.get(&id).copied().ok_or_else(||"stale or retired allocation".into())
    }
    pub fn retire(&mut self,id:u64,last_use:u64)->Result<()>{
        if last_use<self.completed{return Err("retire timeline precedes observed completion".into());}
        let a=self.live.remove(&id).ok_or("stale or retired allocation")?;
        self.pending.insert((last_use,id),a);
        Ok(())
    }
    // Caller supplies a trusted completion counter for this arena's single queue,
    // and destroys the bound resource inside release before returning the range.
    pub fn collect(&mut self,completed:u64,mut release:impl FnMut(Allocation))->Result<usize>{
        if completed<self.completed{return Err("completion counter regressed".into());}
        self.completed=completed;
        let mut count=0;
        while let Some((&key,&a))=self.pending.first_key_value(){
            if key.0>completed{break;}
            release(a);
            self.pending.remove(&key);
            self.coalesce(a.offset,a.size);
            count+=1;
        }
        Ok(count)
    }
    fn coalesce(&mut self,mut start:u64,mut size:u64){
        if let Some((&base,&len))=self.free.range(..start).next_back(){
            if base+len==start{self.free.remove(&base);start=base;size+=len;}
        }
        if let Some((&base,&len))=self.free.range(start..).next(){
            if start+size==base{self.free.remove(&base);size+=len;}
        }
        self.free.insert(start,size);
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn retirement_and_generation(){
        let mut a=Arena::new(128).unwrap();
        let x=a.allocate(64,64).unwrap();let y=a.allocate(64,64).unwrap();
        a.retire(x.id,2).unwrap();
        assert!(a.resolve(x.id).is_err());assert!(a.retire(x.id,2).is_err());
        assert_eq!(a.collect(1,|_|panic!("premature release")).unwrap(),0);
        assert!(a.allocate(64,64).is_err());
        let mut released=vec![];
        assert_eq!(a.collect(2,|r|released.push(r)).unwrap(),1);
        assert_eq!(released,[x]);
        let z=a.allocate(64,64).unwrap();
        assert_eq!(z.offset,x.offset);assert_ne!(z.id,x.id);assert_eq!(a.resolve(y.id).unwrap(),y);
        assert!(a.collect(1,|_|{}).is_err());
    }
    #[test] fn coalescing_and_alignment(){
        let mut a=Arena::new(256).unwrap();
        let x=a.allocate(17,1).unwrap();let y=a.allocate(64,64).unwrap();
        let z=a.allocate(128,128).unwrap();
        assert_eq!((x.offset,y.offset,z.offset),(0,64,128));
        a.retire(y.id,2).unwrap();a.retire(z.id,1).unwrap();a.retire(x.id,2).unwrap();
        assert_eq!(a.collect(1,|_|{}).unwrap(),1);
        assert!(a.allocate(256,1).is_err());
        assert_eq!(a.collect(2,|_|{}).unwrap(),2);
        for n in 3..103 {
            let r=a.allocate(256,256).unwrap();assert_eq!(r.offset,0);
            a.retire(r.id,n).unwrap();a.collect(n,|_|{}).unwrap();
        }
        assert!(a.allocate(1,3).is_err());assert!(a.allocate(0,1).is_err());
    }
}
