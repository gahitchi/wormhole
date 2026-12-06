// SPDX-License-Identifier: GPL-3.0-only
//! Structural descriptor reflection for translated SPIR-V. The shader is
//! still independently validated by spirv-val before packaging. Reflection
//! never invents logical register coordinates or authorizes shader execution.
use std::collections::{BTreeMap,BTreeSet};
use crate::{Result,rootsig::DescriptorKind};

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct ImageShape{pub dim:u32,pub depth:u32,pub arrayed:bool,pub multisampled:bool,pub format:u32,pub sampled_type:u32}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct Binding{pub set:u32,pub binding:u32,pub kind:DescriptorKind,pub count:u32,pub image:Option<ImageShape>}
#[derive(Debug)]
pub(crate) struct Inventory{pub bindings:Vec<Binding>,pub push_constants:bool}
#[derive(Clone,Copy,Debug)]
enum Type{Int(bool),Float,Pointer(u32,u32),Struct(u32),Image(u32,ImageShape),Sampler,Combined,Array(u32,u32),RuntimeArray(u32)}
#[derive(Default)]
struct Decorations{set:Option<u32>,binding:Option<u32>,block:bool,buffer_block:bool,readonly:bool}
pub(crate) fn reflect(words:&[u32],model:u32)->Result<Inventory>{
    reflect_impl(words,model,false,None)
}
/// Graphics may resolve an unsized descriptor array against an explicitly
/// finite root range. Count zero means runtime-sized, never an empty array.
pub(crate) fn reflect_graphics(words:&[u32],model:u32)->Result<Inventory>{
    reflect_impl(words,model,true,None)
}
fn reflect_impl(words:&[u32],model:u32,allow_runtime:bool,mut variables_out:Option<&mut BTreeMap<u32,Binding>>)->Result<Inventory>{
    if words.len()<5||words.len()>262144||words[0]!=0x07230203||
        words[1]<0x00010000||words[1]>0x00010600||words[1]&0xff0000ff!=0||
        words[3]==0||words[3]>1048576||words[4]!=0{return Err("invalid resource reflection header".into());}
    let id=|v:u32|v!=0&&v<words[3];
    let mut types=BTreeMap::<u32,Type>::new();
    let mut variables=BTreeMap::<u32,(u32,u32)>::new();
    let mut decorations=BTreeMap::<u32,Decorations>::new();
    let mut constants=BTreeMap::<u32,(u32,u32)>::new();
    let mut members=BTreeSet::new();
    let (mut entries,mut models,mut push_constants)=(0,0,false);
    let mut i=5;
    while i<words.len(){
        let n=(words[i]>>16) as usize;let op=words[i]&65535;
        if n==0||n>words.len()-i{return Err("invalid resource instruction extent".into());}
        let a=&words[i..i+n];
        let mut ty=|key:u32,value:Type|->Result<()>{
            if !id(key)||types.insert(key,value).is_some(){return Err("duplicate or invalid resource type".into());}Ok(())
        };
        match op{
            14=>{if n!=3{return Err("invalid resource memory model".into());}models+=1;},
            15=>{if n<5||a[1]!=model||!id(a[2])||a[3]!=u32::from_le_bytes(*b"main")||a[4]!=0{return Err("resource entry mismatch".into());}entries+=1;},
            21 if n==4&&a[2]==32&&a[3]<=1=>ty(a[1],Type::Int(a[3]!=0))?,
            22 if n==3&&a[2]==32=>ty(a[1],Type::Float)?,
            25 if n==9||n==10=>{
                if !id(a[2])||a[4]>2||a[5]>1||a[6]>1||a[7]>2{return Err("invalid resource image type".into());}
                ty(a[1],Type::Image(a[7],ImageShape{dim:a[3],depth:a[4],arrayed:a[5]!=0,multisampled:a[6]!=0,format:a[8],sampled_type:a[2]}))?;
            },
            26 if n==2=>ty(a[1],Type::Sampler)?,
            27 if n==3=>ty(a[1],Type::Combined)?,
            28 if n==4=>ty(a[1],Type::Array(a[2],a[3]))?,
            29 if n==3=>ty(a[1],Type::RuntimeArray(a[2]))?,
            30 if n>=2=>ty(a[1],Type::Struct((n-2) as u32))?,
            32 if n==4=>ty(a[1],Type::Pointer(a[2],a[3]))?,
            43 if n==4=>{if !id(a[2])||constants.insert(a[2],(a[1],a[3])).is_some(){return Err("invalid resource constant".into());}},
            59 if n==4||n==5=>{
                if !id(a[2]){return Err("invalid resource variable".into());}
                if matches!(a[3],0|2|12){
                    if variables.insert(a[2],(a[1],a[3])).is_some(){return Err("duplicate resource variable".into());}
                }else if a[3]==9{push_constants=true;}
            },
            71 if n>=3&&matches!(a[2],2|3|24|33|34)=>{
                if !id(a[1]){return Err("invalid resource decoration ID".into());}
                let d=decorations.entry(a[1]).or_default();
                match a[2]{
                    2 if n==3=>{if d.block{return Err("duplicate Block".into());}d.block=true;},
                    3 if n==3=>{if d.buffer_block{return Err("duplicate BufferBlock".into());}d.buffer_block=true;},
                    24 if n==3=>{d.readonly=true;},
                    33|34 if n==4=>{let slot=if a[2]==33{&mut d.binding}else{&mut d.set};if slot.replace(a[3]).is_some(){return Err("duplicate descriptor coordinate".into());}},
                    _=>return Err("invalid resource decoration".into()),
                }
            },
            72 if n==4&&a[3]==24=>{if !id(a[1]){return Err("invalid resource member".into());}members.insert((a[1],a[2]));},
            73..=75=>return Err("grouped resource decorations unsupported".into()),
            _=>{},
        }
        i+=n;
    }
    if entries!=1||models!=1||variables.len()>128{return Err("resource entry/model or descriptor limit".into());}
    if decorations.iter().any(|(key,d)|(d.set.is_some()||d.binding.is_some())&&!variables.contains_key(key)){
        return Err("descriptor coordinate without resource variable".into());
    }
    let mut bindings=Vec::new();let mut unique=BTreeSet::new();
    for (var,(pointer,storage)) in variables{
        let d=decorations.get(&var).ok_or("missing resource coordinates")?;
        let (set,binding)=(d.set.ok_or("missing descriptor set")?,d.binding.ok_or("missing descriptor binding")?);
        if !unique.insert((set,binding))&&variables_out.is_none(){return Err("duplicate physical descriptor coordinate".into());}
        let Some(&Type::Pointer(actual,mut base))=types.get(&pointer)else{return Err("missing resource pointer".into());};
        if actual!=storage{return Err("resource pointer storage mismatch".into());}
        let mut count=1u32;
        // Unsized descriptor arrays retain their element type and use a
        // zero extent sentinel. Nested runtime arrays remain unsupported.
        for depth in 0..=4{
            match types.get(&base){
                Some(&Type::Array(element,length))=>{
                    if depth==4{return Err("resource array nesting limit".into());}
                    let &(integer,n)=constants.get(&length).ok_or("nonliteral descriptor array length")?;
                    if !matches!(types.get(&integer),Some(Type::Int(_)))||n==0{return Err("invalid descriptor array length".into());}
                    count=count.checked_mul(n).filter(|n|*n<=4096).ok_or("descriptor array budget")?;base=element;
                },
                Some(&Type::RuntimeArray(element))=>{
                    if !allow_runtime||depth!=0||matches!(types.get(&element),Some(Type::Array(..)|Type::RuntimeArray(..))){
                        return Err("runtime descriptor array requires explicit bindless ABI".into());
                    }
                    base=element;count=0;break;
                },
                _=>break,
            }
        }
        let (kind,image)=match (storage,types.get(&base)){
            (0,Some(Type::Sampler))=>(DescriptorKind::Sampler,None),
            (0,Some(&Type::Image(sampled,mut shape))) if matches!(sampled,1|2)=>{
                // Resolve the sampled scalar ID to a stable numeric class:
                // 1 float, 2 signed integer, 3 unsigned integer.
                shape.sampled_type=match types.get(&shape.sampled_type){
                    Some(Type::Float)=>1,Some(Type::Int(true))=>2,Some(Type::Int(false))=>3,
                    _=>return Err("unsupported image sampled scalar".into()),
                };
                (if sampled==1{DescriptorKind::SampledImage}else{DescriptorKind::StorageImage},Some(shape))
            },
            (0,Some(Type::Combined))=>return Err("combined image/sampler needs explicit lowering".into()),
            (2|12,Some(&Type::Struct(n))) if n>0=>{
                let block=decorations.get(&base).ok_or("missing resource block decoration")?;
                if block.block&&block.buffer_block{return Err("ambiguous resource block".into());}
                let kind=if storage==2&&block.block{DescriptorKind::ConstantBuffer}
                    else if (storage==12&&block.block)||(storage==2&&block.buffer_block){
                        if d.readonly||(0..n).all(|m|members.contains(&(base,m))){DescriptorKind::ReadBuffer}else{DescriptorKind::WriteBuffer}
                    }else{return Err("resource block/storage mismatch".into());};
                (kind,None)
            },
            _=>return Err("unsupported resource descriptor type".into()),
        };
        let reflected=Binding{set,binding,kind,count,image};
        if let Some(out)=variables_out.as_deref_mut(){out.insert(var,reflected);}
        bindings.push(reflected);
    }
    bindings.sort_by_key(|b|(b.set,b.binding));
    Ok(Inventory{bindings,push_constants})
}
/// Normalization may remove unused resources, but may not introduce,
/// duplicate or mutate any descriptor coordinate or reflected shape.
/// Compare as a multiset: the pre-lowering compiler can use typed aliases.
pub(crate) fn validate_graphics_normalization(original:&[u32],candidate:&[u32],model:u32)->Result<()>{
    let mut a=BTreeMap::new();let mut b=BTreeMap::new();
    let original=reflect_impl(original,model,true,Some(&mut a))?;
    let candidate=reflect_impl(candidate,model,true,Some(&mut b))?;
    if candidate.push_constants&&!original.push_constants{return Err("normalization introduced push constants".into());}
    let mut available=original.bindings;
    for binding in candidate.bindings{
        let at=available.iter().position(|v|*v==binding).ok_or("normalization changed descriptor inventory")?;
        available.swap_remove(at);
    }
    Ok(())
}
/// A stable descriptor-bank namespace for the Leonida bindless graphics
/// ABI. Each bank must use the SAME lookup index as the original shared
/// array. This transform does not authorize an allocation, fallback view,
/// missing resource, or root-data mapping. A caller must supply a compatible
/// typed image bank and independently validate the resulting SPIR-V.
#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub(crate) struct SampledBank{pub binding:u32,pub arrayed:bool,pub scalar:u32}
pub(crate) fn lower_graphics_sampled_banks(words:&[u32],model:u32)->Result<(Vec<u32>,Vec<SampledBank>)>{
    if !matches!(model,0|4){return Err("sampled bank requires graphics stage".into());}
    let mut variables=BTreeMap::new();
    reflect_impl(words,model,true,Some(&mut variables))?;
    let mut changes=BTreeMap::new();let mut banks=BTreeSet::new();
    let mut occupied=BTreeSet::new();
    for (&id,b) in &variables{
        if b.set==0&&matches!(b.binding,0|3)&&b.kind==DescriptorKind::SampledImage&&b.count==0{
            let shape=b.image.ok_or("missing sampled bank shape")?;
            if shape.dim!=1||shape.depth!=0||shape.multisampled||shape.format!=0||
                shape.arrayed!=(b.binding==3)||!(1..=3).contains(&shape.sampled_type){
                return Err("unsupported Leonida sampled bank shape".into());
            }
            // Stable across independently translated stages and pipeline variants.
            let binding=16+3*u32::from(shape.arrayed)+(shape.sampled_type-1);
            let bank=SampledBank{binding,arrayed:shape.arrayed,scalar:shape.sampled_type};
            if !banks.insert(bank)||!occupied.insert((0,binding)){
                return Err("duplicate typed sampled bank".into());
            }
            changes.insert(id,(b.binding,binding));
        }else if !occupied.insert((b.set,b.binding)){
            return Err("unrelated graphics descriptor alias".into());
        }
    }
    let mut lowered=words.to_vec();
    let mut seen=BTreeSet::new();let mut i=5;
    while i<lowered.len(){
        let n=(lowered[i]>>16) as usize;
        if lowered[i]&65535==71&&n==4&&lowered[i+2]==33{
            if let Some(&(old,new))=changes.get(&lowered[i+1]){
                if lowered[i+3]!=old||!seen.insert(lowered[i+1]){
                    return Err("sampled bank binding decoration mismatch".into());
                }
                lowered[i+3]=new;
            }
        }
        i+=n;
    }
    if seen.len()!=changes.len(){return Err("missing sampled bank binding decoration".into());}
    // The ordinary strict reflector still rejects all unhandled aliases.
    let mut actual=BTreeMap::new();
    reflect_impl(&lowered,model,true,Some(&mut actual))?;
    reflect_graphics(&lowered,model)?;
    if actual.len()!=variables.len(){return Err("sampled bank resource count changed".into());}
    for (id,mut original) in variables{
        if let Some(&(_,binding))=changes.get(&id){original.binding=binding;}
        if actual.get(&id)!=Some(&original){return Err("sampled bank changed resource semantics".into());}
    }
    Ok((lowered,banks.into_iter().collect()))
}

