// SPDX-License-Identifier: GPL-3.0-only
//! Conservative proof for direct, read-only physical SPIR-V accesses.
//! Input must have passed independent SPIR-V and argument ABI validation.
//! Never infer dynamic memory values, pointer aliases or guest addresses.
use std::collections::{BTreeMap,BTreeSet};
use crate::rootsig::GraphicsAbiPayload;
use crate::Result;

pub(crate) struct ReadRegion<'a>{
    pub address:u64,
    pub bytes:u64,
    /// Only immutable, independently captured descriptor bytes may be
    /// constant-propagated. Ordinary buffer contents are never assumed.
    pub known:Option<&'a [u8]>,
}
#[derive(Clone,Debug)]
enum Value{Scalar(u64),Words(Vec<u32>)}
#[derive(Clone,Copy)]
struct ArgRegion{first:usize,count:usize,level:u8}
/// Inclusive unsigned interval and guaranteed zero low bits. This is a
/// conservative over-approximation, never a guess at invocation inputs.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Bounds{lo:u64,hi:u64,zeros:u32}
impl Bounds{
    fn exact(v:u64)->Self{Self{lo:v,hi:v,zeros:v.trailing_zeros()}}
    fn add(self,other:Self)->Option<Self>{
        Some(Self{lo:self.lo.checked_add(other.lo)?,hi:self.hi.checked_add(other.hi)?,
            zeros:self.zeros.min(other.zeros)})
    }
    fn mul(self,n:u64)->Option<Self>{
        Some(Self{lo:self.lo.checked_mul(n)?,hi:self.hi.checked_mul(n)?,
            zeros:self.zeros.saturating_add(n.trailing_zeros()).min(64)})
    }
    fn fits(self,width:u32)->bool{mask(width).is_some_and(|m|self.hi<=m)}
    fn union(self,other:Self)->Self{
        Self{lo:self.lo.min(other.lo),hi:self.hi.max(other.hi),zeros:self.zeros.min(other.zeros)}
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Address{range:Bounds,ty:u32,origin:u64}
fn bounded(values:&BTreeMap<u32,Value>,ranges:&BTreeMap<u32,Bounds>,id:u32)->Option<Bounds>{
    scalar(values,id).map(Bounds::exact).or_else(||ranges.get(&id).copied())
}
fn record_bounds(values:&mut BTreeMap<u32,Value>,ranges:&mut BTreeMap<u32,Bounds>,id:u32,b:Bounds){
    if b.lo==b.hi{values.insert(id,Value::Scalar(b.lo));}
    else{ranges.insert(id,b);}
}
fn scalar(values:&BTreeMap<u32,Value>,id:u32)->Option<u64>{
    match values.get(&id)?{Value::Scalar(v)=>Some(*v),_=>None}
}
fn mask(width:u32)->Option<u64>{match width{32=>Some(u32::MAX as u64),64=>Some(u64::MAX),_=>None}}
/// Identify operands that cannot be semantic pointer/type uses in an
/// independently validated SPIR-V module. Keep unknown opcodes and
/// operands conservative. Literal widths, indices and masks are NOT IDs.
/// Debug/annotation instructions cannot publish a pointer SSA value.
fn semantic_operand(op:u32,a:&[u32],i:usize)->bool{
    match op{
        // Source/name/debug, annotations, capabilities, execution modes.
        2..=8|10|14|16|17|71..=75|317|330|331|332=>false,
        11=>i==1, // OpExtInstImport result; remaining words are a string.
        12=>i!=4, // OpExtInst instruction number.
        15=>{
            // OpEntryPoint: model, function, NUL-terminated name, IDs.
            if i==1{return false;}if i==2{return true;}
            let end=a.get(3..).and_then(|words|words.iter().position(|w|w.to_le_bytes().contains(&0)));
            end.is_none_or(|end|i>3+end)
        },
        21|22=>i==1, // scalar width and signedness
        23|24=>i<=2, // component/column count
        25=>i<=2, // image shape enumerants
        31=>i==1, // opaque type name
        32=>i!=2, // pointer storage class
        39=>i==1, // forward pointer storage class
        43|50=>i<=2, // literal scalar constants
        52=>i!=3, // OpSpecConstantOp opcode; keep all other operands
        54=>i!=3, // function control
        59=>i!=3, // variable storage class
        61=>i<=3, // optional memory-access operands cannot be pointers
        62|63=>i<=2, // store/copy pointer/value operands
        64=>i<=3, // CopyMemorySized retains size ID
        79=>i<=4, // vector shuffle component literals
        81=>i<=3, // composite extraction indices
        82=>i<=4, // composite insertion indices
        246=>i<=2, // loop merge labels, then control and parameters
        247=>i==1, // selection merge label, then control
        250=>i<=3, // conditional branch weights
        251=>i<=2, // switch selector and default; case values/labels
        _=>true,
    }
}
fn read_region<'a>(regions:&'a [ReadRegion<'a>],address:u64,size:u64,alignment:u64)->Result<Option<&'a [u8]>>{
    if size==0||!alignment.is_power_of_two()||address%alignment!=0{return Err("physical load alignment".into());}
    let end=address.checked_add(size).ok_or("physical read overflow")?;
    let region=regions.iter().find(|r|r.address<=address&&r.address.checked_add(r.bytes).is_some_and(|e|end<=e))
        .ok_or("physical read outside retained allocation")?;
    match region.known{
        None=>Ok(None),
        Some(data)=>{
            if data.len() as u64!=region.bytes{return Err("physical snapshot extent".into());}
            let start=usize::try_from(address-region.address).map_err(|_|"snapshot offset")?;
            Ok(Some(data.get(start..start+size as usize).ok_or("snapshot read extent")?))
        }
    }
}
/// Verify all physical pointers, not just those reached by a guessed
/// control-flow path. Unknown SSA values remain unknown; no speculative
/// execution of branches, memory stores or function calls.
pub(crate) fn verify(words:&[u32],model:u32,payload:&GraphicsAbiPayload,regions:&[ReadRegion<'_>])->Result<usize>{
    verify_with_heap(words,model,payload,regions,None).map(|p|p.0)
}
/// The fragment module must already have been lowered to the stable typed
/// bank namespace. The plan is the same immutable plan used for the draw.
pub(crate) fn verify_with_heap(words:&[u32],model:u32,payload:&GraphicsAbiPayload,regions:&[ReadRegion<'_>],
    heap:Option<&crate::descriptor::GraphicsHeapPlan>)->Result<(usize,usize)>{
    use crate::rootsig::DescriptorKind;
    if heap.is_some()&&model!=4{return Err("sampled proof requires fragment stage".into());}
    let inventory=crate::shader_reflection::reflect_graphics(words,model)?;
    let reads=crate::shader_reflection::graphics_argument_reads(words,model)?;
    if reads.conservative||inventory.bindings.iter().any(|b|{
        if (b.set,b.binding,b.kind,b.count)==(1,0,DescriptorKind::ConstantBuffer,1){return false;}
        let Some(plan)=heap else{return true;};
        match (b.set,b.binding,b.kind,b.count){
            (0,1,DescriptorKind::Sampler,n)=>n!=0&&n!=plan.sampler_count,
            (0,2,DescriptorKind::ReadBuffer,1)=>false,
            (0,16..=21,DescriptorKind::SampledImage,n)=>{
                let Some(shape)=b.image else{return true;};
                let bank=crate::shader_reflection::SampledBank{binding:b.binding,arrayed:shape.arrayed,scalar:shape.sampled_type};
                shape.dim!=1||shape.depth!=0||shape.multisampled||shape.format!=0||
                    !plan.banks.contains(&bank)||(n!=0&&n!=plan.image_count)
            },
            _=>true,
        }
    }){
        return Err("unsupported physical-read argument ABI".into());
    }
    let mut instructions=Vec::new();let mut at=5;
    while at<words.len(){
        let n=(words[at]>>16) as usize;
        if n==0||n>words.len()-at{return Err("physical proof instruction extent".into());}
        instructions.push((words[at]&65535,&words[at..at+n]));at+=n;
    }
    let mut ints=BTreeMap::new();let mut vectors=BTreeMap::new();
    let mut pointers=BTreeMap::new();let mut structs=BTreeMap::<u32,Vec<u32>>::new();
    let mut arrays=BTreeMap::<u32,(u32,Option<u32>)>::new();
    let mut strides=BTreeMap::<u32,u32>::new();let mut offsets=BTreeMap::<(u32,u32),u32>::new();
    let mut forwards=BTreeSet::new();
    let mut physical=BTreeMap::new();let mut converted=BTreeSet::new();
    let mut sets=BTreeMap::new();let mut bindings=BTreeMap::new();
    let mut memory_model=None;
    for &(op,a) in &instructions{
        match op{
            14 if a.len()==3=>{if memory_model.replace(a[1]).is_some(){return Err("duplicate memory model".into());}},
            21 if a.len()==4=>{ints.insert(a[1],a[2]);},
            23 if a.len()==4=>{vectors.insert(a[1],(a[2],a[3]));},
            28 if a.len()==4=>{arrays.insert(a[1],(a[2],Some(a[3])));},
            29 if a.len()==3=>{arrays.insert(a[1],(a[2],None));},
            30 if a.len()>=2=>{structs.insert(a[1],a[2..].to_vec());},
            32 if a.len()==4=>{
                pointers.insert(a[1],(a[2],a[3]));
                if a[2]==5349{physical.insert(a[1],a[3]);}
            },
            39 if a.len()==3&&a[2]==5349=>{forwards.insert(a[1]);},
            39=>return Err("unsupported forward pointer storage".into()),
            71 if a.len()==4&&a[2]==6=>{if strides.insert(a[1],a[3]).is_some(){return Err("duplicate physical array stride".into());}},
            72 if a.len()==5&&a[3]==35=>{if offsets.insert((a[1],a[2]),a[4]).is_some(){return Err("duplicate physical member offset".into());}},
            71 if a.len()==4&&a[2]==34=>{sets.insert(a[1],a[3]);},
            71 if a.len()==4&&a[2]==33=>{bindings.insert(a[1],a[3]);},
            _=>{},
        }
    }
    if !matches!(memory_model,Some(0|5348)){return Err("unsupported physical memory model".into());}
    if forwards.iter().any(|id|!physical.contains_key(id)){return Err("unresolved physical forward pointer".into());}
    for &(op,a) in &instructions{
        if ((matches!(op,120|83)&&a.len()==4)||(matches!(op,65|66)&&a.len()>=5)||
            (op==169&&a.len()==6)||(op==245&&a.len()>=5&&a.len()%2==1))&&physical.contains_key(&a[1]){
            converted.insert(a[2]);
        }
    }
    // A validated module cannot use a physical pointer without its type
    // or a value of that type. Permit only direct conversion and load;
    // reject all aliasing/escape paths, including calls, phi and stores.
    // Unknown literal collisions can only cause conservative rejection.
    for &(op,a) in &instructions{
        for (i,id) in a.iter().enumerate().skip(1){
            if !semantic_operand(op,a,i){continue;}
            if physical.contains_key(id){
                if !matches!((op,i),(32,1)|(39,1)|(120,1)|(65,1)|(66,1)|(83,1)|(169,1)|(245,1)|(5,1)|(71,1)){
                    return Err("physical pointer type escape".into());
                }
            }
            if converted.contains(id){
                if !matches!((op,i),(120,2)|(65,2|3)|(66,2|3)|(83,2|3)|(169,2|4|5)|(245,2)|(61,3)|(5,1)|(71,1))
                    && !(op==245&&i>=3&&i%2==1){
                    return Err("physical pointer value escape".into());
                }
            }
        }
    }
    // Track every resource root and its derived pointers. Only a direct
    // typed access chain followed by a load is allowed. The lookup buffer
    // is a single tightly packed read-only uint array, not arbitrary SSBO.
    let mut resource_roots=BTreeMap::<u32,(u32,u32,u32)>::new();
    let mut resource_ptrs=BTreeSet::new();
    let mut resource_types=BTreeSet::new();
    if heap.is_some(){
        for &(op,a) in &instructions{
            if op==59&&a.len()==4&&sets.get(&a[2])==Some(&0){
                let binding=*bindings.get(&a[2]).ok_or("missing sampled binding")?;
                let &(storage,base)=pointers.get(&a[1]).ok_or("missing sampled pointer")?;
                if storage!=a[3]||!matches!((binding,storage),(1|16..=21,0)|(2,12)){
                    return Err("unsupported sampled pointer storage".into());
                }
                resource_roots.insert(a[2],(binding,base,storage));
            }
        }
        // There are no other uniform-constant or storage-buffer descriptors
        // in this reflected profile. Reject all alternate pointer producers.
        resource_types.extend(pointers.iter().filter(|(_, (storage,_))|matches!(*storage,0|12)).map(|(&id,_)|id));
        for &(op,a) in &instructions{
            if matches!(op,65|66)&&a.len()>=5&&resource_types.contains(&a[1]){
                if !resource_roots.contains_key(&a[3]){return Err("sampled pointer chain escape".into());}
                resource_ptrs.insert(a[2]);
            }
        }
        for &(op,a) in &instructions{
            for (i,id) in a.iter().enumerate().skip(1){
                if !semantic_operand(op,a,i){continue;}
                if resource_types.contains(id)&&!matches!((op,i),(32,1)|(59,1)|(65,1)|(66,1)|(5,1)|(71,1)){
                    return Err(format!("sampled pointer type escape opcode={op} operand={i}"));
                }
                if resource_roots.contains_key(id)&&
                    !matches!((op,i),(59,2)|(65,3)|(66,3)|(5,1)|(71,1))&&
                    !(op==15&&i>=5){
                    return Err(format!("sampled root escape opcode={op} operand={i}"));
                }
                if resource_ptrs.contains(id)&&!matches!((op,i),(65,2)|(66,2)|(61,3)|(5,1)|(71,1)){
                    return Err(format!("sampled pointer escape opcode={op} operand={i}"));
                }
            }
        }
    }
    let lookup=heap.map(|p|p.lookup.words());
    let mut verified_resources=BTreeMap::<u32,(u32,u32,Bounds)>::new();
    let mut descriptor_loads=0usize;
    let mut inspected_slots=0u64;
    let shape=|ty:u32|->Option<(u32,u32)>{
        if let Some(&w)=ints.get(&ty){mask(w)?;Some((w,1))}
        else{let &(elem,count)=vectors.get(&ty)?;let w=*ints.get(&elem)?;
            (w==32&&(2..=4).contains(&count)).then_some((w,count))}
    };
    let decode=|ty:u32,bytes:&[u8]|->Option<Value>{
        let (w,n)=shape(ty)?;
        if bytes.len()!=(w*n/8) as usize{return None;}
        if n==1{
            let mut raw=[0;8];raw[..bytes.len()].copy_from_slice(bytes);
            Some(Value::Scalar(u64::from_le_bytes(raw)))
        }else{Some(Value::Words(bytes.chunks_exact(4).map(|p|u32::from_le_bytes(p.try_into().unwrap())).collect()))}
    };
    let mut args=Vec::with_capacity(144);
    for w in payload.push.iter().chain(payload.tail.iter()){args.extend(w.to_le_bytes());}
    let mut arg_regions=BTreeMap::<u32,ArgRegion>::new();
    let mut values=BTreeMap::<u32,Value>::new();
    let mut addresses=BTreeMap::<u32,Address>::new();
    let mut ranges=BTreeMap::<u32,Bounds>::new();
    let mut bools=BTreeMap::<u32,bool>::new();
    let mut loads=0usize;
    for &(op,a) in &instructions{
        let n=a.len();
        match op{
            59 if n==4&&(a[3]==9||(a[3]==2&&sets.get(&a[2])==Some(&1)&&bindings.get(&a[2])==Some(&0)))=>{
                let &(_,block)=pointers.get(&a[1]).ok_or("missing argument pointer type")?;
                let count=if a[3]==9{32}else{4};
                let flat=count==4&&structs.get(&block).is_some_and(|members|members.len()==4);
                arg_regions.insert(a[2],ArgRegion{first:if count==32{0}else{32},count,level:if flat{3}else{0}});
            },
            41|42 if n==3=>{bools.insert(a[2],op==41);},
            43 if n==4&&ints.get(&a[1])==Some(&32)=>{values.insert(a[2],Value::Scalar(a[3] as u64));},
            43 if n==5&&ints.get(&a[1])==Some(&64)=>{values.insert(a[2],Value::Scalar(a[3] as u64|((a[4] as u64)<<32)));},
            46 if n==3&&ints.get(&a[1]).is_some_and(|w|mask(*w).is_some())=>{values.insert(a[2],Value::Scalar(0));},
            65|66 if n>=5&&resource_roots.contains_key(&a[3])=>{
                let plan=heap.ok_or("missing live sampled heap")?;
                let (binding,base,storage)=resource_roots[&a[3]];
                let (array,index)=if binding==2{
                    if n!=6||scalar(&values,a[4])!=Some(0)||offsets.get(&(base,0))!=Some(&0){
                        return Err("lookup block member".into());
                    }
                    let members=structs.get(&base).filter(|m|m.len()==1).ok_or("lookup block shape")?;
                    (members[0],a[5])
                }else{
                    if n!=5{return Err("sampled array chain shape".into());}
                    (base,a[4])
                };
                let (element,length)=*arrays.get(&array).ok_or("sampled array type")?;
                let index=bounded(&values,&ranges,index).ok_or("unbounded sampled array index")?;
                if index.hi>i32::MAX as u64{return Err("sampled array signed index".into());}
                if let Some(length)=length{
                    if index.hi>=scalar(&values,length).ok_or("sampled literal array length")?{
                        return Err("sampled declared array extent".into());
                    }
                }
                if pointers.get(&a[1])!=Some(&(storage,element)){return Err("sampled array result type".into());}
                if binding==2{
                    if strides.get(&array)!=Some(&4)||ints.get(&element)!=Some(&32)||
                        index.hi>=lookup.as_ref().ok_or("missing lookup words")?.len() as u64{
                        return Err("lookup read extent or stride".into());
                    }
                }else{
                    // Zero, holes, and slots populated only in another
                    // bank are never a valid selection. Fallback views
                    // exist solely to satisfy the Vulkan layout.
                    let capacity=if binding==1{plan.sampler_count}else{plan.image_count};
                    if index.lo==0||index.hi>=u64::from(capacity){return Err("sampled slot out of range".into());}
                    inspected_slots=inspected_slots.checked_add(index.hi-index.lo+1).ok_or("sampled proof work overflow")?;
                    if inspected_slots>65536{return Err("sampled slot proof work budget".into());}
                    if !plan.populated_range(binding,index.lo,index.hi){return Err("sampled slot missing or wrong bank".into());}
                }
                verified_resources.insert(a[2],(binding,element,index));
            },
            61 if n>=4&&resource_ptrs.contains(&a[3])=>{
                let (binding,element,index)=*verified_resources.get(&a[3]).ok_or("unverified sampled pointer")?;
                if n!=4||a[1]!=element{return Err("sampled load type or operands".into());}
                if binding==2{
                    if index.hi-index.lo<=1023{
                        let mut words=lookup.as_ref().unwrap()[index.lo as usize..=index.hi as usize].iter();
                        if let Some(first)=words.next(){
                            let range=words.fold(Bounds::exact(u64::from(*first)),|b,w|b.union(Bounds::exact(u64::from(*w))));
                            record_bounds(&mut values,&mut ranges,a[2],range);
                        }
                    }
                }else{
                    descriptor_loads+=1;
                    if descriptor_loads>4096{return Err("sampled load proof budget".into());}
                }
            },
            65|66 if n>=5&&arg_regions.contains_key(&a[3])=>{
                let mut r=arg_regions[&a[3]];let mut valid=true;
                for &index in &a[4..]{
                    match (r.level,scalar(&values,index)){
                        (0,Some(0))=>r.level=1,
                        (1|3,Some(i)) if i<r.count as u64=>{r.first+=i as usize;r.count=1;r.level=2;},
                        _=>{valid=false;break;},
                    }
                }
                if valid{arg_regions.insert(a[2],r);}
            },
            61 if n>=4&&arg_regions.contains_key(&a[3])=>{
                let r=arg_regions[&a[3]];
                if let Some(v)=decode(a[1],&args[r.first*4..(r.first+r.count)*4]){values.insert(a[2],v);}
            },
            44|80 if n>=5=>{
                if let Some((32,count))=shape(a[1]){
                    if count>1&&n==3+count as usize{
                        if let Some(v)=a[3..].iter().map(|id|scalar(&values,*id).and_then(|v|u32::try_from(v).ok())).collect::<Option<Vec<_>>>(){
                            values.insert(a[2],Value::Words(v));
                        }
                    }
                }
            },
            77 if n==5=>{
                if let (Some(Value::Words(v)),Some(index))=(values.get(&a[3]),scalar(&values,a[4])){
                    if let Some(&w)=usize::try_from(index).ok().and_then(|i|v.get(i)){
                        values.insert(a[2],Value::Scalar(w as u64));
                    }
                }
            },
            81 if n==5=>{
                if let Some(Value::Words(v))=values.get(&a[3]){
                    if let Some(&w)=v.get(a[4] as usize){values.insert(a[2],Value::Scalar(w as u64));}
                }
            },
            83 if n==4&&physical.contains_key(&a[1])=>{
                let p=*addresses.get(&a[3]).ok_or("unresolved physical pointer copy")?;
                if p.ty!=physical[&a[1]]{return Err("physical pointer copy type".into());}
                addresses.insert(a[2],p);
            },
            83 if n==4=>{
                if let Some(v)=values.get(&a[3]).cloned(){values.insert(a[2],v);}
                if let Some(v)=bools.get(&a[3]).copied(){bools.insert(a[2],v);}
                if let Some(v)=ranges.get(&a[3]).copied(){ranges.insert(a[2],v);}
            },
            169 if n==6&&physical.contains_key(&a[1])=>{
                let p=*addresses.get(&a[4]).ok_or("unresolved physical select true pointer")?;
                let q=*addresses.get(&a[5]).ok_or("unresolved physical select false pointer")?;
                if p.ty!=physical[&a[1]]||q.ty!=p.ty{return Err("physical select type".into());}
                let selected=match bools.get(&a[3]){
                    Some(true)=>p,Some(false)=>q,None if p==q=>p,
                    _=>return Err("dynamic physical select has unequal origins".into()),
                };
                addresses.insert(a[2],selected);
            },
            245 if n>=5&&n%2==1&&physical.contains_key(&a[1])=>{
                // Only equal, previously resolved incoming values are
                // accepted. A loop-carried or forward value cannot be
                // established by a single linear pass and fails closed.
                let mut incoming=a[3..].chunks_exact(2);
                let first=incoming.next().ok_or("missing physical phi inputs")?;
                let p=*addresses.get(&first[0]).ok_or("unresolved physical phi input")?;
                if p.ty!=physical[&a[1]]||incoming.any(|pair|addresses.get(&pair[0])!=Some(&p)){
                    return Err("physical phi has unequal or unresolved origins".into());
                }
                addresses.insert(a[2],p);
            },
            164..=167 if n==5=>{
                let x=bools.get(&a[3]).copied();let y=bools.get(&a[4]).copied();
                let result=match (op,x,y){
                    (164,Some(x),Some(y))=>Some(x==y),
                    (165,Some(x),Some(y))=>Some(x!=y),
                    (166,Some(true),_)|(166,_,Some(true))=>Some(true),
                    (166,Some(false),y)|(166,y,Some(false))=>y,
                    (167,Some(false),_)|(167,_,Some(false))=>Some(false),
                    (167,Some(true),y)|(167,y,Some(true))=>y,
                    _=>None,
                };
                if let Some(v)=result{bools.insert(a[2],v);}
            },
            168 if n==4=>{if let Some(v)=bools.get(&a[3]).copied(){bools.insert(a[2],!v);}},
            169 if n==6=>{
                if let Some(&condition)=bools.get(&a[3]){
                    let id=if condition{a[4]}else{a[5]};
                    if let Some(v)=values.get(&id).cloned(){values.insert(a[2],v);}
                    if let Some(v)=ranges.get(&id).copied(){ranges.insert(a[2],v);}
                    if let Some(v)=bools.get(&id).copied(){bools.insert(a[2],v);}
                }else if let (Some(x),Some(y),Some(&width))=(bounded(&values,&ranges,a[4]),bounded(&values,&ranges,a[5]),ints.get(&a[1])){
                    let union=x.union(y);
                    if union.fits(width){record_bounds(&mut values,&mut ranges,a[2],union);}
                }
            },
            170|171|172|174|176|178 if n==5=>{
                if let (Some(x),Some(y))=(bounded(&values,&ranges,a[3]),bounded(&values,&ranges,a[4])){
                    let equal=if x.lo==x.hi&&y.lo==y.hi{Some(x.lo==y.lo)}
                        else if x.hi<y.lo||y.hi<x.lo{Some(false)}else{None};
                    let less=|x:Bounds,y:Bounds,inclusive:bool|{
                        if if inclusive{x.hi<=y.lo}else{x.hi<y.lo}{Some(true)}
                        else if if inclusive{x.lo>y.hi}else{x.lo>=y.hi}{Some(false)}
                        else{None}
                    };
                    let result=match op{
                        170=>equal,171=>equal.map(|b|!b),
                        172=>less(y,x,false),174=>less(y,x,true),
                        176=>less(x,y,false),178=>less(x,y,true),_=>None,
                    };
                    if let Some(v)=result{bools.insert(a[2],v);}
                }
            },
            245 if n>=5&&n%2==1=>{
                if let Some(&width)=ints.get(&a[1]){
                    // Use every incoming value, never assume a predecessor
                    // or use an unresolved loop-carried value.
                    let mut incoming=a[3..].chunks_exact(2);
                    if let Some(initial)=incoming.next().and_then(|p|bounded(&values,&ranges,p[0])){
                        let union=incoming.try_fold(initial,|b,p|Some(b.union(bounded(&values,&ranges,p[0])?)));
                        if let Some(b)=union.filter(|b|b.fits(width)){record_bounds(&mut values,&mut ranges,a[2],b);}
                    }
                }
            },
            113 if n==4=>{
                if let (Some(v),Some(m))=(scalar(&values,a[3]),ints.get(&a[1]).and_then(|w|mask(*w))){
                    values.insert(a[2],Value::Scalar(v&m));
                }else if let (Some(b),Some(&w))=(ranges.get(&a[3]).copied(),ints.get(&a[1])){
                    if b.fits(w){ranges.insert(a[2],b);}
                }
            },
            124 if n==4=>{
                let v=match (shape(a[1]),values.get(&a[3])){
                    (Some((64,1)),Some(Value::Words(v))) if v.len()==2=>Some(Value::Scalar(v[0] as u64|((v[1] as u64)<<32))),
                    (Some((32,2)),Some(Value::Scalar(v)))=>Some(Value::Words(vec![*v as u32,(*v>>32) as u32])),
                    (Some((w,1)),Some(Value::Scalar(v)))=>mask(w).map(|m|Value::Scalar(*v&m)),
                    _=>None,
                };
                if let Some(v)=v{values.insert(a[2],v);}
            },
            128|130|132|137|194|196|197|198|199 if n==5=>{
                if let (Some(x),Some(y),Some(&w))=(scalar(&values,a[3]),scalar(&values,a[4]),ints.get(&a[1])){
                    if let Some(m)=mask(w){
                        let v=match op{
                            128=>x.wrapping_add(y),130=>x.wrapping_sub(y),132=>x.wrapping_mul(y),
                            137 if y&m!=0=>(x&m)%(y&m),
                            194 if y<w as u64=>(x&m)>>y,196 if y<w as u64=>x<<y,
                            197=>x|y,198=>x^y,199=>x&y,_=>continue,
                        };
                        values.insert(a[2],Value::Scalar(v&m));
                    }
                }else if let Some(&w)=ints.get(&a[1]){
                    let x=bounded(&values,&ranges,a[3]);let y=bounded(&values,&ranges,a[4]);
                    let cx=scalar(&values,a[3]);let cy=scalar(&values,a[4]);
                    let result=match op{
                        // Unknown invocation data becomes bounded only
                        // through operations with an unconditional range.
                        199=>cx.or(cy).map(|m|Bounds{lo:0,hi:m,zeros:m.trailing_zeros()}),
                        137=>cy.filter(|n|*n>0).map(|n|Bounds{lo:0,hi:n-1,zeros:0}),
                        194=>cy.filter(|n|*n<u64::from(w)).and_then(|n|Some(Bounds{
                            lo:0,hi:mask(w)?>>n,zeros:0})),
                        128=>x.and_then(|x|x.add(y?)),
                        132=>match (x,y,cx,cy){
                            (Some(x),_,_,Some(n))=>x.mul(n),
                            (_,Some(y),Some(n),_)=>y.mul(n),
                            _=>None,
                        },
                        196=>x.and_then(|x|cy.filter(|n|*n<u64::from(w)).and_then(|n|x.mul(1u64<<n))),
                        _=>None,
                    };
                    if let Some(b)=result.filter(|b|b.fits(w)){ranges.insert(a[2],b);}
                }
            },
            203 if n==6=>{
                if let (Some(&w),Some(offset),Some(count))=(ints.get(&a[1]),scalar(&values,a[4]),scalar(&values,a[5])){
                    if mask(w).is_some()&&offset<=u64::from(w)&&count<=u64::from(w)-offset{
                        let high=match count{0=>0,64=>u64::MAX,n=>(1u64<<n)-1};
                        let b=if count==0{Bounds::exact(0)}
                            else if let Some(x)=scalar(&values,a[3]){Bounds::exact((x>>offset)&high)}
                            else{Bounds{lo:0,hi:high,zeros:0}};
                        record_bounds(&mut values,&mut ranges,a[2],b);
                    }
                }
            },
            120 if n==4&&physical.contains_key(&a[1])=>{
                let address=scalar(&values,a[3]).ok_or("dynamic physical pointer")?;
                addresses.insert(a[2],Address{range:Bounds::exact(address),ty:physical[&a[1]],origin:address});
            },
            65|66 if n>=5&&physical.contains_key(&a[1])=>{
                let mut p=*addresses.get(&a[3]).ok_or("unresolved physical access chain base")?;
                for &index in &a[4..]{
                    let i=bounded(&values,&ranges,index).ok_or("unbounded physical access chain index")?;
                    // Exclude negative interpretations for both signed
                    // and unsigned 32/64-bit index operands.
                    if i.hi>i32::MAX as u64{return Err("physical index signed range".into());}
                    let (next,offset)=if let Some(members)=structs.get(&p.ty){
                        if i.lo!=i.hi{return Err("dynamic physical struct member".into());}
                        let member=i.lo as u32;
                        let next=*members.get(member as usize).ok_or("physical struct member extent")?;
                        (next,Bounds::exact(u64::from(*offsets.get(&(p.ty,member)).ok_or("missing physical member offset")?)))
                    }else if let Some(&(element,length))=arrays.get(&p.ty){
                        if let Some(length)=length{
                            if i.hi>=scalar(&values,length).ok_or("nonliteral physical array length")?{return Err("physical fixed array index".into());}
                        }
                        let stride=u64::from(*strides.get(&p.ty).filter(|s|**s>0).ok_or("missing physical array stride")?);
                        (element,i.mul(stride).ok_or("physical array offset overflow")?)
                    }else{return Err("unsupported physical access chain type".into());};
                    p.range=p.range.add(offset).ok_or("physical access chain overflow")?;p.ty=next;
                }
                if p.ty!=physical[&a[1]]{return Err("physical access chain result type".into());}
                addresses.insert(a[2],p);
            },
            61 if n>=4&&converted.contains(&a[3])=>{
                let p=*addresses.get(&a[3]).ok_or("unresolved physical pointer")?;
                let (w,count)=shape(p.ty).ok_or("unsupported physical load type")?;
                if p.ty!=a[1]||n!=6||a[4]!=2{return Err("physical load requires explicit alignment".into());}
                let bytes=u64::from(w*count/8);
                let alignment=u64::from(a[5]);
                if alignment<u64::from(w/8){return Err("physical load scalar alignment".into());}
                // An access chain cannot cross from one retained allocation
                // into another even if the final pointer lands in a live range.
                if !alignment.is_power_of_two()||p.range.zeros<alignment.trailing_zeros(){
                    return Err("physical load range alignment".into());
                }
                let end=p.range.hi.checked_add(bytes).ok_or("physical read overflow")?;
                if !regions.iter().any(|r|r.address<=p.origin&&p.origin<=p.range.lo&&
                    r.address.checked_add(r.bytes).is_some_and(|e|end<=e)){
                    return Err("physical access chain crossed allocation".into());
                }
                // A range can be safe without being a known value. Only
                // immutable captured bytes may establish a loaded value.
                if p.range.lo==p.range.hi{
                    if let Some(data)=read_region(regions,p.range.lo,bytes,alignment)?{
                        if let Some(v)=decode(p.ty,data){values.insert(a[2],v);}
                    }
                }else if count==1{
                    // Conservative scalar value range from immutable
                    // descriptor records. Visit every possible aligned
                    // candidate, not an assumed dynamic invocation index.
                    let step=1u64.checked_shl(p.range.zeros).unwrap_or(0);
                    if step!=0&&p.range.lo%step==0&&(p.range.hi-p.range.lo)/step<=1023{
                        let mut result=None::<Bounds>;let mut current=p.range.lo;
                        loop{
                            let Some(data)=read_region(regions,current,bytes,alignment)? else{result=None;break;};
                            let Some(Value::Scalar(v))=decode(p.ty,data) else{result=None;break;};
                            let b=Bounds::exact(v);
                            result=Some(result.map_or(b,|old|old.union(b)));
                            let Some(next)=current.checked_add(step).filter(|n|*n<=p.range.hi)else{break;};
                            current=next;
                        }
                        if let Some(b)=result{record_bounds(&mut values,&mut ranges,a[2],b);}
                    }
                }
                loads+=1;if loads>4096{return Err("physical read proof budget".into());}
            },
            _=>{},
        }
    }
    if memory_model==Some(5348)&&loads==0{return Err("physical module without verified loads".into());}
    Ok((loads,descriptor_loads))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn operand_roles_distinguish_literals_and_real_pointer_uses(){
        assert!(!semantic_operand(43,&[0,10,12,14],3));
        assert!(!semantic_operand(21,&[0,10,32,0],2));
        assert!(!semantic_operand(81,&[0,10,12,13,14],4));
        assert!(!semantic_operand(71,&[0,10,33,14],3));
        assert!(semantic_operand(65,&[0,10,12,13,14],3));
        assert!(semantic_operand(62,&[0,14,15],1));
        assert!(semantic_operand(57,&[0,10,12,13,14],4));
        assert!(semantic_operand(999,&[0,14],1));
        let entry=[0,4,50,u32::from_le_bytes(*b"main"),0,14];
        assert!(!semantic_operand(15,&entry,3));
        assert!(semantic_operand(15,&entry,5));
        let r=[ReadRegion{address:0x1000,bytes:16,known:None}];
        let p=GraphicsAbiPayload{push:[0;32],tail:[0;4]};
        let mut w=module(0x1000,false);
        // Literal value equals the physical pointer result ID.
        let at=w.iter().position(|v|*v==(4<<16)|120).unwrap();
        w.splice(at..at,[(4<<16)|43,10,20,14]);
        assert_eq!(verify(&w,4,&p,&r).unwrap(),1);
    }
    #[test]fn bounded_union_never_excludes_incoming_values(){
        let a=Bounds::exact(4).union(Bounds::exact(12));
        assert_eq!(a,Bounds{lo:4,hi:12,zeros:2});
        let b=a.union(Bounds::exact(7));
        assert_eq!(b,Bounds{lo:4,hi:12,zeros:0});
        assert!(b.fits(32));
        assert!(!Bounds::exact(u64::MAX).fits(32));
    }
    #[test]fn exact_retained_range_and_snapshot(){
        let data=[1,2,3,4,5,6,7,8];
        let r=[ReadRegion{address:0x1000,bytes:8,known:Some(&data)},ReadRegion{address:0x2000,bytes:16,known:None}];
        assert_eq!(read_region(&r,0x1004,4,4).unwrap(),Some(&data[4..]));
        assert_eq!(read_region(&r,0x2000,16,4).unwrap(),None);
        for (address,size,align) in [(0xffc,8,4),(0x1004,8,4),(0x1001,4,4),(0x1000,4,0),(0x1000,0,4),(u64::MAX-3,8,4)]{
            assert!(read_region(&r,address,size,align).is_err());
        }
    }
    fn module(address:u64,escape:bool)->Vec<u32>{
        // Structural fixture for the proof, not an executable shader.
        let mut w=vec![0x07230203,0x00010300,0,128,0];
        let mut add=|op:u32,a:&[u32]|{w.push(((a.len() as u32+1)<<16)|op);w.extend(a);};
        add(14,&[5348,1]);add(15,&[4,100,u32::from_le_bytes(*b"main"),0]);
        add(21,&[10,32,0]);add(21,&[11,64,0]);add(32,&[12,5349,10]);
        add(43,&[11,13,address as u32,(address>>32) as u32]);
        add(120,&[12,14,13]);add(61,&[10,15,14,2,4]);
        if escape{add(62,&[14,15,2,4]);}
        w
    }
    #[test]fn bounded_struct_and_runtime_array_chain(){
        let mut w=vec![0x07230203,0x00010300,0,256,0];
        let mut add=|op:u32,a:&[u32]|{w.push(((a.len() as u32+1)<<16)|op);w.extend(a);};
        add(14,&[5348,1]);add(15,&[4,100,u32::from_le_bytes(*b"main"),0]);
        add(21,&[10,32,0]);add(21,&[11,64,0]);add(39,&[40,5349]);
        add(29,&[30,10]);add(71,&[30,6,4]);add(30,&[31,30]);add(72,&[31,0,35,0]);
        add(32,&[40,5349,31]);add(32,&[41,5349,10]);
        add(43,&[11,13,4096,0]);add(43,&[10,16,0]);add(43,&[10,17,2]);
        add(120,&[40,42,13]);add(65,&[41,43,42,16,17]);add(61,&[10,44,43,2,4]);
        let p=GraphicsAbiPayload{push:[0;32],tail:[0;4]};
        let r=[ReadRegion{address:4096,bytes:12,known:None}];
        assert_eq!(verify(&w,4,&p,&r).unwrap(),1);
        let adjacent=[ReadRegion{address:4096,bytes:8,known:None},ReadRegion{address:4104,bytes:4,known:None}];
        assert!(verify(&w,4,&p,&adjacent).is_err());
    }
    #[test]fn dynamic_index_range_and_alignment(){
        let mut w=vec![0x07230203,0x00010300,0,256,0];
        let mut add=|op:u32,a:&[u32]|{w.push(((a.len() as u32+1)<<16)|op);w.extend(a);};
        add(14,&[5348,1]);add(15,&[4,100,u32::from_le_bytes(*b"main"),0]);
        add(21,&[10,32,0]);add(21,&[11,64,0]);add(39,&[40,5349]);
        add(29,&[30,10]);add(71,&[30,6,4]);add(30,&[31,30]);add(72,&[31,0,35,0]);
        add(32,&[40,5349,31]);add(32,&[41,5349,10]);
        add(43,&[11,13,4096,0]);add(43,&[10,16,0]);add(43,&[10,17,3]);
        add(199,&[10,18,99,17]); // unknown invocation input & 3
        add(120,&[40,42,13]);add(65,&[41,43,42,16,18]);add(61,&[10,44,43,2,4]);
        let p=GraphicsAbiPayload{push:[0;32],tail:[0;4]};
        let r=[ReadRegion{address:4096,bytes:16,known:None}];
        assert_eq!(verify(&w,4,&p,&r).unwrap(),1);
        let short=[ReadRegion{address:4096,bytes:12,known:None}];
        assert!(verify(&w,4,&p,&short).is_err());
        let load=w.iter().position(|v|*v==(6<<16)|61).unwrap();
        w[load+5]=8; // alternating indices are only 4-byte aligned
        assert!(verify(&w,4,&p,&r).is_err());
        w[load+5]=4;
        let chain=w.iter().position(|v|*v==(6<<16)|65).unwrap();
        w[chain+5]=99;
        assert!(verify(&w,4,&p,&r).is_err());
    }
    #[test]fn exact_pointer_aliases_only(){
        let r=[ReadRegion{address:0x1000,bytes:16,known:None}];
        let p=GraphicsAbiPayload{push:[0;32],tail:[0;4]};
        let mut w=module(0x1000,false);
        let at=w.iter().position(|v|*v==(6<<16)|61).unwrap();
        // Copy followed by an equal-pointer select and identical phi.
        w.splice(at..at,[(4<<16)|83,12,50,14,
            (6<<16)|169,12,51,60,14,50,
            (7<<16)|245,12,52,51,61,50,62]);
        let at=w.iter().position(|v|*v==(6<<16)|61).unwrap();
        w[at+3]=52;
        assert_eq!(verify(&w,4,&p,&r).unwrap(),1);
        let mut different=w.clone();
        let select=different.iter().position(|v|*v==(6<<16)|169).unwrap();
        different.splice(select..select,[(5<<16)|43,11,63,0x1004,0,(4<<16)|120,12,64,63]);
        let select=different.iter().position(|v|*v==(6<<16)|169).unwrap();
        different[select+5]=64;
        assert!(verify(&different,4,&p,&r).is_err());
        let phi=w.iter().position(|v|*v==(7<<16)|245).unwrap();
        w[phi+5]=70;
        assert!(verify(&w,4,&p,&r).is_err());
    }
    #[test]fn direct_load_and_escape_rejection(){
        let r=[ReadRegion{address:0x1000,bytes:16,known:None}];
        let p=GraphicsAbiPayload{push:[0;32],tail:[0;4]};
        assert_eq!(verify(&module(0x1000,false),4,&p,&r).unwrap(),1);
        assert!(verify(&module(0x1010,false),4,&p,&r).is_err());
        assert!(verify(&module(0x1000,true),4,&p,&r).is_err());
        let mut dynamic=module(0x1000,false);
        let at=dynamic.iter().position(|w|*w==(4<<16)|120).unwrap();
        dynamic[at+3]=99;
        assert!(verify(&dynamic,4,&p,&r).is_err());
    }
}
