// SPDX-License-Identifier: GPL-3.0-only
//! Bounded VS/PS interface reflection for translated SPIR-V. A structural
//! cross-stage gate, not a replacement for spirv-val or driver validation.
//! Supports 32-bit scalar/vector location variables and built-in blocks.
//! Matrices, user interface blocks, arrays and 64-bit locations are rejected
//! explicitly until their location-consumption rules are implemented.
use std::collections::{BTreeMap,BTreeSet};

type Result<T> = std::result::Result<T,String>;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum Scalar { Float, Signed, Unsigned }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Shape { scalar:Scalar, lanes:u32 }
#[derive(Clone,Debug)]
enum Type { Scalar(Scalar), Vector(u32,u32), Pointer(u32,u32), Struct(u32) }
#[derive(Clone,Copy,Debug,Default)]
struct Decoration { location:Option<u32>,component:Option<u32>,builtin:Option<u32>,index:Option<u32>,flat:bool }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Variable { shape:Shape, flat:bool }
#[derive(Default)]
struct Interface {
    inputs:BTreeMap<(u32,u32),Variable>,
    outputs:BTreeMap<(u32,u32),Variable>,
}
fn reflect(words:&[u32],model:u32)->Result<Interface>{
    if words.len()<5||words.len()>262144||words[0]!=0x07230203||
        words[3]==0||words[3]>1048576||words[4]!=0{return Err("invalid stage module header".into());}
    let id=|v:u32|v!=0&&v<words[3];
    let mut types=BTreeMap::new();let mut vars=BTreeMap::new();
    let mut decorations=BTreeMap::<u32,Decoration>::new();
    let mut member_builtins=BTreeSet::new();
    let mut entry=None;
    let mut at=5;
    while at<words.len(){
        let n=(words[at]>>16) as usize;let op=words[at]&65535;
        if n==0||n>words.len()-at{return Err("invalid stage instruction extent".into());}
        let a=&words[at..at+n];
        let mut ty=|i:u32,t:Type|->Result<()>{
            if !id(i)||types.insert(i,t).is_some(){return Err("duplicate or invalid stage type".into());}Ok(())
        };
        match op{
            15=>{
                if n<5||a[1]!=model||!id(a[2])||a[3]!=u32::from_le_bytes(*b"main")||a[4]!=0||entry.is_some(){
                    return Err("unsupported stage entry point".into());
                }
                let mut ids=BTreeSet::new();
                for &v in &a[5..]{if !id(v)||!ids.insert(v){return Err("invalid stage interface ID".into());}}
                entry=Some(ids);
            },
            21 if n==4&&a[2]==32&&a[3]<=1=>ty(a[1],Type::Scalar(if a[3]==0{Scalar::Unsigned}else{Scalar::Signed}))?,
            22 if n==3&&a[2]==32=>ty(a[1],Type::Scalar(Scalar::Float))?,
            23 if n==4=>ty(a[1],Type::Vector(a[2],a[3]))?,
            30 if n>=2=>ty(a[1],Type::Struct((n-2) as u32))?,
            32 if n==4=>ty(a[1],Type::Pointer(a[2],a[3]))?,
            59 if n==4||n==5=>{
                if !id(a[2])||vars.insert(a[2],(a[1],a[3])).is_some(){return Err("duplicate or invalid stage variable".into());}
            },
            71 if n>=3&&matches!(a[2],11|14|30|31|32)=>{
                if !id(a[1]){return Err("invalid stage decoration ID".into());}
                let d=decorations.entry(a[1]).or_default();
                if a[2]==14{
                    if n!=3||d.flat{return Err("invalid flat decoration".into());}d.flat=true;
                }else{
                    if n!=4{return Err("invalid location decoration".into());}
                    let dest=match a[2]{11=>&mut d.builtin,30=>&mut d.location,31=>&mut d.component,32=>&mut d.index,_=>unreachable!()};
                    if dest.replace(a[3]).is_some(){return Err("duplicate stage decoration".into());}
                }
            },
            72 if n>=4&&a[3]==11=>{
                if n!=5||!id(a[1])||!member_builtins.insert((a[1],a[2])){return Err("invalid member builtin".into());}
            },
            73..=75=>return Err("grouped stage decorations unsupported".into()),
            _=>{},
        }
        at+=n;
    }
    let entry=entry.ok_or("missing stage entry")?;
    let mut result=Interface::default();
    let mut occupied=[BTreeSet::new(),BTreeSet::new()];
    for var in entry{
        let &(ptr,storage)=vars.get(&var).ok_or("stage entry references non-variable")?;
        if !matches!(storage,1|3){continue;} // SPIR-V 1.4 also lists resource variables.
        let Type::Pointer(s,base)=*types.get(&ptr).ok_or("missing stage pointer")? else{return Err("invalid stage pointer".into());};
        if s!=storage{return Err("stage pointer storage mismatch".into());}
        let d=decorations.get(&var).copied().unwrap_or_default();
        if d.builtin.is_some(){
            if d.location.is_some()||d.component.is_some()||d.index.is_some(){return Err("builtin with user location".into());}
            continue;
        }
        let base_type=types.get(&base).ok_or("unsupported stage interface type")?;
        if let Type::Struct(n)=base_type{
            if d.location.is_none()&&*n>0&&(0..*n).all(|m|member_builtins.contains(&(base,m))){continue;}
            return Err("user interface blocks unsupported".into());
        }
        let shape=match *base_type{
            Type::Scalar(s)=>Shape{scalar:s,lanes:1},
            Type::Vector(t,n) if (2..=4).contains(&n)=>{
                let Some(Type::Scalar(s))=types.get(&t) else{return Err("unsupported vector component".into());};
                Shape{scalar:*s,lanes:n}
            },
            _=>return Err("unsupported stage interface shape".into()),
        };
        let location=d.location.ok_or("stage user variable missing location")?;
        let component=d.component.unwrap_or(0);
        if location>=4096||component>=4||component+shape.lanes>4||d.index.unwrap_or(0)!=0{
            return Err("stage location exceeds supported interface".into());
        }
        let side=usize::from(storage==3);
        for lane in component..component+shape.lanes{
            if !occupied[side].insert((location,lane)){return Err("overlapping stage location".into());}
        }
        let dst=if storage==1{&mut result.inputs}else{&mut result.outputs};
        dst.insert((location,component),Variable{shape,flat:d.flat});
    }
    Ok(result)
}
/// The current draw route has no vertex input bindings and one color
/// attachment. Reflect its output class independently of the PSO format.
fn raster_output_class(vs:&[u32],ps:&[u32])->Result<Option<Scalar>>{
    let v=reflect(vs,0)?;let p=reflect(ps,4)?;
    if !v.inputs.is_empty(){return Err("vertex input binding not implemented".into());}
    for (loc,input) in &p.inputs{
        let output=v.outputs.get(loc).ok_or_else(||format!("stage linkage missing vertex output {loc:?}"))?;
        if output.shape!=input.shape{return Err(format!("stage linkage type mismatch {loc:?}"));}
        if input.shape.scalar!=Scalar::Float&&!input.flat{return Err(format!("integer fragment input needs Flat {loc:?}"));}
    }
    let mut class=None;
    for (&(location,_),output) in &p.outputs{
        if location!=0||class.is_some_and(|c|c!=output.shape.scalar){
            return Err("fragment output outside single color attachment contract".into());
        }
        class=Some(output.shape.scalar);
    }
    Ok(class)
}
/// Structural validation independent of a particular attachment variant.
pub(crate) fn link_raster_program(vs:&[u32],ps:&[u32])->Result<()>{
    raster_output_class(vs,ps).map(|_|())
}
/// Validate the actual numeric class at variant creation and cache reuse.
pub(crate) fn link_raster_attachment(vs:&[u32],ps:&[u32],format:u32)->Result<()>{
    let expected=if let Some((signed,_))=crate::retail_format::integer_color(format){
        if signed{Scalar::Signed}else{Scalar::Unsigned}
    }else if crate::retail_format::float_color(format){Scalar::Float}
    else{return Err("unsupported raster attachment class".into());};
    if raster_output_class(vs,ps)?.is_some_and(|c|c!=expected){
        return Err("fragment output numeric class does not match attachment".into());
    }
    Ok(())
}
pub fn link_root_srv_raster(vs:&[u32],ps:&[u32])->Result<()>{
    link_raster_attachment(vs,ps,28)
}

