// SPDX-License-Identifier: GPL-3.0-only
//! V04: bounded recorded command-list IR, state validation and deterministic
//! single-queue replay into native Vulkan wire. This is not a COM ABI.
//! All object identities belong to one stream/device; no pointers are accepted.
use crate::{runtime,shader::ScalarAdd,Result};
use std::collections::{BTreeMap,BTreeSet};
use std::fmt;
pub const MAGIC:u32=0x5748434c;
pub const MAX_INPUT:usize=12+512*32;
const MAX_RECORDS:usize=512;
pub const COMMON:u32=0;
pub const RTV:u32=4;
pub const UAV:u32=8;
pub const SRV:u32=64;
pub const VERTEX:u32=1;
pub const COPY_DST:u32=1024;
pub const COPY_SRC:u32=2048;
fn state_ok(s:u32)->bool{matches!(s,COMMON|RTV|UAV|SRV|VERTEX|COPY_DST|COPY_SRC)}
type Words=[u32;8];

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Resource{backing:u32,offset:u32,size:u32,state:u32}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct View{resource:u32,offset:u32,size:u32,width:u32,height:u32}
#[derive(Clone,Copy,Debug)]
enum Pipeline{Scalar(u32,u32),Translated(u32),Solid,Raster,Sampled,StateDraw(u32),TranslatedGraphics(bool),VertexGraphics,BindlessGraphics(u32),MeshGraphics,DepthGraphics(u32),MsaaGraphics(u32)}
#[derive(Debug)]
struct Heap{kind:u32,count:u32,views:BTreeMap<u32,View>}
#[derive(Debug,Default)]
struct Allocator{generation:u64,open:Option<u32>,last_submit:u64}
#[derive(Debug,Default)]
struct Fence{signals:BTreeMap<u64,u64>,last:u64}
#[derive(Clone,Debug)]
enum Record{
    Transition(u32,u32,u32),SplitBegin(u32,u32,u32),SplitEnd(u32,u32,u32),Uav(u32),Alias(u32,u32),
    Fill(u32,u32,u32,u32),Upload(u32,u32,u32,u32),Copy(u32,u32,u32,u32,u32),
    AddressAdd(u32,u32,u32,u32,u32,u32),
    Dispatch{pipeline:Pipeline,heap:u32,slot:u32,groups:u32},
    Draw{view:View,color:u32},
    Raster{view:View},
    Image(Words),
}
#[derive(Debug,Default)]
struct List{
    allocator:u32,generation:u64,open:bool,last_submit:u64,
    root:u32,pipeline:Option<Pipeline>,heap:Option<u32>,table:Option<u32>,
    rtv:Option<View>,color:Option<u32>,records:Vec<Record>,
}
impl List{
    fn new(allocator:u32,generation:u64)->Self{
        Self{allocator,generation,open:true,..Self::default()}
    }
}
#[derive(Debug,Default)]
pub struct Stats{
    pub submissions:usize,pub commands:usize,pub host_waits:usize,pub queue_waits:usize,
    pub fence_signals:usize,pub allocator_resets:usize,pub list_resets:usize,
    pub gpu_resolves:usize,pub cpu_snapshots:usize,pub translated:usize,pub alias_barriers:usize,
}
impl fmt::Display for Stats{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        write!(f,"submissions={} commands={} host_waits={} queue_waits={} fence_signals={} allocator_resets={} list_resets={} gpu_resolves={} cpu_snapshots={} translated={} alias_barriers={}",
            self.submissions,self.commands,self.host_waits,self.queue_waits,self.fence_signals,
            self.allocator_resets,self.list_resets,self.gpu_resolves,self.cpu_snapshots,self.translated,self.alias_barriers)
    }
}
#[derive(Debug)]
pub struct Lowered{pub wire:Vec<u8>,pub stats:Stats}
#[derive(Default)]
struct Stream{
    resources:BTreeMap<u32,Resource>,active:BTreeSet<u32>,
    images:BTreeMap<u32,crate::texture::ImageDesc>,
    xg_layouts:BTreeMap<u32,u32>,
    pending:BTreeMap<u32,(u32,u32)>,descriptor_uses:BTreeMap<(u32,u32),u64>,
    heaps:BTreeMap<u32,Heap>,pipelines:BTreeMap<u32,Pipeline>,allocators:BTreeMap<u32,Allocator>,
    lists:BTreeMap<u32,List>,fences:BTreeMap<u32,Fence>,
    wire:Vec<Words>,reads:Vec<Words>,submitted:u64,completed:u64,stats:Stats,
}
fn fresh<T>(map:&BTreeMap<u32,T>,id:u32)->Result<()>{
    if id==0 || map.contains_key(&id){return Err("duplicate or null object identity".into());}Ok(())
}
impl Stream{
    fn resource(&self,id:u32)->Result<Resource>{self.resources.get(&id).copied().ok_or_else(||"unknown resource".into())}
    fn range(&self,id:u32,offset:u32,size:u32)->Result<Resource>{
        let r=self.resource(id)?;
        if size==0 || offset%4!=0 || size%4!=0 || offset.checked_add(size).ok_or("resource range overflow")?>r.size{
            return Err("resource range out of bounds or unaligned".into());
        }
        Ok(r)
    }
    fn overlaps(a:Resource,b:Resource)->bool{
        a.backing==b.backing && (a.offset as u64)<b.offset as u64+b.size as u64 &&
            (b.offset as u64)<a.offset as u64+a.size as u64
    }
    fn activate(&mut self,id:u32)->Result<()>{
        let r=self.resource(id)?;
        for &pending in self.pending.keys(){if Self::overlaps(r,self.resource(pending)?){return Err("resource has pending split transition".into());}}
        for &other in &self.active{
            if other!=id && Self::overlaps(r,self.resource(other)?){
                return Err("overlapping alias requires alias barrier".into());
            }
        }
        self.active.insert(id);Ok(())
    }
    fn access(&mut self,id:u32,offset:u32,size:u32,state:u32)->Result<()>{
        let r=self.range(id,offset,size)?;
        if r.state!=state{return Err(format!("resource state mismatch id={id} have={} want={state}",r.state));}
        self.activate(id)
    }
    fn append(&mut self,record:Words)->Result<()>{
        if self.wire.len()>=256{return Err("lowered command limit".into());}
        self.wire.push(record);Ok(())
    }
    fn work(&mut self,record:Words)->Result<()>{self.append(record)?;self.stats.commands+=1;Ok(())}
    fn list(&mut self,id:u32)->Result<&mut List>{
        self.lists.get_mut(&id).filter(|l|l.open).ok_or_else(||"command list not recording".into())
    }
    fn record(&mut self,id:u32,record:Record)->Result<()>{
        let l=self.list(id)?;
        if l.records.len()>=256{return Err("list record limit".into());}
        l.records.push(record);Ok(())
    }
    fn open_list(&mut self,id:u32,allocator:u32,reset:bool)->Result<()>{
        if reset{
            let l=self.lists.get(&id).ok_or("unknown command list")?;
            if l.open{return Err("cannot reset an open list".into());}
            // Conservative lifetime rule for this one-queue batch transport.
            if l.last_submit>self.completed{return Err("list is in flight".into());}
        }else{fresh(&self.lists,id)?;}
        let a=self.allocators.get_mut(&allocator).ok_or("unknown command allocator")?;
        if a.open.is_some() || a.last_submit>self.completed{return Err("allocator recording or in flight".into());}
        a.open=Some(id);
        self.lists.insert(id,List::new(allocator,a.generation));
        if reset{self.stats.list_resets+=1;}Ok(())
    }
    fn close(&mut self,id:u32)->Result<()>{
        let l=self.list(id)?;
        if l.records.is_empty(){return Err("empty command list unsupported".into());}
        l.open=false;let allocator=l.allocator;
        let a=self.allocators.get_mut(&allocator).ok_or("missing allocator")?;
        if a.open!=Some(id){return Err("allocator ownership mismatch".into());}
        a.open=None;Ok(())
    }
    fn reset_allocator(&mut self,id:u32)->Result<()>{
        let a=self.allocators.get_mut(&id).ok_or("unknown allocator")?;
        if a.open.is_some() || a.last_submit>self.completed{return Err("allocator recording or in flight".into());}
        a.generation=a.generation.checked_add(1).ok_or("allocator generation exhausted")?;
        self.stats.allocator_resets+=1;Ok(())
    }
    fn view(&self,heap:u32,slot:u32,kind:u32)->Result<View>{
        let h=self.heaps.get(&heap).filter(|h|h.kind==kind).ok_or("descriptor heap kind mismatch")?;
        if slot>=h.count{return Err("descriptor slot out of range".into());}
        h.views.get(&slot).copied().ok_or_else(||"uninitialized descriptor".into())
    }
    fn write_view(&mut self,heap:u32,slot:u32,view:View)->Result<()>{
        if self.descriptor_uses.get(&(heap,slot)).copied().unwrap_or(0)>self.completed{
            return Err("shader-visible descriptor is in flight".into());
        }
        let h=self.heaps.get_mut(&heap).ok_or("unknown descriptor heap")?;
        if slot>=h.count{return Err("descriptor slot out of range".into());}
        h.views.insert(slot,view);Ok(())
    }
    fn barrier(&mut self,id:u32)->Result<()>{
        let size=self.resource(id)?.size;
        self.work([16,id,0,size,0,0,0,0])
    }
    fn replay(&mut self,rec:Record)->Result<()>{
        match rec{
            Record::Transition(id,before,after)=>{
                let r=self.resource(id)?;
                if r.state!=before || before==after || !state_ok(before) || !state_ok(after){
                    return Err("invalid transition before/after state".into());
                }
                self.activate(id)?;
                self.resources.get_mut(&id).unwrap().state=after;
                self.barrier(id)?;
            },
            Record::SplitBegin(id,before,after)=>{
                let r=self.resource(id)?;
                if r.state!=before || before==after || !state_ok(before) || !state_ok(after){
                    return Err("invalid split transition before/after state".into());
                }
                self.activate(id)?;
                self.pending.insert(id,(before,after));
                // Conservative full dependency at both halves, with no accesses
                // to the affected backing while the transition is pending.
                self.barrier(id)?;
            },
            Record::SplitEnd(id,before,after)=>{
                if self.pending.get(&id)!=Some(&(before,after)){return Err("unmatched split transition end".into());}
                self.pending.remove(&id);
                self.resources.get_mut(&id).ok_or("unknown resource")?.state=after;
                self.barrier(id)?;
            },
            Record::Uav(id)=>{
                let r=self.resource(id)?;
                self.access(id,0,r.size,UAV)?;
                self.barrier(id)?;
            },
            Record::Alias(old,new)=>{
                let a=self.resource(old)?;let b=self.resource(new)?;
                if old==new || a.state!=COMMON || b.state!=COMMON || !Self::overlaps(a,b) || !self.active.contains(&old){
                    return Err("invalid alias transition".into());
                }
                self.activate(old)?;
                self.active.remove(&old);self.activate(new)?;
                self.barrier(new)?;self.stats.alias_barriers+=1;
            },
            Record::Fill(id,off,size,value)=>{
                self.access(id,off,size,COPY_DST)?;self.work([10,id,off,size,value,0,0,0])?;
            },
            Record::Upload(id,off,size,seed)=>{
                self.access(id,off,size,COPY_DST)?;self.work([15,id,off,size,seed,0,0,0])?;
            },
            Record::Copy(src,so,dst,doff,size)=>{
                self.access(src,so,size,COPY_SRC)?;self.access(dst,doff,size,COPY_DST)?;
                self.work([11,src,so,dst,doff,size,0,0])?;
            },
            Record::AddressAdd(src,so,dst,doff,size,delta)=>{
                self.access(src,so,size,SRV)?;self.access(dst,doff,size,UAV)?;
                self.work([14,src,so,dst,doff,size,delta,0])?;
            },
            Record::Dispatch{pipeline,heap,slot,groups}=>{
                let v=self.view(heap,slot,1)?;
                self.access(v.resource,v.offset,v.size,UAV)?;
                match pipeline{
                    Pipeline::Scalar(a,b)=>{
                        if groups==0 || groups!=v.size/4{return Err("scalar dispatch group/view mismatch".into());}
                        self.work([12,v.resource,v.offset,v.size,a,b,0,0])?;
                    },
                    Pipeline::Translated(wave)=>{
                        if groups!=1 || v.size!=wave*4{return Err("translated dispatch group/view mismatch".into());}
                        self.work([19,v.resource,v.offset,wave,0,0,0,0])?;
                        self.stats.translated+=1;
                    },
                    Pipeline::Solid|Pipeline::Raster|Pipeline::Sampled|Pipeline::StateDraw(_)|Pipeline::TranslatedGraphics(_)|Pipeline::VertexGraphics|Pipeline::BindlessGraphics(_)|Pipeline::MeshGraphics|Pipeline::DepthGraphics(_)|Pipeline::MsaaGraphics(_)=>return Err("graphics pipeline used for dispatch".into()),
                }
                self.descriptor_uses.insert((heap,slot),self.submitted+1);
                self.stats.gpu_resolves+=1;
            },
            Record::Image(r)=>{
                // Image state/layout and initialization are validated by the
                // native wire decoder after ordered list replay.
                if matches!(r[0],23|25){
                    let (_,_,size)=self.images.get(&r[1]).ok_or("unknown image")?.transfer(r[2],r[6])?;
                    self.access(r[4],r[5],size,if r[0]==23{COPY_SRC}else{COPY_DST})?;
                }
                if r[0]==28{
                    let desc=*self.images.get(&r[1]).ok_or("unknown image")?;
                    let layout=*self.xg_layouts.get(&r[1]).ok_or("image has no XG layout")?;
                    let plane=crate::xg::plane(desc,layout)?;
                    if r[3]>=desc.layers{return Err("XG layer out of range".into());}
                    self.access(r[4],0,plane.size as u32,COPY_SRC)?;
                    self.access(r[5],0,desc.bytes(r[2])?,COPY_DST)?;
                }
                if r[0]==31{self.access(r[4],r[5],48,VERTEX)?;}
                self.work(r)?;
            },
            Record::Raster{view}=>{
                self.access(view.resource,view.offset,view.size,RTV)?;
                self.work([21,view.resource,view.offset,view.width,view.height,0,0,0])?;
            },
            Record::Draw{view,color}=>{
                self.access(view.resource,view.offset,view.size,RTV)?;
                self.work([13,view.resource,view.offset,view.width,view.height,color,0,0])?;
            },
        }
        Ok(())
    }
    fn execute(&mut self,id:u32)->Result<()>{self.execute_group(&[id])}
    fn execute_group(&mut self,ids:&[u32])->Result<()>{
        if ids.is_empty() || ids.iter().copied().collect::<BTreeSet<_>>().len()!=ids.len(){
            return Err("empty or duplicate command list group".into());
        }
        let mut batch=Vec::new();
        for &id in ids{
            let l=self.lists.get(&id).filter(|l|!l.open).ok_or("cannot execute open or unknown command list")?;
            if l.last_submit>self.completed{return Err("command list already in flight".into());}
            let a=self.allocators.get(&l.allocator).ok_or("missing command allocator")?;
            if a.generation!=l.generation{return Err("command list allocator generation stale".into());}
            batch.push((id,l.allocator,l.records.clone()));
        }
        for (_,_,records) in &batch{for rec in records{self.replay(rec.clone())?;}}
        self.append([17,0,0,0,0,0,0,0])?;
        self.submitted+=1;self.stats.submissions+=1;
        for (id,allocator,_) in batch{
            self.lists.get_mut(&id).unwrap().last_submit=self.submitted;
            self.allocators.get_mut(&allocator).unwrap().last_submit=self.submitted;
        }
        Ok(())
    }
    fn fence_serial(&self,id:u32,value:u64)->Result<u64>{
        let f=self.fences.get(&id).ok_or("unknown fence")?;
        if value==0{return Ok(0);}
        f.signals.range(value..).next().map(|(_,s)|*s).ok_or_else(||"unsatisfied fence wait".into())
    }
    fn event(&mut self,r:Words)->Result<()>{
        let [op,a,b,c,d,e,f,g]=r;let zero=|from:usize|r[from..].iter().all(|&x|x==0);
        if !self.reads.is_empty() && op!=40{return Err("event after terminal readback".into());}
        match op{
            1 if zero(3)=>{
                if self.submitted!=0{return Err("allocation topology frozen".into());}
                fresh(&self.resources,a)?;
                if b==0 || b%4!=0 || b as u64>runtime::BUDGET{return Err("invalid resource size".into());}
                self.resources.insert(a,Resource{backing:a,offset:0,size:b,state:COMMON});
                self.append([1,a,b,0,0,0,0,0])?;
            },
            2 if zero(5)=>{
                if self.submitted!=0{return Err("allocation topology frozen".into());}
                fresh(&self.resources,a)?;
                let p=self.range(b,c,d)?;
                self.resources.insert(a,Resource{backing:p.backing,offset:p.offset.checked_add(c).ok_or("alias offset overflow")?,size:d,state:COMMON});
                self.append([2,a,b,c,d,0,0,0])?;
            },
            3 if zero(2)=>{fresh(&self.allocators,a)?;self.allocators.insert(a,Allocator::default());},
            4 if zero(3)=>self.open_list(a,b,false)?,
            5 if zero(4)=>{
                fresh(&self.heaps,a)?;
                if !matches!(b,1|2) || c==0 || c>256{return Err("invalid descriptor heap".into());}
                self.heaps.insert(a,Heap{kind:b,count:c,views:BTreeMap::new()});
            },
            6 if zero(5)=>{
                fresh(&self.pipelines,a)?;
                let p=match b{
                    1=>{ScalarAdd::decode(&[c,d])?;Pipeline::Scalar(c,d)},
                    2 if c==0 && d==0=>Pipeline::Translated(32),
                    3 if c==0 && d==0=>Pipeline::Translated(64),
                    4 if c==0 && d==0=>Pipeline::Solid,
                    5 if c==0 && d==0=>Pipeline::Raster,
                    6 if c==0 && d==0=>Pipeline::Sampled,
                    7 if d==0=>{crate::texture::validate_draw_state(c)?;Pipeline::StateDraw(c)},
                    8 if c<=1 && d==0=>Pipeline::TranslatedGraphics(c==1),
                    9 if c==0 && d==0=>Pipeline::VertexGraphics,
                    10 if c<=2 && d==0=>Pipeline::BindlessGraphics(c),
                    11 if c==0 && d==0=>Pipeline::MeshGraphics,
                    12 if c<=15 && d==0=>Pipeline::DepthGraphics(c),
                    13 if (1..=15).contains(&c) && d==0=>Pipeline::MsaaGraphics(c),
                    _=>return Err("unsupported pipeline definition".into()),
                };
                self.pipelines.insert(a,p);
            },
            7=>{
                self.range(c,d,e)?;
                let h=self.heaps.get_mut(&a).ok_or("unknown descriptor heap")?;
                if b>=h.count{return Err("descriptor slot out of range".into());}
                let good=if h.kind==1{f==0 && g==0}else{
                    f>0 && g>0 && f<=2048 && g<=2048 && f.checked_mul(g).and_then(|n|n.checked_mul(4))==Some(e)
                };
                if !good{return Err("invalid descriptor shape".into());}
                self.write_view(a,b,View{resource:c,offset:d,size:e,width:f,height:g})?;
            },
            8 if zero(2)=>{fresh(&self.fences,a)?;self.fences.insert(a,Fence::default());},
            9 if zero(3) && matches!(b,1|2)=>{
                let l=self.list(a)?;if l.root!=b{l.table=None;l.color=None;}l.root=b;
            },
            10 if zero(3)=>{
                let p=*self.pipelines.get(&b).ok_or("unknown pipeline")?;self.list(a)?.pipeline=Some(p);
            },
            11 if zero(3)=>{
                if !self.heaps.get(&b).is_some_and(|h|h.kind==1){return Err("invalid shader-visible heap".into());}
                let l=self.list(a)?;if l.heap!=Some(b){l.table=None;}l.heap=Some(b);
            },
            12 if zero(3)=>{
                let l=self.list(a)?;if l.root!=1{return Err("compute root signature required".into());}
                let heap=l.heap.ok_or("descriptor heap not bound")?;
                if b>=self.heaps[&heap].count{return Err("descriptor table slot out of range".into());}
                self.list(a)?.table=Some(b);
            },
            13 if zero(4)=>{
                let view=self.view(b,c,2)?;self.list(a)?.rtv=Some(view);self.stats.cpu_snapshots+=1;
            },
            14 if zero(3)=>{
                let l=self.list(a)?;if l.root!=2{return Err("graphics root signature required".into());}l.color=Some(b);
            },
            15 if zero(6)=>{
                // Copy a contiguous descriptor range. Snapshot source first so
                // overlapping CPU copies have deterministic memmove semantics.
                let src=self.heaps.get(&a).ok_or("unknown source descriptor heap")?;
                let dst=self.heaps.get(&c).ok_or("unknown destination descriptor heap")?;
                if src.kind!=dst.kind || e==0 || b.checked_add(e).ok_or("descriptor range overflow")?>src.count ||
                    d.checked_add(e).ok_or("descriptor range overflow")?>dst.count{
                    return Err("descriptor copy range or heap kind mismatch".into());
                }
                let views=(0..e).map(|i|self.view(a,b+i,src.kind)).collect::<Result<Vec<_>>>()?;
                for i in 0..e{
                    if self.descriptor_uses.get(&(c,d+i)).copied().unwrap_or(0)>self.completed{
                        return Err("shader-visible descriptor is in flight".into());
                    }
                }
                for (i,v) in views.into_iter().enumerate(){self.write_view(c,d+i as u32,v)?;}
            },
            16 if zero(5)=>{self.resource(b)?;self.record(a,Record::SplitBegin(b,c,d))?;},
            17 if zero(5)=>{self.resource(b)?;self.record(a,Record::SplitEnd(b,c,d))?;},
            20 if zero(5)=>{self.resource(b)?;self.record(a,Record::Transition(b,c,d))?;},
            21 if zero(3)=>{self.resource(b)?;self.record(a,Record::Uav(b))?;},
            22 if zero(4)=>{self.resource(b)?;self.resource(c)?;self.record(a,Record::Alias(b,c))?;},
            23 if zero(6)=>{self.range(b,c,d)?;self.record(a,Record::Fill(b,c,d,e))?;},
            24 if zero(7)=>{self.range(b,c,f)?;self.range(d,e,f)?;self.record(a,Record::Copy(b,c,d,e,f))?;},
            25 if zero(5) && c==1 && d==1=>{
                let l=self.list(a)?;
                if l.root!=1{return Err("compute root signature required".into());}
                let p=l.pipeline.ok_or("compute pipeline not bound")?;
                if matches!(p,Pipeline::Solid|Pipeline::Raster|Pipeline::Sampled|Pipeline::StateDraw(_)|Pipeline::TranslatedGraphics(_)|Pipeline::VertexGraphics|Pipeline::BindlessGraphics(_)|Pipeline::MeshGraphics|Pipeline::DepthGraphics(_)|Pipeline::MsaaGraphics(_)){return Err("graphics pipeline used for dispatch".into());}
                let heap=l.heap.ok_or("descriptor heap not bound")?;let slot=l.table.ok_or("root table not bound")?;
                self.record(a,Record::Dispatch{pipeline:p,heap,slot,groups:b})?;
            },
            26 if zero(2)=>{
                let l=self.list(a)?;
                if l.root!=2 || !matches!(l.pipeline,Some(Pipeline::Solid)){return Err("graphics pipeline/root not bound".into());}
                let view=l.rtv.ok_or("render target not bound")?;let color=l.color.ok_or("root color not bound")?;
                self.record(a,Record::Draw{view,color})?;
            },
            27 if zero(6)=>{self.range(b,c,d)?;self.record(a,Record::Upload(b,c,d,e))?;},
            28=>{self.range(b,c,f)?;self.range(d,e,f)?;self.record(a,Record::AddressAdd(b,c,d,e,f,g))?;},
            29 if zero(2)=>{
                let l=self.list(a)?;
                if l.root!=2 || !matches!(l.pipeline,Some(Pipeline::Raster)){return Err("raster pipeline/root not bound".into());}
                let view=l.rtv.ok_or("render target not bound")?;
                self.record(a,Record::Raster{view})?;
            },
            30 if zero(2)=>self.close(a)?,
            31 if zero(2)=>self.execute(a)?,
            32 if zero(4)=>{
                let value=b as u64|((c as u64)<<32);
                let fence=self.fences.get_mut(&a).ok_or("unknown fence")?;
                if value<=fence.last || self.submitted==0{return Err("nonmonotonic fence or signal before submission".into());}
                fence.last=value;fence.signals.insert(value,self.submitted);self.stats.fence_signals+=1;
            },
            33 if zero(4)=>{
                self.fence_serial(a,b as u64|((c as u64)<<32))?;
                // All submits chain the same Vulkan timeline, so a prior
                // same-queue signal is ordered before subsequent execution.
                self.stats.queue_waits+=1;
            },
            34 if zero(4)=>{
                let serial=self.fence_serial(a,b as u64|((c as u64)<<32))?;
                if serial>self.completed{
                    if serial!=self.submitted{return Err("host wait must target latest submitted batch".into());}
                    self.append([18,0,0,0,0,0,0,0])?;
                    self.completed=serial;self.stats.host_waits+=1;
                }
            },
            35 if zero(2)=>self.reset_allocator(a)?,
            36 if zero(3)=>self.open_list(a,b,true)?,
            37 if (1..=6).contains(&a) && zero(2+a as usize)=>self.execute_group(&r[2..2+a as usize])?,
            41=>{
                if self.submitted!=0{return Err("allocation topology frozen".into());}
                fresh(&self.images,a)?;
                let desc=crate::texture::ImageDesc::with_format(b,c,d,e,crate::texture::Format::parse(f)?)?;
                if g!=0{crate::xg::plane(desc,g)?;self.xg_layouts.insert(a,g);}
                self.images.insert(a,desc);
                self.append([5,a,b,c,d,e,f,g])?;
            },
            42 if zero(7)=>self.record(a,Record::Image([22,b,c,d,e,f,0,0]))?,
            43=>self.record(a,Record::Image([23,b,c,d,e,f,g,0]))?,
            44 if zero(7)=>{
                let l=self.list(a)?;
                if l.root!=2 || !matches!(l.pipeline,Some(Pipeline::Solid)){return Err("image draw requires solid graphics pipeline/root".into());}
                self.record(a,Record::Image([24,b,c,d,e,f,0,0]))?;
            },
            45=>self.record(a,Record::Image([25,b,c,d,e,f,g,0]))?,
            46=>self.record(a,Record::Image([26,b,c,d,e,f,g,0]))?,
            47=>{
                let l=self.list(a)?;
                if l.root!=2 || !matches!(l.pipeline,Some(Pipeline::Sampled)){return Err("image sample requires sampled graphics pipeline/root".into());}
                self.record(a,Record::Image([27,b,c,d,e,f,g,0]))?;
            },
            48 if zero(7)=>self.record(a,Record::Image([28,b,c,d,e,f,0,0]))?,
            49=>{
                let l=self.list(a)?;
                if l.root!=2{return Err("graphics root signature required".into());}
                let state=match l.pipeline{Some(Pipeline::StateDraw(s))=>s,_=>return Err("configured graphics pipeline required".into())};
                self.record(a,Record::Image([29,b,c,d,e,f,g,state]))?;
            },
            50=>{
                let l=self.list(a)?;
                if l.root!=2{return Err("translated graphics pipeline/root required".into());}
                let smooth=match l.pipeline{Some(Pipeline::TranslatedGraphics(s))=>s,_=>return Err("translated graphics pipeline/root required".into())};
                self.record(a,Record::Image([30,b,c,d,e,f,g,smooth as u32]))?;
            },
            51=>{
                let l=self.list(a)?;
                if l.root!=2 || !matches!(l.pipeline,Some(Pipeline::VertexGraphics)){return Err("vertex graphics pipeline/root required".into());}
                self.record(a,Record::Image([31,b,c,d,e,f,g,0]))?;
            },
            52=>{
                let l=self.list(a)?;
                if l.root!=2{return Err("bindless graphics pipeline/root required".into());}
                let mode=match l.pipeline{Some(Pipeline::BindlessGraphics(m))=>m,_=>return Err("bindless graphics pipeline/root required".into())};
                self.record(a,Record::Image([32,b,c,d,e,f,g,mode]))?;
            },
            53=>{
                let l=self.list(a)?;
                if l.root!=2 || !matches!(l.pipeline,Some(Pipeline::MeshGraphics)){return Err("mesh graphics pipeline/root required".into());}
                self.record(a,Record::Image([33,b,c,d,e,f,g,0]))?;
            },
            55 if zero(7)=>{
                let l=self.list(a)?;
                if l.root!=2{return Err("multisample graphics pipeline/root required".into());}
                let mask=match l.pipeline{Some(Pipeline::MsaaGraphics(s))=>s,_=>return Err("multisample graphics pipeline/root required".into())};
                self.record(a,Record::Image([35,b,c,d,e,f,mask,0]))?;
            },
            54=>{
                let l=self.list(a)?;
                if l.root!=2{return Err("depth graphics pipeline/root required".into());}
                let state=match l.pipeline{Some(Pipeline::DepthGraphics(s))=>s,_=>return Err("depth graphics pipeline/root required".into())};
                self.record(a,Record::Image([34,b,c,d,e,f,g,state]))?;
            },
            40 if zero(4)=>{
                if self.submitted==0{return Err("readback before submission".into());}
                self.range(a,b,c)?;self.activate(a)?;
                if self.reads.len()>=256{return Err("readback count limit".into());}
                self.reads.push([20,a,b,c,0,0,0,0]);
            },
            _=>return Err(format!("unsupported or malformed command event {op}")),
        }
        Ok(())
    }
}
pub fn encode(events:&[Words])->Vec<u8>{
    let mut out=vec![MAGIC,1,events.len() as u32];
    for e in events{out.extend(e);}
    out.into_iter().flat_map(u32::to_le_bytes).collect()
}
pub fn lower(input:&[u8])->Result<Lowered>{
    if input.len()<12 || input.len()>MAX_INPUT || (input.len()-12)%32!=0{
        return Err("invalid command-stream size".into());
    }
    let w:Vec<u32>=input.chunks_exact(4).map(|p|u32::from_le_bytes(p.try_into().unwrap())).collect();
    if w[0]!=MAGIC || w[1]!=1 || w[2] as usize!=(w.len()-3)/8 || w[2] as usize>MAX_RECORDS{
        return Err("invalid command-stream header".into());
    }
    let mut s=Stream::default();
    for (i,e) in w[3..].chunks_exact(8).enumerate(){
        s.event(e.try_into().unwrap()).map_err(|e|format!("event {i}: {e}"))?;
    }
    if s.lists.values().any(|l|l.open){return Err("unfinished command list".into());}
    if !s.pending.is_empty(){return Err("unfinished split transition".into());}
    if s.submitted==0 || s.reads.is_empty() || s.wire.len()+s.reads.len()>256{
        return Err("empty or oversized execution/readback".into());
    }
    s.wire.extend(s.reads);
    let wire=runtime::encode(&s.wire);
    let p=runtime::decode(&wire)?;
    if p.submissions().len()!=s.stats.submissions || p.commands().len()!=s.stats.commands{
        return Err("command replay accounting mismatch".into());
    }
    Ok(Lowered{wire,stats:s.stats})
}
#[cfg(test)]
mod tests{
    use super::*;
    use crate::runtime::{Backend,Reference};
    fn p(e:&[Words])->Result<Lowered>{lower(&encode(e))}
    #[test]fn reset_lifetime_and_fence(){
        let mut s=Stream::default();
        for r in [[1,1,16,0,0,0,0,0],[3,1,0,0,0,0,0,0],[4,1,1,0,0,0,0,0],
            [8,1,0,0,0,0,0,0],[20,1,1,0,COPY_DST,0,0,0],[23,1,1,0,16,7,0,0],
            [30,1,0,0,0,0,0,0],[31,1,0,0,0,0,0,0],[32,1,7,0,0,0,0,0]]{s.event(r).unwrap();}
        assert!(s.reset_allocator(1).is_err());assert!(s.open_list(1,1,true).is_err());
        assert!(s.fence_serial(1,8).is_err());
        s.event([34,1,7,0,0,0,0,0]).unwrap();s.reset_allocator(1).unwrap();
        assert!(s.execute(1).is_err());
        s.open_list(1,1,true).unwrap();assert!(s.reset_allocator(1).is_err());
    }
    #[test]fn split_and_descriptor_lifetime(){
        let mut s=Stream::default();
        for r in [[1,1,16,0,0,0,0,0],[1,2,16,0,0,0,0,0],[5,1,1,2,0,0,0,0],[7,1,0,1,0,16,0,0],
            [15,1,0,1,1,1,0,0]]{s.event(r).unwrap();}
        assert_eq!(s.view(1,1,1).unwrap().resource,1);
        s.replay(Record::SplitBegin(1,COMMON,UAV)).unwrap();
        assert!(s.replay(Record::Fill(1,0,16,0)).is_err());
        assert!(s.replay(Record::SplitEnd(1,COMMON,SRV)).is_err());
        s.replay(Record::SplitEnd(1,COMMON,UAV)).unwrap();
        s.replay(Record::Dispatch{pipeline:Pipeline::Scalar(0x80008500,0xbf810000),heap:1,slot:1,groups:4}).unwrap();
        assert!(s.event([7,1,1,2,0,16,0,0]).is_err());
        assert!(s.event([15,1,0,1,1,1,0,0]).is_err());
        s.completed=1;s.event([7,1,1,2,0,16,0,0]).unwrap();
        assert_eq!(s.view(1,1,1).unwrap().resource,2);
    }
    #[test]fn descriptors_and_snapshot(){
        let e=[
            [1,1,16,0,0,0,0,0],[1,2,16,0,0,0,0,0],[3,1,0,0,0,0,0,0],
            [4,1,1,0,0,0,0,0],[5,1,1,1,0,0,0,0],[6,1,1,0x80008500,0xbf810000,0,0,0],
            [7,1,0,1,0,16,0,0],[9,1,1,0,0,0,0,0],[10,1,1,0,0,0,0,0],
            [11,1,1,0,0,0,0,0],[12,1,0,0,0,0,0,0],[20,1,2,0,UAV,0,0,0],
            [25,1,4,1,1,0,0,0],[30,1,0,0,0,0,0,0],[7,1,0,2,0,16,0,0],
            [31,1,0,0,0,0,0,0],[40,1,0,16,0,0,0,0],[40,2,0,16,0,0,0,0]];
        let x=p(&e).unwrap();let plan=runtime::decode(&x.wire).unwrap();let out=Reference.execute(&plan).unwrap();
        assert_eq!(out.outputs,vec![vec![0;16],5u32.to_le_bytes().repeat(4)]);
        assert_eq!(x.stats.gpu_resolves,1);
    }
}