/// Conservative argument access inventory for the original compiler ABI:
/// push { uint[32] } and optional set 1 binding 0 tail of four DWORDs:
/// the pinned translator emits four individual scalar members; equivalent
/// tightly packed vector/array controls are also supported.
/// Run on independently validated, pre-split SPIR-V. This proves potential
/// argument reads, not which original Xbox register or resource they mean.
/// Direct constant-index chains are narrowed; dynamic indexing and pointer
/// escapes retain all possible words. No dataflow through arbitrary pointer
/// aliases is required because the escape itself consumes the full range.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct GraphicsArgumentReads{pub mask:u64,pub conservative:bool}
pub(crate) fn graphics_argument_reads(words:&[u32],model:u32)->Result<GraphicsArgumentReads>{
    if !matches!(model,0|4){return Err("argument inventory requires graphics stage".into());}
    let mut vars=BTreeMap::new();
    let inv=reflect_impl(words,model,true,Some(&mut vars))?;
    let mut tails=vars.iter().filter(|(_,b)|b.set==1&&b.binding==0);
    let tail=tails.next();
    if tails.next().is_some(){return Err("ambiguous graphics argument tail".into());}
    if tail.is_some_and(|(_,b)|b.kind!=DescriptorKind::ConstantBuffer||b.count!=1){
        return Err("invalid graphics argument tail descriptor".into());
    }
    let mut ints=BTreeSet::new();let mut vectors=BTreeMap::new();let mut arrays=BTreeMap::new();
    let mut structs=BTreeMap::new();let mut ptrs=BTreeMap::new();let mut constants=BTreeMap::new();
    let mut strides=BTreeMap::new();let mut offsets=BTreeMap::new();let mut blocks=BTreeSet::new();
    let mut globals=BTreeMap::new();
    let mut i=5;
    while i<words.len(){
        let n=(words[i]>>16) as usize;let op=words[i]&65535;let a=&words[i..i+n];
        match op{
            21 if n==4&&a[2]==32=>{ints.insert(a[1]);},
            23 if n==4=>{vectors.insert(a[1],(a[2],a[3]));},
            28 if n==4=>{arrays.insert(a[1],(a[2],a[3]));},
            30 if n>=2=>{structs.insert(a[1],a[2..].to_vec());},
            32 if n==4=>{ptrs.insert(a[1],(a[2],a[3]));},
            43 if n==4=>{constants.insert(a[2],(a[1],a[3]));},
            46 if n==3=>{constants.insert(a[2],(a[1],0));},
            59 if n==4&&matches!(a[3],2|9)=>{globals.insert(a[2],(a[1],a[3]));},
            71 if n==3&&a[2]==2=>{blocks.insert(a[1]);},
            71 if n==4&&a[2]==6=>{if strides.insert(a[1],a[3]).is_some(){return Err("duplicate argument stride".into());}},
            72 if n==5&&a[3]==35=>{if offsets.insert((a[1],a[2]),a[4]).is_some(){return Err("duplicate argument offset".into());}},
            _=>{},
        }
        i+=n;
    }
    let literal=|id:u32|constants.get(&id).filter(|(ty,_)|ints.contains(ty)).map(|(_,v)|*v);
    // Each pointer is a contiguous range in the 36-word original ABI.
    // depth 0 = single-member block, 1 = array/vector, 2 = scalar,
    // 3 = flat block with individually addressed DWORD members.
    #[derive(Clone,Copy)]
    struct Region{first:u32,count:u32,depth:u32}
    impl Region{fn mask(self)->u64{((1u64<<self.count)-1)<<self.first}}
    let mut regions=BTreeMap::<u32,Region>::new();
    let mut push_count=0;
    for (&var,&(ptr,storage)) in &globals{
        let is_push=storage==9;
        if !is_push&&tail.map(|(v,_)|*v)!=Some(var){continue;}
        if is_push{push_count+=1;}
        let &(actual,block)=ptrs.get(&ptr).ok_or("missing argument block pointer")?;
        let members=structs.get(&block).ok_or("missing argument block structure")?;
        if actual!=storage||!blocks.contains(&block)||offsets.get(&(block,0))!=Some(&0)||
            offsets.keys().filter(|(b,_)|*b==block).count()!=members.len(){
            return Err("unsupported graphics argument block layout".into());
        }
        let count=if is_push{32}else{4};
        let flat_tail=!is_push&&members.len()==4&&members.iter().enumerate().all(|(i,ty)|
            ints.contains(ty)&&offsets.get(&(block,i as u32))==Some(&(4*i as u32)));
        if !flat_tail{
            if members.len()!=1{return Err("unsupported graphics argument word layout".into());}
            let ty=members[0];
            let packed_array=arrays.get(&ty).is_some_and(|(element,length)|
                ints.contains(element)&&literal(*length)==Some(count)&&strides.get(&ty)==Some(&4));
            let packed_tail=!is_push&&vectors.get(&ty).is_some_and(|(element,width)|ints.contains(element)&&*width==4);
            if !packed_array&&!packed_tail{return Err("unsupported graphics argument word layout".into());}
        }
        regions.insert(var,Region{first:if is_push{0}else{32},count,depth:if flat_tail{3}else{0}});
    }
    if push_count>1||(push_count==1)!=inv.push_constants||tail.is_some_and(|(v,_)|!regions.contains_key(v)){
        return Err("missing or ambiguous graphics argument variables".into());
    }
    let mut result=GraphicsArgumentReads{mask:0,conservative:false};
    let mut in_function=false;i=5;
    while i<words.len(){
        let n=(words[i]>>16) as usize;let op=words[i]&65535;let a=&words[i..i+n];
        if op==54{in_function=true;}
        if op==56{in_function=false;}
        if in_function{
            if matches!(op,65|66)&&n>=5&&regions.contains_key(&a[3]){
                let original=regions[&a[3]];let mut r=original;let mut exact=true;
                for &index in &a[4..]{
                    match (r.depth,literal(index)){
                        (0,Some(0))=>r.depth=1,
                        (1|3,Some(k)) if k<r.count=>{r.first+=k;r.count=1;r.depth=2;},
                        _=>{exact=false;break;},
                    }
                }
                if !exact{
                    // Includes dynamic and unsupported/out-of-range chains.
                    result.mask|=original.mask();result.conservative=true;
                    r=original;
                }
                if regions.insert(a[2],r).is_some(){return Err("duplicate argument pointer result".into());}
                // Other operands are IDs, except no literal indices occur
                // in these access-chain instructions. A tracked pointer in
                // any index is outside the independently supported subset.
                for v in &a[4..]{if let Some(r)=regions.get(v){result.mask|=r.mask();result.conservative=true;}}
            }else if op==61&&n>=4&&regions.contains_key(&a[3]){
                result.mask|=regions[&a[3]].mask();
            }else{
                // Calls, copies, stores, Phi, Select, pointer conversions
                // and unknown instructions all fail conservatively. A
                // literal colliding with an ID can only enlarge the mask.
                for v in &a[1..]{if let Some(r)=regions.get(v){result.mask|=r.mask();result.conservative=true;}}
            }
        }
        i+=n;
    }
    Ok(result)
}

