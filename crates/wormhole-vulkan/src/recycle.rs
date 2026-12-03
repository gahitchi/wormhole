// SPDX-License-Identifier: GPL-3.0-only
//! Single-queue timeline-retired range allocator. A retired range is not free
//! until its resource has been destroyed after observed GPU completion.
use crate::Result;
use std::collections::{BTreeMap,BTreeSet};

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Allocation {pub id:u64,pub offset:u64,pub size:u64}
#[derive(Debug)]
pub struct Arena {
    free:BTreeMap<u64,u64>,
    by_size:BTreeSet<(u64,u64)>,
    live:BTreeMap<u64,Allocation>,
    pending:BTreeMap<(u64,u64),Allocation>,
    next:u64,
    completed:u64,
}
impl Arena {
    pub fn new(size:u64)->Result<Self>{
        if size==0{return Err("zero arena capacity".into());}
        Ok(Self{free:BTreeMap::from([(0,size)]),by_size:BTreeSet::from([(size,0)]),live:BTreeMap::new(),pending:BTreeMap::new(),next:1,completed:0})
    }
    pub fn allocate(&mut self,size:u64,alignment:u64)->Result<Allocation>{
        if size==0 || !alignment.is_power_of_two(){return Err("invalid size or alignment".into());}
        // A range shorter than the request cannot fit, irrespective of
        // alignment. Search size-eligible ranges from smallest upward,
        // preferring exact fits and preserving larger contiguous extents.
        let (base,len,offset,end)=self.by_size.range((size,0)..).find_map(|&(len,base)|{
            let offset=base.checked_add(alignment-1)? & !(alignment-1);
            let end=offset.checked_add(size)?;
            (end<=base.checked_add(len)?).then_some((base,len,offset,end))
        }).ok_or("no available arena range")?;
        let next=self.next.checked_add(1).ok_or("allocation generation exhausted")?;
        let a=Allocation{id:self.next,offset,size};
        self.remove_free(base,len);
        if offset>base{self.insert_free(base,offset-base);}
        let limit=base+len;
        if end<limit{self.insert_free(end,limit-end);}
        self.next=next;
        self.live.insert(a.id,a);
        Ok(a)
    }
    // Reclamation is legal only when the permanent null-address reservation
    // is the sole live range and no retired GPU ranges await collection.
    pub(crate) fn idle_except(&self,reservation:Allocation)->bool{
        self.pending.is_empty()&&self.live.len()==1&&
            self.live.get(&reservation.id)==Some(&reservation)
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
    // Fast path for a caller that has already observed completion and does
    // not have a separate resource-destruction callback (shared backing).
    // If a deferred range is present, do not bypass its release callback.
    pub(crate) fn release_completed(&mut self,id:u64,completed:u64)->Result<()>{
        if completed<self.completed{return Err("completion counter regressed".into());}
        if !self.pending.is_empty(){return Err("deferred retirement requires collection".into());}
        let a=self.live.remove(&id).ok_or("stale or retired allocation")?;
        self.completed=completed;
        self.coalesce(a.offset,a.size);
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
    fn insert_free(&mut self,base:u64,len:u64){
        let old=self.free.insert(base,len);
        let fresh=self.by_size.insert((len,base));
        debug_assert!(old.is_none()&&fresh);
    }
    fn remove_free(&mut self,base:u64,len:u64){
        let old=self.free.remove(&base);
        let present=self.by_size.remove(&(len,base));
        debug_assert_eq!(old,Some(len));debug_assert!(present);
    }
    fn coalesce(&mut self,mut start:u64,mut size:u64){
        if let Some((&base,&len))=self.free.range(..start).next_back(){
            if base+len==start{self.remove_free(base,len);start=base;size+=len;}
        }
        if let Some((&base,&len))=self.free.range(start..).next(){
            if start+size==base{self.remove_free(base,len);size+=len;}
        }
        self.insert_free(start,size);
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn idle_requires_exact_reservation_and_completed_retirement(){
        let mut a=Arena::new(1024).unwrap();
        let reserved=a.allocate(64,64).unwrap();
        assert!(a.idle_except(reserved));
        let descriptor=a.allocate(32,32).unwrap();
        assert!(!a.idle_except(reserved));
        a.retire(descriptor.id,7).unwrap();
        assert!(!a.idle_except(reserved));
        assert_eq!(a.collect(6,|_|panic!("premature collection")).unwrap(),0);
        assert!(!a.idle_except(reserved));
        assert_eq!(a.collect(7,|r|assert_eq!(r,descriptor)).unwrap(),1);
        assert!(a.idle_except(reserved));
        assert!(!a.idle_except(Allocation{size:32,..reserved}));
        assert!(!a.idle_except(descriptor));
        let new=a.allocate(32,32).unwrap();
        assert_eq!(new.offset,descriptor.offset);
        assert_ne!(new.id,descriptor.id);
        assert!(!a.idle_except(reserved));
    }
    #[test]fn completed_release_matches_deferred_oracle(){
        let mut fast=Arena::new(32768).unwrap();
        let mut baseline=Arena::new(32768).unwrap();
        let mut live=Vec::new();let mut seed=39u32;
        for tick in 1..=8192u64{
            seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if !live.is_empty()&&seed%3==0{
                let index=seed as usize%live.len();
                let a:Allocation=live.swap_remove(index);
                fast.release_completed(a.id,tick).unwrap();
                baseline.retire(a.id,tick).unwrap();
                baseline.collect(tick,|_|{}).unwrap();
                assert!(fast.resolve(a.id).is_err());
                assert!(fast.release_completed(a.id,tick).is_err());
            }else{
                let size=1+(seed>>16) as u64%512;
                let align=1u64<<((seed>>8)%10);
                let a=fast.allocate(size,align).ok();
                let b=baseline.allocate(size,align).ok();
                assert_eq!(a,b);
                if let Some(a)=a{live.push(a);}
            }
            assert_eq!(fast.free,baseline.free);
            assert_eq!(fast.by_size,baseline.by_size);
            assert_eq!(fast.live,baseline.live);
            assert_eq!(fast.completed,baseline.completed);
        }
    }
    #[test]fn completed_release_rejects_pending_and_regressed_timeline(){
        let mut a=Arena::new(128).unwrap();
        let x=a.allocate(64,1).unwrap();
        let y=a.allocate(64,1).unwrap();
        a.retire(x.id,3).unwrap();
        assert!(a.release_completed(y.id,3).is_err());
        assert_eq!(a.resolve(y.id).unwrap(),y);
        assert!(a.allocate(1,1).is_err());
        assert_eq!(a.collect(3,|r|assert_eq!(r,x)).unwrap(),1);
        assert!(a.release_completed(y.id,2).is_err());
        assert_eq!(a.resolve(y.id).unwrap(),y);
        a.release_completed(y.id,3).unwrap();
        assert_eq!(a.allocate(128,1).unwrap().offset,0);
    }
    #[test]fn best_fit_preserves_large_extent(){
        let mut a=Arena::new(1024).unwrap();
        let large=a.allocate(256,1).unwrap();
        let guard=a.allocate(64,1).unwrap();
        let small=a.allocate(64,1).unwrap();
        let tail=a.allocate(640,1).unwrap();
        a.retire(large.id,1).unwrap();a.retire(small.id,1).unwrap();a.collect(1,|_|{}).unwrap();
        let x=a.allocate(64,1).unwrap();
        assert_eq!(x.offset,small.offset);
        assert_eq!(a.allocate(256,1).unwrap().offset,large.offset);
        assert!(a.resolve(guard.id).is_ok()&&a.resolve(tail.id).is_ok());
    }
    #[test]fn fragmented_index_matches_extent_oracle(){
        let mut a=Arena::new(16384).unwrap();
        let mut active=Vec::new();let mut seed=17u32;
        for tick in 1..=4096u64{
            seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if !active.is_empty()&&seed%3==0{
                let i=seed as usize%active.len();
                let x:Allocation=active.swap_remove(i);
                a.retire(x.id,tick).unwrap();a.collect(tick,|_|{}).unwrap();
            }else{
                let size=1+(seed>>16) as u64%256;
                let align=1u64<<((seed>>8)%7);
                let expected=a.free.iter().filter_map(|(&base,&len)|{
                    let off=(base+align-1)&!(align-1);
                    (off+size<=base+len).then_some((len,base,off))
                }).min();
                match (expected,a.allocate(size,align)){
                    (Some((_,_,off)),Ok(x))=>{assert_eq!(x.offset,off);active.push(x);},
                    (None,Err(_))=>{},_=>panic!("allocator index mismatch"),
                }
            }
            assert_eq!(a.by_size,a.free.iter().map(|(&b,&n)|(n,b)).collect());
            let mut extents:Vec<_>=a.free.iter().map(|(&b,&n)|(b,n)).collect();
            extents.extend(active.iter().map(|x|(x.offset,x.size)));
            extents.sort_unstable();let mut end=0;
            for (base,len) in extents{assert_eq!(base,end);end+=len;}
            assert_eq!(end,16384);
        }
    }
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
