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
fn scalar(values:&BTreeMap<u32,Value>,id:u32)->Option<u64>{
    match values.get(&id)?{Value::Scalar(v)=>Some(*v),_=>None}
}
fn mask(width:u32)->Option<u64>{match width{32=>Some(u32::MAX as u64),64=>Some(u64::MAX),_=>None}}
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
    use crate::rootsig::DescriptorKind;
    let inventory=crate::shader_reflection::reflect_graphics(words,model)?;
    let reads=crate::shader_reflection::graphics_argument_reads(words,model)?;
    if reads.conservative||inventory.bindings.iter().any(|b|
        (b.set,b.binding,b.kind,b.count)!=(1,0,DescriptorKind::ConstantBuffer,1)){
        return Err("unsupported physical-read argument ABI".into());
    }
    let mut instructions=Vec::new();let mut at=5;
    while at<words.len(){
        let n=(words[at]>>16) as usize;
        if n==0||n>words.len()-at{return Err("physical proof instruction extent".into());}
        instructions.push((words[at]&65535,&words[at..at+n]));at+=n;
    }
    let mut ints=BTreeMap::new();let mut vectors=BTreeMap::new();
    let mut pointers=BTreeMap::new();let mut structs=BTreeMap::new();
    let mut physical=BTreeMap::new();let mut converted=BTreeSet::new();
    let mut sets=BTreeMap::new();let mut bindings=BTreeMap::new();
    let mut memory_model=None;
    for &(op,a) in &instructions{
        match op{
            14 if a.len()==3=>{if memory_model.replace(a[1]).is_some(){return Err("duplicate memory model".into());}},
            21 if a.len()==4=>{ints.insert(a[1],a[2]);},
            23 if a.len()==4=>{vectors.insert(a[1],(a[2],a[3]));},
            30 if a.len()>=2=>{structs.insert(a[1],a.len()-2);},
            32 if a.len()==4=>{
                pointers.insert(a[1],(a[2],a[3]));
                if a[2]==5349{physical.insert(a[1],a[3]);}
            },
            39=>return Err("forward pointer not supported by physical proof".into()),
            71 if a.len()==4&&a[2]==34=>{sets.insert(a[1],a[3]);},
            71 if a.len()==4&&a[2]==33=>{bindings.insert(a[1],a[3]);},
            _=>{},
        }
    }
    if !matches!(memory_model,Some(0|5348)){return Err("unsupported physical memory model".into());}
    for &(op,a) in &instructions{
        if op==120&&a.len()==4&&physical.contains_key(&a[1]){converted.insert(a[2]);}
    }
    // A validated module cannot use a physical pointer without its type
    // or a value of that type. Permit only direct conversion and load;
    // reject all aliasing/escape paths, including calls, phi and stores.
    // Unknown literal collisions can only cause conservative rejection.
    for &(op,a) in &instructions{
        for (i,id) in a.iter().enumerate().skip(1){
            if physical.contains_key(id){
                if !matches!((op,i),(32,1)|(120,1)|(5,1)|(71,1)){
                    return Err("physical pointer type escape".into());
                }
            }
            if converted.contains(id){
                if !matches!((op,i),(120,2)|(61,3)|(5,1)|(71,1)){
                    return Err("physical pointer value escape".into());
                }
            }
        }
    }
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
    let mut addresses=BTreeMap::<u32,(u64,u32)>::new();
    let mut loads=0usize;
    for &(op,a) in &instructions{
        let n=a.len();
        match op{
            59 if n==4&&(a[3]==9||(a[3]==2&&sets.get(&a[2])==Some(&1)&&bindings.get(&a[2])==Some(&0)))=>{
                let &(_,block)=pointers.get(&a[1]).ok_or("missing argument pointer type")?;
                let count=if a[3]==9{32}else{4};
                let flat=count==4&&structs.get(&block)==Some(&4);
                arg_regions.insert(a[2],ArgRegion{first:if count==32{0}else{32},count,level:if flat{3}else{0}});
            },
            43 if n==4&&ints.get(&a[1])==Some(&32)=>{values.insert(a[2],Value::Scalar(a[3] as u64));},
            43 if n==5&&ints.get(&a[1])==Some(&64)=>{values.insert(a[2],Value::Scalar(a[3] as u64|((a[4] as u64)<<32)));},
            46 if n==3&&ints.get(&a[1]).is_some_and(|w|mask(*w).is_some())=>{values.insert(a[2],Value::Scalar(0));},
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
            80 if n>=5=>{
                if let Some((32,count))=shape(a[1]){
                    if count>1&&n==3+count as usize{
                        if let Some(v)=a[3..].iter().map(|id|scalar(&values,*id).and_then(|v|u32::try_from(v).ok())).collect::<Option<Vec<_>>>(){
                            values.insert(a[2],Value::Words(v));
                        }
                    }
                }
            },
            81 if n==5=>{
                if let Some(Value::Words(v))=values.get(&a[3]){
                    if let Some(&w)=v.get(a[4] as usize){values.insert(a[2],Value::Scalar(w as u64));}
                }
            },
            83 if n==4=>{if let Some(v)=values.get(&a[3]).cloned(){values.insert(a[2],v);}},
            113 if n==4=>{
                if let (Some(v),Some(m))=(scalar(&values,a[3]),ints.get(&a[1]).and_then(|w|mask(*w))){
                    values.insert(a[2],Value::Scalar(v&m));
                }
            },
            124 if n==4=>{
                let v=match (shape(a[1]),values.get(&a[3])){
                    (Some((64,1)),Some(Value::Words(v))) if v.len()==2=>Some(Value::Scalar(v[0] as u64|((v[1] as u64)<<32))),
                    (Some((32,2)),Some(Value::Scalar(v)))=>Some(Value::Words(vec![*v as u32,(*v>>32) as u32])),
                    _=>None,
                };
                if let Some(v)=v{values.insert(a[2],v);}
            },
            128|130|132|194|196|197|198|199 if n==5=>{
                if let (Some(x),Some(y),Some(&w))=(scalar(&values,a[3]),scalar(&values,a[4]),ints.get(&a[1])){
                    if let Some(m)=mask(w){
                        let v=match op{
                            128=>x.wrapping_add(y),130=>x.wrapping_sub(y),132=>x.wrapping_mul(y),
                            194 if y<w as u64=>(x&m)>>y,196 if y<w as u64=>x<<y,
                            197=>x|y,198=>x^y,199=>x&y,_=>continue,
                        };
                        values.insert(a[2],Value::Scalar(v&m));
                    }
                }
            },
            120 if n==4&&physical.contains_key(&a[1])=>{
                let address=scalar(&values,a[3]).ok_or("dynamic physical pointer")?;
                addresses.insert(a[2],(address,physical[&a[1]]));
            },
            61 if n>=4&&converted.contains(&a[3])=>{
                let (address,ty)=*addresses.get(&a[3]).ok_or("unresolved physical pointer")?;
                let (w,count)=shape(ty).ok_or("unsupported physical load type")?;
                if ty!=a[1]||n!=6||a[4]!=2{return Err("physical load requires explicit alignment".into());}
                let bytes=u64::from(w*count/8);
                let alignment=u64::from(a[5]);
                if alignment<u64::from(w/8){return Err("physical load scalar alignment".into());}
                if let Some(data)=read_region(regions,address,bytes,alignment)?{
                    if let Some(v)=decode(ty,data){values.insert(a[2],v);}
                }
                loads+=1;if loads>4096{return Err("physical read proof budget".into());}
            },
            _=>{},
        }
    }
    if memory_model==Some(5348)&&loads==0{return Err("physical module without verified loads".into());}
    Ok(loads)
}

#[cfg(test)]
mod tests{
    use super::*;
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