/// Adapt the compiler's 32-DWORD vertex push block to the split native
/// graphics ABI. Preserve the actual access chains and shader operations;
/// change only pointer storage classes and descriptor decorations.
/// Only a proven tightly packed block is accepted. Call spirv-val on the
/// returned module before pipeline construction; this is not a verifier
/// of pointer provenance or original guest resource semantics.
pub(crate) fn lower_split_vertex_arguments(words:&[u32])->Result<Vec<u32>>{
    let mut vars=BTreeMap::new();
    let inv=reflect_impl(words,0,true,Some(&mut vars))?;
    if words[1]<0x00010300||vars.len()>1{
        return Err("unsupported split vertex module profile".into());
    }
    let tail=match vars.iter().next(){
        Some((&id,b)) if (b.set,b.binding,b.kind,b.count)==(1,0,DescriptorKind::ConstantBuffer,1)=>Some(id),
        Some(_)=>return Err("unexpected vertex tail descriptor".into()),
        None=>None,
    };
    // Optimized modules may have dropped the entire argument block or
    // the tail. Only rewrite resources actually present; preserve all
    // existing type, extent and binding checks on the remaining ones.
    if !inv.push_constants{
        if tail.is_none(){return Ok(words.to_vec());}
        let mut out=words.to_vec();let mut rebound=false;let mut at=5;
        while at<out.len(){
            let n=(out[at]>>16) as usize;
            if out[at]&65535==71&&n==4&&Some(out[at+1])==tail&&out[at+2]==33{
                if rebound||out[at+3]!=0{return Err("vertex tail binding mismatch".into());}
                out[at+3]=2;rebound=true;
            }
            at+=n;
        }
        let actual=reflect_graphics(&out,0)?;
        if !rebound||actual.push_constants||actual.bindings.len()!=1||
            !actual.bindings.iter().any(|b|(b.set,b.binding,b.kind,b.count)==(1,2,DescriptorKind::ConstantBuffer,1)){
            return Err("split vertex tail-only reflection mismatch".into());
        }
        return Ok(out);
    }
    let mut ptrs=BTreeMap::new();let mut structs=BTreeMap::new();
    let mut arrays=BTreeMap::new();let mut ints=BTreeSet::new();
    let mut constants=BTreeMap::new();let mut strides=BTreeMap::new();
    let mut offsets=BTreeMap::new();let mut blocks=BTreeSet::new();
    let mut push=None;let mut annotation=None;let mut i=5;
    while i<words.len(){
        let n=(words[i]>>16) as usize;let op=words[i]&65535;let a=&words[i..i+n];
        match op{
            21 if n==4&&a[2]==32=>{ints.insert(a[1]);},
            28 if n==4=>{arrays.insert(a[1],(a[2],a[3]));},
            30 if n>=2=>{structs.insert(a[1],a[2..].to_vec());},
            32 if n==4&&a[2]==9=>{ptrs.insert(a[1],a[3]);},
            43 if n==4=>{constants.insert(a[2],(a[1],a[3]));},
            59 if n>=4&&a[3]==9=>{
                if n!=4||push.replace((a[1],a[2])).is_some(){return Err("ambiguous vertex push variable".into());}
            },
            71 if n>=3=>{
                annotation.get_or_insert(i);
                match (a[2],n){
                    (2,3)=>{blocks.insert(a[1]);},
                    (6,4)=>{if strides.insert(a[1],a[3]).is_some(){return Err("duplicate vertex array stride".into());}},
                    _=>{}
                }
            },
            72 if n>=4=>{
                annotation.get_or_insert(i);
                if a[3]==35&&n==5&&offsets.insert((a[1],a[2]),a[4]).is_some(){
                    return Err("duplicate vertex member offset".into());
                }
            },
            _=>{}
        }
        i+=n;
    }
    let (ptr,var)=push.ok_or("missing vertex push variable")?;
    let block=*ptrs.get(&ptr).ok_or("missing vertex push pointer")?;
    let members=structs.get(&block).ok_or("missing vertex push structure")?;
    if !blocks.contains(&block)||members.len()!=1||offsets.get(&(block,0))!=Some(&0){
        return Err("unsupported vertex push block layout".into());
    }
    let array=members[0];
    let (element,length)=*arrays.get(&array).ok_or("missing vertex push array")?;
    let (length_ty,count)=*constants.get(&length).ok_or("nonliteral vertex push array length")?;
    if count!=32||!ints.contains(&element)||!ints.contains(&length_ty)||strides.get(&array)!=Some(&4){
        return Err("unsupported vertex push extent".into());
    }
    let at=annotation.ok_or("missing vertex annotation section")?;
    let mut out=words[..5].to_vec();let mut rebound=false;i=5;
    while i<words.len(){
        let n=(words[i]>>16) as usize;let op=words[i]&65535;
        let mut a=words[i..i+n].to_vec();
        if i==at{
            out.extend([(4<<16)|71,var,34,1,(4<<16)|71,var,33,1,(3<<16)|71,var,24]);
        }
        match op{
            32 if n==4&&a[2]==9=>{a[2]=12;},
            59 if n==4&&a[2]==var=>{a[3]=12;},
            71 if n==4&&Some(a[1])==tail&&a[2]==33=>{
                if a[3]!=0||rebound{return Err("vertex tail binding mismatch".into());}
                a[3]=2;rebound=true;
            },
            // SPIR-V 1.3 only permits input/output variables in entry
            // interfaces. Later versions include the resource variables.
            15 if words[1]<0x00010400=>{
                if a[5..].contains(&var){return Err("unsupported legacy vertex entry interface".into());}
            },
            _=>{}
        }
        out.extend(a);i+=n;
    }
    if rebound!=tail.is_some(){return Err("missing vertex tail binding".into());}
    let actual=reflect_graphics(&out,0)?;
    if actual.push_constants||actual.bindings.len()!=1+usize::from(tail.is_some())||
        !actual.bindings.iter().any(|b|(b.set,b.binding,b.kind,b.count)==(1,1,DescriptorKind::ReadBuffer,1))||
        actual.bindings.iter().any(|b|(b.set,b.binding,b.kind,b.count)==(1,2,DescriptorKind::ConstantBuffer,1))!=tail.is_some(){
        return Err("split vertex reflection mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests{
    use super::*;
    fn op(w:&mut Vec<u32>,code:u32,a:&[u32]){w.push(((a.len() as u32+1)<<16)|code);w.extend_from_slice(a);}
    fn module()->Vec<u32>{
        let mut w=vec![0x07230203,0x00010500,0,100,0];
        op(&mut w,14,&[0,1]);op(&mut w,15,&[5,90,u32::from_le_bytes(*b"main"),0]);
        op(&mut w,21,&[1,32,0]);op(&mut w,22,&[2,32]);op(&mut w,43,&[1,3,3]);
        op(&mut w,30,&[4,1]);op(&mut w,71,&[4,2]);
        op(&mut w,32,&[5,2,4]);op(&mut w,32,&[6,12,4]);
        op(&mut w,25,&[7,2,1,0,1,0,1,0]);op(&mut w,25,&[8,1,1,0,0,0,2,33]);
        op(&mut w,26,&[9]);op(&mut w,28,&[10,7,3]);
        op(&mut w,32,&[11,0,10]);op(&mut w,32,&[12,0,8]);op(&mut w,32,&[13,0,9]);
        for (index,(ptr,storage)) in [(5,2),(6,12),(6,12),(11,0),(12,0),(13,0)].into_iter().enumerate(){
            let var=20+index as u32;
            op(&mut w,59,&[ptr,var,storage]);op(&mut w,71,&[var,34,2]);op(&mut w,71,&[var,33,index as u32]);
        }
        op(&mut w,71,&[21,24]);w
    }
    #[test]fn graphics_argument_inventory(){
        let mut w=vec![0x07230203,0x00010500,0,100,0];
        op(&mut w,14,&[0,1]);op(&mut w,15,&[4,90,u32::from_le_bytes(*b"main"),0]);
        op(&mut w,21,&[1,32,0]);op(&mut w,43,&[1,2,32]);op(&mut w,43,&[1,3,0]);
        op(&mut w,43,&[1,4,7]);op(&mut w,43,&[1,5,3]);
        op(&mut w,28,&[6,1,2]);op(&mut w,71,&[6,6,4]);
        op(&mut w,30,&[7,6]);op(&mut w,71,&[7,2]);op(&mut w,72,&[7,0,35,0]);
        op(&mut w,32,&[8,9,7]);op(&mut w,32,&[9,9,1]);op(&mut w,59,&[8,10,9]);
        op(&mut w,23,&[11,1,4]);op(&mut w,30,&[12,11]);op(&mut w,71,&[12,2]);op(&mut w,72,&[12,0,35,0]);
        op(&mut w,32,&[13,2,12]);op(&mut w,32,&[14,2,1]);op(&mut w,59,&[13,15,2]);
        op(&mut w,71,&[15,34,1]);op(&mut w,71,&[15,33,0]);
        op(&mut w,54,&[80,90,0,81]);
        op(&mut w,65,&[9,20,10,3,4]);op(&mut w,61,&[1,21,20]);
        op(&mut w,66,&[14,22,15,3,5]);op(&mut w,61,&[1,23,22]);
        let base=w.clone();op(&mut w,56,&[]);
        assert_eq!(graphics_argument_reads(&w,4).unwrap(),GraphicsArgumentReads{mask:(1<<7)|(1u64<<35),conservative:false});
        // A mapping cannot choose its own read mask. Stage-independent
        // binary reflection drives the existing argument packer.
        let mut vs=w.clone();
        let mut at=5;while vs[at]&65535!=15{at+=(vs[at]>>16) as usize;}vs[at+1]=0;
        use crate::rootsig::{Binding,Parameter,Signature,GraphicsArgumentPlan};
        let sig=Signature{version:2,flags:0,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Constants{register:0,space:0,words:2}}]};
        let mut wire=b"WHGABI1\0".to_vec();
        for n in [2u32,0,7,34,1,0,0,0,35,34,1,0,1,0]{wire.extend(n.to_le_bytes());}
        let plan=GraphicsArgumentPlan::decode_reflected(&sig,&vs,&w,&wire).unwrap();
        let payload=plan.snapshot_stages(&sig,|stage,_|Some(stage)).unwrap();
        assert_eq!(payload.vertex.push[7],1);assert_eq!(payload.fragment.tail[3],5);
        let mut missing=wire[..40].to_vec();missing[8..12].copy_from_slice(&1u32.to_le_bytes());
        assert!(GraphicsArgumentPlan::decode_reflected(&sig,&vs,&w,&missing).is_err());
        let mut dynamic=base.clone();op(&mut dynamic,65,&[9,24,10,3,50]);op(&mut dynamic,56,&[]);
        assert_eq!(graphics_argument_reads(&dynamic,4).unwrap(),GraphicsArgumentReads{mask:0xffffffff|(1u64<<35),conservative:true});
        let mut escape=base;op(&mut escape,57,&[80,24,91,15]);op(&mut escape,56,&[]);
        assert_eq!(graphics_argument_reads(&escape,4).unwrap(),GraphicsArgumentReads{mask:(1<<7)|(15u64<<32),conservative:true});
        let mut bad=w.clone();op(&mut bad,72,&[7,0,35,4]);assert!(graphics_argument_reads(&bad,4).is_err());
        let mut alias=w.clone();op(&mut alias,59,&[13,16,2]);op(&mut alias,71,&[16,34,1]);op(&mut alias,71,&[16,33,0]);
        assert!(graphics_argument_reads(&alias,4).is_err());
    }
    #[test]fn split_vertex_optional_argument_blocks(){
        let mut w=vec![0x07230203,0x00010500,0,100,0];
        op(&mut w,14,&[0,1]);op(&mut w,15,&[0,90,u32::from_le_bytes(*b"main"),0]);
        assert_eq!(lower_split_vertex_arguments(&w).unwrap(),w);
        let mut push=w.clone();
        op(&mut push,21,&[1,32,0]);op(&mut push,43,&[1,2,32]);
        op(&mut push,28,&[6,1,2]);op(&mut push,71,&[6,6,4]);
        op(&mut push,30,&[7,6]);op(&mut push,71,&[7,2]);op(&mut push,72,&[7,0,35,0]);
        op(&mut push,32,&[8,9,7]);op(&mut push,59,&[8,10,9]);
        let actual=reflect_graphics(&lower_split_vertex_arguments(&push).unwrap(),0).unwrap();
        assert!(!actual.push_constants);assert_eq!(actual.bindings.len(),1);
        assert_eq!((actual.bindings[0].set,actual.bindings[0].binding),(1,1));
        op(&mut w,21,&[1,32,0]);op(&mut w,30,&[12,1,1,1,1]);op(&mut w,71,&[12,2]);
        for i in 0..4{op(&mut w,72,&[12,i,35,4*i]);}
        op(&mut w,32,&[13,2,12]);op(&mut w,59,&[13,15,2]);
        op(&mut w,71,&[15,34,1]);op(&mut w,71,&[15,33,0]);
        let actual=reflect_graphics(&lower_split_vertex_arguments(&w).unwrap(),0).unwrap();
        assert_eq!(actual.bindings.len(),1);assert_eq!((actual.bindings[0].set,actual.bindings[0].binding),(1,2));
    }
    #[test]fn graphics_argument_inventory_translator_flat_tail(){
        // The pinned translator uses OpTypeStruct %uint %uint %uint %uint
        // and a one-index AccessChain into the tail UBO, not a uvec4.
        let mut w=vec![0x07230203,0x00010500,0,100,0];
        op(&mut w,14,&[0,1]);op(&mut w,15,&[4,90,u32::from_le_bytes(*b"main"),0]);
        op(&mut w,21,&[1,32,0]);op(&mut w,43,&[1,2,0]);op(&mut w,43,&[1,3,3]);
        op(&mut w,30,&[12,1,1,1,1]);op(&mut w,71,&[12,2]);
        for i in 0..4{op(&mut w,72,&[12,i,35,4*i]);}
        op(&mut w,32,&[13,2,12]);op(&mut w,32,&[14,2,1]);op(&mut w,59,&[13,15,2]);
        op(&mut w,71,&[15,34,1]);op(&mut w,71,&[15,33,0]);
        op(&mut w,54,&[80,90,0,81]);
        op(&mut w,65,&[14,22,15,2]);op(&mut w,61,&[1,23,22]);
        op(&mut w,65,&[14,24,15,3]);op(&mut w,61,&[1,25,24]);op(&mut w,56,&[]);
        assert_eq!(graphics_argument_reads(&w,4).unwrap(),GraphicsArgumentReads{mask:(1u64<<32)|(1u64<<35),conservative:false});
        let mut bad=w.clone();let mut i=5;
        while i<bad.len(){let n=(bad[i]>>16) as usize;
            if bad[i]&65535==72&&n==5&&bad[i+1]==12&&bad[i+2]==2{bad[i+4]=16;break;}i+=n;}
        assert!(graphics_argument_reads(&bad,4).is_err());
    }
    #[test]fn lower_shared_sampled_arrays_to_stable_typed_banks(){
        let mut w=vec![0x07230203,0x00010500,0,100,0];
        op(&mut w,14,&[0,1]);op(&mut w,15,&[4,90,u32::from_le_bytes(*b"main"),0]);
        op(&mut w,22,&[1,32]);op(&mut w,21,&[2,32,1]);op(&mut w,21,&[3,32,0]);
        for (i,(scalar,arrayed)) in [(1,0),(2,0),(3,0),(1,1),(2,1),(3,1)].into_iter().enumerate(){
            let at=10+4*i as u32;
            op(&mut w,25,&[at,scalar,1,0,arrayed,0,1,0]);
            op(&mut w,29,&[at+1,at]);op(&mut w,32,&[at+2,0,at+1]);
            op(&mut w,59,&[at+2,at+3,0]);op(&mut w,71,&[at+3,34,0]);
            op(&mut w,71,&[at+3,33,3*arrayed]);
        }
        assert!(reflect_graphics(&w,4).is_err());
        let (out,banks)=lower_graphics_sampled_banks(&w,4).unwrap();
        assert_eq!(banks.iter().map(|b|b.binding).collect::<Vec<_>>(),[16,17,18,19,20,21]);
        assert_eq!(out.len(),w.len());
        assert_eq!(out.iter().zip(&w).filter(|(a,b)|a!=b).count(),6);
        assert!(reflect_graphics(&out,4).unwrap().bindings.iter().all(|b|b.count==0));
        assert!(lower_graphics_sampled_banks(&w,5).is_err());
        let mut collision=w.clone();
        op(&mut collision,26,&[80]);op(&mut collision,32,&[81,0,80]);op(&mut collision,59,&[81,82,0]);
        op(&mut collision,71,&[82,34,0]);op(&mut collision,71,&[82,33,16]);
        assert!(lower_graphics_sampled_banks(&collision,4).is_err());
    }
    #[test]fn runtime_array_reflection_preserves_element_type(){
        let w=module();let mut runtime=Vec::from(&w[..5]);let mut i=5;
        while i<w.len(){
            let n=(w[i]>>16) as usize;
            if w[i]&65535==28&&w[i+1]==10{op(&mut runtime,29,&[10,7]);}
            else{runtime.extend_from_slice(&w[i..i+n]);}
            i+=n;
        }
        assert!(reflect(&runtime,5).is_err());
        let got=reflect_graphics(&runtime,5).unwrap();
        assert_eq!(got.bindings[3].count,0);
        assert_eq!(got.bindings[3].kind,DescriptorKind::SampledImage);
        assert_eq!(got.bindings[3].image,reflect(&w,5).unwrap().bindings[3].image);
    }
    #[test]fn reflects_all_six_classes_and_fixed_arrays(){
        let w=module();let got=reflect(&w,5).unwrap();
        use DescriptorKind::*;
        assert_eq!(got.bindings.iter().map(|b|b.kind).collect::<Vec<_>>(),[ConstantBuffer,ReadBuffer,WriteBuffer,SampledImage,StorageImage,Sampler]);
        assert_eq!(got.bindings[3].count,3);
        assert!(got.bindings[3].image.unwrap().arrayed);
        assert_eq!(got.bindings[3].image.unwrap().sampled_type,1);
        assert_eq!(got.bindings[4].image.unwrap().sampled_type,3);
        assert_eq!(got.bindings[4].image.unwrap().format,33);
        assert!(!got.push_constants);
        let mut bad=w.clone();op(&mut bad,71,&[20,33,1]);assert!(reflect(&bad,5).is_err());
        let mut bad=w.clone();op(&mut bad,71,&[99,33,1]);assert!(reflect(&bad,5).is_err());
        assert!(reflect(&w,4).is_err());
        let mut bad=w.clone();bad.push(0);assert!(reflect(&bad,5).is_err());
    }
}

