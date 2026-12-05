// SPDX-License-Identifier: GPL-3.0-only
//! Narrow dead initialization reduction for validated logical SPIR-V.
//! A direct push load and its sole local store can be removed only when
//! the cell has no overlapping read, or all paths from the store reach
//! an overwrite or end of its lifetime before a possible observation.
//! Dynamic indexing, escaped pointers,
//! memory access operands and unsupported aliases preserve the original.
use std::collections::{BTreeMap,BTreeSet};
use crate::Result;

#[derive(Clone,Debug)]
struct Cell{root:u32,storage:u32,path:Vec<u32>}
impl Cell{
    fn overlaps(&self,other:&Self)->bool{
        self.root==other.root&&(self.path.starts_with(&other.path)||other.path.starts_with(&self.path))
    }
    fn covers(&self,other:&Self)->bool{
        self.root==other.root&&other.path.starts_with(&self.path)
    }
}
#[derive(Clone,Copy)]
struct Inst{at:usize,n:usize,op:u32,block:u32}
#[derive(Clone)]
struct Access{index:usize,cell:Cell,write:bool}
#[derive(Clone,Copy)]
struct Block{first:usize,end:usize,function:u32}
struct ControlFlow{
    blocks:BTreeMap<u32,Block>,
    entry_points:BTreeSet<u32>,
}
impl ControlFlow{
    fn new(words:&[u32],insts:&[Inst])->Self{
        let mut blocks=BTreeMap::<u32,Block>::new();
        let mut entry_points=BTreeSet::new();let mut function=0;
        for (i,inst) in insts.iter().enumerate(){
            let a=&words[inst.at..inst.at+inst.n];
            match inst.op{
                15 if inst.n>=4=>{entry_points.insert(a[2]);},
                54 if inst.n==5=>function=a[2],
                56=>function=0,
                248 if inst.n==2&&function!=0=>{blocks.insert(a[1],Block{first:i,end:i+1,function});},
                _=>{if let Some(b)=blocks.get_mut(&inst.block){b.end=i+1;}},
            }
        }
        Self{blocks,entry_points}
    }
    /// Prove absence of observations along every reachable path until a
    /// covering store or end of lifetime. A visited full-block entry can
    /// be skipped: its suffix is identical on each visit while this value
    /// remains live. The first, partial block is visited separately.
    /// No assumptions about branch predicates, loop bounds or call effects.
    fn overwritten_before_read(&self,words:&[u32],insts:&[Inst],accesses:&[Access],
        calls:&BTreeSet<usize>,index:usize,cell:&Cell,budget:&mut usize)->bool{
        let initial=insts[index].block;
        let Some(start)=self.blocks.get(&initial)else{return false;};
        let function=start.function;
        let end_is_dead=cell.storage==7||self.entry_points.contains(&function);
        let mut work=vec![(initial,index+1)];
        let mut visited=BTreeSet::new();
        while let Some((id,first))=work.pop(){
            if *budget==0{return false;}*budget-=1;
            let Some(b)=self.blocks.get(&id)else{return false;};
            if b.function!=function||first<b.first||first>b.end{return false;}
            if first==b.first&&!visited.insert(id){continue;}
            let mut limit=b.end;let mut killed=false;
            let at=accesses.partition_point(|a|a.index<first);
            for a in &accesses[at..]{
                if a.index>=b.end{break;}
                if *budget==0{return false;}*budget-=1;
                if !a.cell.overlaps(cell){continue;}
                if !a.write{return false;}
                if a.cell.covers(cell){limit=a.index;killed=true;break;}
            }
            // Even a function-local pointer may be used indirectly by
            // an unsupported operation. Calls remain a conservative barrier.
            if calls.range(first..limit).next().is_some(){return false;}
            if killed{continue;}
            let term=insts[b.end-1];
            let a=&words[term.at..term.at+term.n];
            match term.op{
                249 if term.n==2=>work.push((a[1],self.blocks.get(&a[1]).map_or(usize::MAX,|q|q.first))),
                250 if matches!(term.n,4|6)=>{
                    for &target in &a[2..4]{work.push((target,self.blocks.get(&target).map_or(usize::MAX,|q|q.first)));}
                },
                251 if term.n>=3=>{
                    // Switch literals can be 32 or 64 bits. On validated
                    // modules every real case target is a block label.
                    // Including literal/label collisions only adds paths.
                    if !self.blocks.get(&a[2]).is_some_and(|q|q.function==function){return false;}
                    let mut targets=BTreeSet::new();
                    for &target in &a[2..]{
                        if *budget==0{return false;}*budget-=1;
                        if let Some(q)=self.blocks.get(&target){
                            if q.function==function&&targets.insert(target){work.push((target,q.first));}
                        }
                    }
                },
                252|4416 if term.n==1=>{}, // invocation termination
                253 if term.n==1&&end_is_dead=>{},
                254 if term.n==2&&end_is_dead=>{},
                // Unknown terminators and private-memory return to caller
                // cannot establish that the previous value is dead.
                _=>return false,
            }
        }
        true
    }
}
pub(crate) fn remove_dead_initialization(words:&[u32])->Result<(Vec<u32>,usize)>{
    // The calling package path independently validates before and after.
    // These limits also keep this analysis bounded on malformed input.
    if words.len()<5||words.len()>262144||words[0]!=0x07230203||
        words[3]==0||words[3]>1048576{return Err("argument liveness header".into());}
    let mut insts=Vec::new();let mut at=5;let mut block=0;
    let mut ints=BTreeSet::new();let mut constants=BTreeMap::new();
    while at<words.len(){
        let n=(words[at]>>16) as usize;let op=words[at]&65535;
        if n==0||n>words.len()-at{return Err("argument liveness extent".into());}
        let a=&words[at..at+n];
        if op==248&&n==2{block=a[1];}
        if op==54||op==56{block=0;}
        insts.push(Inst{at,n,op,block});
        match op{
            // Group decorations and volatile/coherent member decorations
            // can affect memory through declarations preceding variables.
            // Retain the entire original module for these rare cases.
            73..=75=>return Ok((words.to_vec(),0)),
            72 if n>=4&&matches!(a[3],21|23)=>return Ok((words.to_vec(),0)),
            21 if n==4&&a[2]==32=>{ints.insert(a[1]);},
            43 if n==4&&ints.contains(&a[1])=>{constants.insert(a[2],a[3]);},
            46 if n==3&&ints.contains(&a[1])=>{constants.insert(a[2],0);},
            _=>{},
        }
        at+=n;
    }
    let mut cells=BTreeMap::<u32,Cell>::new();
    let mut escaped=BTreeSet::new();
    let mut access=BTreeMap::<u32,Vec<Access>>::new();
    let mut push_loads=BTreeMap::<u32,usize>::new();
    let mut stores=Vec::<(usize,u32,Cell)>::new();
    for (i,inst) in insts.iter().enumerate(){
        let a=&words[inst.at..inst.at+inst.n];
        match inst.op{
            59 if inst.n>=4&&matches!(a[3],6|7|9)=>{
                cells.insert(a[2],Cell{root:a[2],storage:a[3],path:Vec::new()});
                for v in &a[4..]{if let Some(c)=cells.get(v){escaped.insert(c.root);}}
            },
            65|66 if inst.n>=5&&cells.contains_key(&a[3])=>{
                let mut c=cells[&a[3]].clone();
                if c.path.len()+inst.n-4>16{escaped.insert(c.root);continue;}
                let mut exact=true;
                for v in &a[4..]{
                    if let Some(k)=constants.get(v){c.path.push(*k);}else{exact=false;break;}
                }
                if exact{cells.insert(a[2],c);}else{escaped.insert(c.root);}
            },
            61 if inst.n>=4&&cells.contains_key(&a[3])=>{
                let c=cells[&a[3]].clone();
                if inst.n!=4{escaped.insert(c.root);}
                if c.storage==9&&inst.n==4{push_loads.insert(a[2],i);}
                if matches!(c.storage,6|7){
                    access.entry(c.root).or_default().push(Access{index:i,cell:c,write:false});
                }
            },
            62 if inst.n>=3&&cells.contains_key(&a[1])=>{
                let c=cells[&a[1]].clone();
                if inst.n!=3{escaped.insert(c.root);}
                if let Some(value)=cells.get(&a[2]){escaped.insert(value.root);}
                if matches!(c.storage,6|7){
                    access.entry(c.root).or_default().push(Access{index:i,cell:c.clone(),write:true});
                    if inst.n==3&&inst.block!=0{
                        stores.push((i,a[2],c));
                    }
                }
            },
            // Names and entry-point interface declarations are not pointer
            // escapes. Decorations other than these are conservatively
            // considered possible alias/volatile declarations.
            5|6|15=>{},
            _=>{
                for v in &a[1..]{if let Some(c)=cells.get(v){escaped.insert(c.root);}}
            },
        }
    }
    // Resolve all pointer uses AFTER collecting the full ID inventory.
    // Decorations are normally before definitions; Phi backedges and
    // other permitted forward references must also count as escapes.
    for inst in &insts{
        let a=&words[inst.at..inst.at+inst.n];
        for (j,v) in a.iter().enumerate().skip(1){
            let Some(c)=cells.get(v)else{continue;};
            let ordinary=match inst.op{
                5|6|15=>true, // debug names / entry-point interface
                59=>j==2&&inst.n>=4&&a[2]==c.root,
                65|66=>(j==2&&cells.contains_key(&a[3]))||j==3,
                61=>j==3&&inst.n==4,
                62=>j==1&&inst.n==3,
                _=>false,
            };
            if !ordinary{escaped.insert(c.root);}
        }
    }
    // Count all operand occurrences (including literal collisions and debug
    // references). Such false positives only prevent a reduction.
    let mut uses=BTreeMap::<u32,usize>::new();
    for inst in &insts{
        for v in &words[inst.at+1..inst.at+inst.n]{
            if push_loads.contains_key(v){*uses.entry(*v).or_default()+=1;}
        }
    }
    let calls:BTreeSet<_>=insts.iter().enumerate().filter_map(|(i,x)|(x.op==57).then_some(i)).collect();
    let cfg=ControlFlow::new(words,&insts);
    let mut remove=BTreeSet::new();let mut examined=0;let mut cfg_budget=2_000_000;
    for (index,value,cell) in stores{
        let Some(&load)=push_loads.get(&value)else{continue;};
        if examined>=128{break;}examined+=1;
        let source=&cells[&words[insts[load].at+3]];
        if uses.get(&value)!=Some(&2)||load>=index||escaped.contains(&cell.root)||
            escaped.contains(&source.root){continue;}
        let accesses=&access[&cell.root];
        // No read anywhere includes reads by other functions/loops.
        // Otherwise independently prove the old value dead on every path.
        let never_read=!accesses.iter().any(|a|!a.write&&a.cell.overlaps(&cell));
        let overwritten=!never_read&&cfg.overwritten_before_read(words,&insts,accesses,&calls,index,&cell,&mut cfg_budget);
        if never_read||overwritten{
            remove.insert(index);remove.insert(load);
        }
    }
    let mut out=words[..5].to_vec();
    for (i,inst) in insts.iter().enumerate(){
        if !remove.contains(&i){out.extend_from_slice(&words[inst.at..inst.at+inst.n]);}
    }
    Ok((out,remove.len()/2))
}
#[cfg(test)]
mod tests{
    use super::*;
    fn op(w:&mut Vec<u32>,code:u32,a:&[u32]){w.push(((a.len() as u32+1)<<16)|code);w.extend_from_slice(a);}
    // Structural fixtures also mirror translator array indexing. The
    // independently validated package path is the execution boundary.
    fn base()->Vec<u32>{
        let mut w=vec![0x07230203,0x00010500,0,100,0];
        op(&mut w,14,&[0,1]);op(&mut w,15,&[4,90,u32::from_le_bytes(*b"main"),0]);
        op(&mut w,21,&[1,32,0]);op(&mut w,43,&[1,2,32]);op(&mut w,43,&[1,3,0]);
        op(&mut w,43,&[1,4,7]);op(&mut w,43,&[1,5,8]);
        op(&mut w,28,&[6,1,2]);op(&mut w,71,&[6,6,4]);op(&mut w,30,&[7,6]);
        op(&mut w,71,&[7,2]);op(&mut w,72,&[7,0,35,0]);
        op(&mut w,32,&[8,9,7]);op(&mut w,32,&[9,9,1]);op(&mut w,59,&[8,10,9]);
        op(&mut w,32,&[11,7,6]);op(&mut w,32,&[12,7,1]);
        op(&mut w,54,&[80,90,0,81]);op(&mut w,248,&[91]);op(&mut w,59,&[11,13,7]);
        op(&mut w,65,&[9,20,10,3,4]);op(&mut w,61,&[1,21,20]);
        op(&mut w,65,&[12,22,13,4]);op(&mut w,62,&[22,21]);
        op(&mut w,65,&[9,23,10,3,5]);op(&mut w,61,&[1,24,23]);
        op(&mut w,65,&[12,25,13,5]);op(&mut w,62,&[25,24]);
        w
    }
    fn finish(mut w:Vec<u32>)->Vec<u32>{op(&mut w,253,&[]);op(&mut w,56,&[]);w}
    fn check(w:Vec<u32>,removed:usize,mask:u64){
        let w=finish(w);let (r,n)=remove_dead_initialization(&w).unwrap();
        assert_eq!(n,removed);
        assert_eq!(crate::shader_reflection::graphics_argument_reads(&r,4).unwrap().mask,mask);
    }
    #[test]fn removes_only_unobserved_cells(){
        let mut w=base();op(&mut w,61,&[1,26,25]);check(w,1,1<<8);
        let mut w=base();op(&mut w,61,&[1,26,22]);op(&mut w,61,&[1,27,25]);check(w,0,(1<<7)|(1<<8));
        let mut w=base();op(&mut w,62,&[22,3]);op(&mut w,61,&[1,26,22]);op(&mut w,61,&[1,27,25]);check(w,1,1<<8);
    }
    #[test]fn cross_block_overwrites_and_branches(){
        // All branches overwrite word 7 before the merge reads it.
        let mut w=base();op(&mut w,250,&[60,92,93]);
        op(&mut w,248,&[92]);op(&mut w,62,&[22,3]);op(&mut w,249,&[94]);
        op(&mut w,248,&[93]);op(&mut w,62,&[22,5]);op(&mut w,249,&[94]);
        op(&mut w,248,&[94]);op(&mut w,61,&[1,26,22]);op(&mut w,61,&[1,27,25]);
        check(w,1,1<<8);
        // A single bypass path must retain the original value.
        let mut w=base();op(&mut w,250,&[60,92,93]);
        op(&mut w,248,&[92]);op(&mut w,62,&[22,3]);op(&mut w,249,&[94]);
        op(&mut w,248,&[93]);op(&mut w,249,&[94]);
        op(&mut w,248,&[94]);op(&mut w,61,&[1,26,22]);op(&mut w,61,&[1,27,25]);
        check(w,0,(1<<7)|(1<<8));
        // A loop may iterate zero times: read at exit remains live.
        let mut w=base();op(&mut w,249,&[92]);op(&mut w,248,&[92]);op(&mut w,250,&[60,93,94]);
        op(&mut w,248,&[93]);op(&mut w,62,&[22,3]);op(&mut w,249,&[92]);
        op(&mut w,248,&[94]);op(&mut w,61,&[1,26,22]);op(&mut w,61,&[1,27,25]);
        check(w,0,(1<<7)|(1<<8));
        // Mandatory pre-loop overwrite makes the original dead.
        let mut w=base();op(&mut w,249,&[92]);op(&mut w,248,&[92]);op(&mut w,62,&[22,3]);op(&mut w,249,&[93]);
        op(&mut w,248,&[93]);op(&mut w,250,&[60,93,94]);op(&mut w,248,&[94]);
        op(&mut w,61,&[1,26,22]);op(&mut w,61,&[1,27,25]);check(w,1,1<<8);
        // Switch follows default AND every possible case.
        let mut w=base();op(&mut w,251,&[60,92,7,93]);op(&mut w,248,&[92]);op(&mut w,62,&[22,3]);op(&mut w,249,&[94]);
        op(&mut w,248,&[93]);op(&mut w,249,&[94]);op(&mut w,248,&[94]);
        op(&mut w,61,&[1,26,22]);op(&mut w,61,&[1,27,25]);check(w,0,(1<<7)|(1<<8));
        // Unresolved call before overwrite is an observation barrier.
        let mut w=base();op(&mut w,57,&[80,26,95]);op(&mut w,62,&[22,3]);
        op(&mut w,61,&[1,27,22]);op(&mut w,61,&[1,28,25]);check(w,0,(1<<7)|(1<<8));
    }
    #[test]fn conservatively_preserves_dynamic_and_escaping_memory(){
        let mut w=base();op(&mut w,65,&[12,26,13,50]);op(&mut w,61,&[1,27,26]);check(w,0,(1<<7)|(1<<8));
        let mut w=base();op(&mut w,57,&[80,26,92,13]);check(w,0,(1<<7)|(1<<8));
        let mut w=base();op(&mut w,61,&[1,26,22,1]);check(w,0,(1<<7)|(1<<8));
        // Normal SPIR-V decorations precede pointer definitions.
        let mut w=base();let mut d=Vec::new();op(&mut d,71,&[13,21]);
        w.splice(5..5,d);check(w,0,(1<<7)|(1<<8));
        let mut w=base();let mut d=Vec::new();op(&mut d,71,&[10,21]);
        w.splice(5..5,d);check(w,0,(1<<7)|(1<<8));
        // A forward pointer reference must block reduction just as a
        // normal escaped pointer does, regardless of textual order.
        let mut w=base();let mut i=5;
        while w[i]&65535!=65{i+=(w[i]>>16) as usize;}
        let mut phi=Vec::new();op(&mut phi,245,&[12,40,22,91]);
        w.splice(i..i,phi);check(w,0,(1<<7)|(1<<8));
        let mut w=base();op(&mut w,249,&[92]);op(&mut w,248,&[92]);op(&mut w,62,&[22,3]);
        op(&mut w,61,&[1,26,22]);op(&mut w,61,&[1,27,25]);check(w,1,1<<8);
    }
}
