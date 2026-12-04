// SPDX-License-Identifier: GPL-3.0-only
//! Pending single-queue accesses to canonical physical memory ranges.
//! Unknown access (including unreflected device pointers) is a global
//! dependency. Tickets become complete only from actual semaphore evidence.
use std::collections::VecDeque;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct Access{pub backing:u64,pub start:u64,pub end:u64,pub write:bool}
impl Access{
    pub(crate) fn new(backing:u64,start:u64,bytes:u64,write:bool)->Option<Self>{
        if bytes==0||backing==0{return None;}
        Some(Self{backing,start,end:start.checked_add(bytes)?,write})
    }
    fn conflicts(self,other:Self)->bool{
        self.backing==other.backing&&self.start<other.end&&other.start<self.end&&(self.write||other.write)
    }
}
// Each access list is sorted on publication. Sweep independently over
// writes of A vs all of B and writes of B vs all of A.
pub(crate) fn overlap(a:&[Access],b:&[Access])->bool{
    fn sweep(a:&[Access],b:&[Access])->bool{
        let mut j=0;
        for x in a.iter().filter(|x|x.write){
            while j<b.len()&&(b[j].backing<x.backing||
                (b[j].backing==x.backing&&b[j].end<=x.start)){j+=1;}
            if j<b.len()&&x.conflicts(b[j]){return true;}
        }
        false
    }
    sweep(a,b)||sweep(b,a)
}
#[derive(Default)]
pub(crate) struct PendingAccesses{
    entries:VecDeque<(u64,Option<Vec<Access>>)>,
}
impl PendingAccesses{
    pub(crate) fn reserve(&mut self)->Result<(),std::collections::TryReserveError>{self.entries.try_reserve(1)}
    pub(crate) fn issued(&mut self,ticket:u64,access:Option<Vec<Access>>){
        debug_assert!(self.entries.back().is_none_or(|(n,_)|*n<ticket));
        self.entries.push_back((ticket,access));
    }
    pub(crate) fn retire(&mut self,completed:u64){
        while self.entries.front().is_some_and(|(n,_)|*n<=completed){self.entries.pop_front();}
    }
    // A bounded submission-ring graph: one edge per earlier conflicting
    // ticket, including unknown/global accesses. The current backend
    // still enforces a total GPU order; these edges describe actual hazards.
    pub(crate) fn dependency_count(&self,next:Option<&[Access]>)->(usize,bool){
        let count=self.entries.iter().filter(|(_,previous)|match (previous.as_deref(),next){
            (Some(a),Some(b))=>overlap(a,b),
            _=>true,
        }).count();
        (count,next.is_none())
    }
    pub(crate) fn conflict(&self,access:Access)->Option<u64>{
        self.entries.iter().rev().find_map(|(n,items)|
            items.as_ref().is_none_or(|items|items.iter().any(|a|a.conflicts(access))).then_some(*n))
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn a(id:u64,start:u64,n:u64,write:bool)->Access{Access::new(id,start,n,write).unwrap()}
    #[test]fn ranges_read_read_and_unknown(){
        let mut h=PendingAccesses::default();
        h.issued(2,Some(vec![a(1,0,16,false),a(2,32,16,true)]));
        assert_eq!(h.conflict(a(1,0,16,false)),None);
        assert_eq!(h.conflict(a(1,0,16,true)),Some(2));
        assert_eq!(h.conflict(a(2,0,32,true)),None);
        assert_eq!(h.conflict(a(2,31,2,false)),Some(2));
        assert_eq!(h.conflict(a(3,0,64,true)),None);
        h.issued(3,Some(vec![a(2,32,8,false)]));
        assert_eq!(h.conflict(a(2,32,4,true)),Some(3));
        assert_eq!(h.conflict(a(2,32,4,false)),Some(2));
        h.issued(4,None);
        assert_eq!(h.conflict(a(99,0,4,false)),Some(4));
        h.retire(3);assert_eq!(h.conflict(a(2,32,4,true)),Some(4));
        h.retire(4);assert_eq!(h.conflict(a(2,32,4,true)),None);
        assert!(Access::new(1,u64::MAX,1,true).is_none());
        assert!(Access::new(1,0,0,false).is_none());
    }
    #[test]fn differential_conflict_matrix(){
        for start in 0..8{for end in start+1..=8{for write in [false,true]{
            let mut h=PendingAccesses::default();
            h.issued(1,Some(vec![a(1,start,end-start,write)]));
            for x in 0..8{for y in x+1..=8{for w in [false,true]{
                let overlap=(x..y).any(|p|(start..end).contains(&p));
                assert_eq!(h.conflict(a(1,x,y-x,w)),(overlap&&(w||write)).then_some(1));
            }}}
        }}}
    }
}

#[cfg(test)]
mod graph_tests{
    use super::*;
    #[test]fn indexed_edges_match_pairwise_oracle(){
        let mut seed=31u64;
        for _ in 0..2048{
            let mut make=||{
                let mut out=Vec::new();
                for _ in 0..16{
                    seed=seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    out.push(Access::new(1+(seed>>32)%3,(seed>>40)%64,1+(seed>>48)%24,seed>>63!=0).unwrap());
                }
                out.sort_unstable_by_key(|a|(a.backing,a.start,a.end));out
            };
            let a=make();let b=make();
            assert_eq!(overlap(&a,&b),a.iter().any(|x|b.iter().any(|y|x.conflicts(*y))));
            let mut h=PendingAccesses::default();
            let expected=usize::from(overlap(&a,&b));
            h.issued(1,Some(a));h.issued(2,None);
            assert_eq!(h.dependency_count(Some(&b)),(expected+1,false));
            assert_eq!(h.dependency_count(None),(2,true));
        }
    }
}