/// A root constant is a raw DWORD. Preserve the existing compute singleton
/// contract while sharing the packed-layout validator with graphics.
pub(crate) fn singleton_root_uniform(words:&[u32],set:u32,binding:u32)->bool{
    packed_root_uniform(words,5,set,binding,1)
}
/// Prove an exact contiguous 32-bit uniform block for a declared root
/// constant extent. Only scalar/vector members are supported; no arrays,
/// matrices, padding, offsets inferred from types or descriptor aliases.
/// This validates layout, not the original shader's resource identity.
pub(crate) fn packed_root_uniform(words:&[u32],model:u32,set:u32,binding:u32,dwords:u32)->bool{
    if !matches!(model,0|4|5)||!(1..=64).contains(&dwords){return false;}
    let Ok(inventory)=(if model==5{reflect(words,model)}else{reflect_graphics(words,model)}) else{return false;};
    if !inventory.bindings.iter().any(|b|b.set==set&&b.binding==binding&&
        b.kind==DescriptorKind::ConstantBuffer&&b.count==1){return false;}
    let mut scalars=BTreeSet::new();
    let mut vectors=BTreeMap::new();
    let mut structs=BTreeMap::<u32,Vec<u32>>::new();let mut pointers=BTreeMap::new();
    let mut variables=BTreeMap::new();let mut sets=BTreeMap::new();let mut binds=BTreeMap::new();
    let mut offsets=BTreeMap::new();let mut other_members=BTreeSet::new();
    let mut i=5;
    while i<words.len(){
        let n=(words[i]>>16) as usize;let a=&words[i..i+n];
        match words[i]&65535{
            21 if n==4&&a[2]==32&&a[3]<=1=>{scalars.insert(a[1]);},
            22 if n==3&&a[2]==32=>{scalars.insert(a[1]);},
            23 if n==4&&(2..=4).contains(&a[3])=>{if vectors.insert(a[1],(a[2],a[3])).is_some(){return false;}},
            30 if n>=3&&n<=66=>{if structs.insert(a[1],a[2..].to_vec()).is_some(){return false;}},
            32 if n==4&&a[2]==2=>{pointers.insert(a[1],a[3]);},
            59 if n==4&&a[3]==2=>{variables.insert(a[2],a[1]);},
            71 if n==4&&a[2]==33=>{binds.insert(a[1],a[3]);},
            71 if n==4&&a[2]==34=>{sets.insert(a[1],a[3]);},
            72 if n==5&&a[3]==35=>{
                if offsets.insert((a[1],a[2]),a[4]).is_some(){return false;}
            },
            72 if n>=4=>{other_members.insert(a[1]);},
            _=>{},
        }
        i+=n;
    }
    let mut matching=variables.iter().filter(|(v,_)|sets.get(*v)==Some(&set)&&binds.get(*v)==Some(&binding));
    let Some((_,ptr))=matching.next() else{return false;};
    if matching.next().is_some(){return false;}
    let Some(block)=pointers.get(ptr) else{return false;};
    let Some(members)=structs.get(block) else{return false;};
    if other_members.contains(block)||offsets.keys().filter(|(b,_)|b==block).count()!=members.len(){return false;}
    let mut cursor=0u32;
    for (index,ty) in members.iter().enumerate(){
        let size=if scalars.contains(ty){1}else if let Some(&(component,width))=vectors.get(ty){
            if !scalars.contains(&component){return false;}width
        }else{return false;};
        if offsets.get(&(*block,index as u32))!=Some(&(cursor*4)){return false;}
        cursor+=size;
        if cursor>dwords{return false;}
    }
    cursor==dwords
}
#[cfg(test)]
mod singleton_root_tests{
    use super::*;
    fn op(w:&mut Vec<u32>,code:u32,a:&[u32]){w.push(((a.len() as u32+1)<<16)|code);w.extend_from_slice(a);}
    fn module(offset:u32,vector:bool)->Vec<u32>{
        let mut w=vec![0x07230203,0x00010500,0,100,0];
        op(&mut w,14,&[0,1]);op(&mut w,15,&[5,90,u32::from_le_bytes(*b"main"),0]);
        op(&mut w,21,&[1,32,0]);op(&mut w,23,&[2,1,4]);
        op(&mut w,30,&[4,if vector{2}else{1}]);op(&mut w,71,&[4,2]);
        op(&mut w,72,&[4,0,35,offset]);op(&mut w,32,&[5,2,4]);
        op(&mut w,59,&[5,6,2]);op(&mut w,71,&[6,34,0]);op(&mut w,71,&[6,33,2055]);w
    }
    #[test]fn packed_graphics_block_layout(){
        fn pair(model:u32,offset:u32,vector:bool)->Vec<u32>{
            let mut w=vec![0x07230203,0x00010500,0,100,0];
            op(&mut w,14,&[0,1]);op(&mut w,15,&[model,90,u32::from_le_bytes(*b"main"),0]);
            op(&mut w,21,&[1,32,0]);op(&mut w,22,&[2,32]);op(&mut w,23,&[3,1,2]);
            if vector{op(&mut w,30,&[4,3]);}else{op(&mut w,30,&[4,1,2]);}
            op(&mut w,71,&[4,2]);op(&mut w,72,&[4,0,35,0]);
            if !vector{op(&mut w,72,&[4,1,35,offset]);}
            op(&mut w,32,&[5,2,4]);op(&mut w,59,&[5,6,2]);
            op(&mut w,71,&[6,34,0]);op(&mut w,71,&[6,33,500]);w
        }
        for stage in [0,4,5]{
            assert!(packed_root_uniform(&pair(stage,4,false),stage,0,500,2));
            assert!(packed_root_uniform(&pair(stage,4,true),stage,0,500,2));
            assert!(!packed_root_uniform(&pair(stage,8,false),stage,0,500,2));
            assert!(!packed_root_uniform(&pair(stage,0,false),stage,0,500,2));
            assert!(!packed_root_uniform(&pair(stage,4,false),stage,0,500,1));
            assert!(!packed_root_uniform(&pair(stage,4,true),stage,0,500,3));
        }
    }
    #[test]fn singleton_block_layout(){
        assert!(singleton_root_uniform(&module(0,false),0,2055));
        assert!(!singleton_root_uniform(&module(4,false),0,2055));
        assert!(!singleton_root_uniform(&module(0,true),0,2055));
        assert!(!singleton_root_uniform(&module(0,false),1,2055));
        let mut bad=module(0,false);op(&mut bad,72,&[4,0,35,0]);
        assert!(!singleton_root_uniform(&bad,0,2055));
    }
}