#[cfg(test)]
mod tests{
    use super::*;
    fn op(w:&mut Vec<u32>,opcode:u32,args:&[u32]){
        w.push((((args.len()+1) as u32)<<16)|opcode);w.extend(args);
    }
    // Interface-only structural fixtures. Actual executable shaders are
    // generated and checked by spirv-val in the separate Vulkan control.
    fn stage(model:u32,lanes:u32,location:u32,int:bool,flat:bool)->Vec<u32>{
        let mut w=vec![0x07230203,0x00010300,0,32,0];
        let storage=if model==0{3}else{1};
        op(&mut w,15,&[model,1,u32::from_le_bytes(*b"main"),0,6]);
        if int{op(&mut w,21,&[2,32,0]);}else{op(&mut w,22,&[2,32]);}
        op(&mut w,23,&[3,2,lanes]);op(&mut w,32,&[4,storage,3]);
        op(&mut w,59,&[4,6,storage]);op(&mut w,71,&[6,30,location]);
        if flat{op(&mut w,71,&[6,14]);}
        w
    }
    #[test]fn raster_attachment_numeric_matrix(){
        let vs=stage(0,4,0,false,false);
        for (integer,signed) in [(false,false),(true,false),(true,true)]{
            let mut ps=stage(4,4,0,integer,true);
            // Change the only interface variable and pointer to Output.
            let mut at=5;
            while at<ps.len(){
                let n=(ps[at]>>16) as usize;
                match ps[at]&65535{
                    21=>ps[at+3]=u32::from(signed),
                    32=>ps[at+2]=3,
                    59=>ps[at+3]=3,
                    _=>{}
                }
                at+=n;
            }
            assert!(link_raster_program(&vs,&ps).is_ok());
            for format in [28,41,17,42,18,43]{
                let expected=match format{28|41=>!integer,17|42=>integer&&!signed,_=>integer&&signed};
                assert_eq!(link_raster_attachment(&vs,&ps,format).is_ok(),expected);
            }
        }
    }
    #[test]fn stage_linkage_matrix(){
        for n in 2..=4{for location in [0,1,7,31]{for integer in [false,true]{
            let vs=stage(0,n,location,integer,integer);
            let ps=stage(4,n,location,integer,integer);
            assert!(link_root_srv_raster(&vs,&ps).is_ok());
            assert!(link_root_srv_raster(&vs,&stage(4,n,location+1,integer,integer)).is_err());
            assert!(link_root_srv_raster(&vs,&stage(4,if n==2{3}else{2},location,integer,integer)).is_err());
            assert!(link_root_srv_raster(&vs,&stage(4,n,location,!integer,true)).is_err());
            if integer{assert!(link_root_srv_raster(&vs,&stage(4,n,location,true,false)).is_err());}
        }}}
        let mut bad=stage(0,4,0,false,false);op(&mut bad,71,&[6,30,0]);
        assert!(reflect(&bad,0).is_err());
        let mut bad=stage(0,4,0,false,false);op(&mut bad,71,&[6,31,1]);
        assert!(reflect(&bad,0).is_err());
        let mut bad=stage(0,4,0,false,false);bad.push(0);
        assert!(reflect(&bad,0).is_err());
    }
}
