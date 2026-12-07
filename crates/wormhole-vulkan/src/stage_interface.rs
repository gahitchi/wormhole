// SPDX-License-Identifier: GPL-3.0-only
//! Bounded VS/PS interface reflection for translated SPIR-V. A structural
//! cross-stage gate, not a replacement for spirv-val or driver validation.
//! Supports 32-bit scalar/vector variables, fixed arrays and float matrices
//! between VS/PS, and built-in blocks. Aggregate locations are conservatively
//! reserved in full for older Vulkan conformance versions. User interface
//! blocks, specialization-sized arrays and 64-bit locations remain gated.
use std::collections::{BTreeMap,BTreeSet};

type Result<T> = std::result::Result<T,String>;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum Scalar { Float, Signed, Unsigned }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Shape { scalar:Scalar, lanes:u32, columns:u32, arrays:[u32;8], depth:usize, locations:u32 }
impl Shape {
    fn simple(scalar:Scalar,lanes:u32)->Self{Self{scalar,lanes,columns:1,arrays:[0;8],depth:0,locations:1}}
    fn aggregate(self)->bool{self.columns>1||self.depth>0}
}
#[derive(Clone,Debug)]
enum Type { Scalar(Scalar), Vector(u32,u32), Matrix(u32,u32), Array(u32,u32), Pointer(u32,u32), Struct(u32) }
#[derive(Clone,Copy,Debug,Default)]
struct Decoration { location:Option<u32>,component:Option<u32>,builtin:Option<u32>,index:Option<u32>,flat:bool }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Variable { shape:Shape, flat:bool }
#[derive(Default)]
struct Interface {
    inputs:BTreeMap<(u32,u32),Variable>,
    outputs:BTreeMap<(u32,u32),Variable>,
}
// Resolve exact type identity and checked location consumption without
// materializing array elements. Recursion is bounded even on cyclic input.
fn interface_shape(types:&BTreeMap<u32,Type>,constants:&BTreeMap<u32,(u32,u32)>,base:u32,depth:usize)->Result<Shape>{
    if depth>8{return Err("stage array nesting limit".into());}
    match *types.get(&base).ok_or("unsupported stage interface type")?{
        Type::Scalar(s)=>Ok(Shape::simple(s,1)),
        Type::Vector(t,n) if (2..=4).contains(&n)=>{
            let Some(Type::Scalar(s))=types.get(&t) else{return Err("unsupported vector component".into());};
            Ok(Shape::simple(*s,n))
        },
        Type::Matrix(t,n) if (2..=4).contains(&n)=>{
            let Some(Type::Vector(component,lanes))=types.get(&t) else{return Err("unsupported matrix column".into());};
            if !(2..=4).contains(lanes)||!matches!(types.get(component),Some(Type::Scalar(Scalar::Float))){
                return Err("unsupported matrix component".into());
            }
            let mut shape=Shape::simple(Scalar::Float,*lanes);
            shape.columns=n;shape.locations=n;Ok(shape)
        },
        Type::Array(element,length)=>{
            let &(ty,count)=constants.get(&length).ok_or("stage array length is not a literal 32-bit constant")?;
            match types.get(&ty){
                Some(Type::Scalar(Scalar::Unsigned)) if count>0=>{},
                Some(Type::Scalar(Scalar::Signed)) if count>0&&count<=i32::MAX as u32=>{},
                _=>return Err("invalid stage array length".into()),
            }
            let mut shape=interface_shape(types,constants,element,depth+1)?;
            if shape.depth>=shape.arrays.len(){return Err("stage array nesting limit".into());}
            shape.locations=shape.locations.checked_mul(count).filter(|n|*n<=4096).ok_or("stage array location limit")?;
            shape.arrays[shape.depth]=count;shape.depth+=1;
            Ok(shape)
        },
        _=>Err("unsupported stage interface shape".into()),
    }
}
fn reflect(words:&[u32],model:u32)->Result<Interface>{
    if words.len()<5||words.len()>262144||words[0]!=0x07230203||
        words[3]==0||words[3]>1048576||words[4]!=0{return Err("invalid stage module header".into());}
    let id=|v:u32|v!=0&&v<words[3];
    let mut types=BTreeMap::new();let mut vars=BTreeMap::new();let mut constants=BTreeMap::new();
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
            24 if n==4=>ty(a[1],Type::Matrix(a[2],a[3]))?,
            28 if n==4=>ty(a[1],Type::Array(a[2],a[3]))?,
            30 if n>=2=>ty(a[1],Type::Struct((n-2) as u32))?,
            32 if n==4=>ty(a[1],Type::Pointer(a[2],a[3]))?,
            43 if n==4=>{
                if !id(a[2])||constants.insert(a[2],(a[1],a[3])).is_some(){return Err("duplicate or invalid stage constant".into());}
            },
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
        let shape=interface_shape(&types,&constants,base,0)?;
        let location=d.location.ok_or("stage user variable missing location")?;
        let component=d.component.unwrap_or(0);
        let end=location.checked_add(shape.locations).filter(|n|*n<=4096).ok_or("stage location exceeds supported interface")?;
        if component>=4||component+shape.lanes>4||d.index.unwrap_or(0)!=0||
            (shape.aggregate()&&d.component.is_some()){
            return Err("stage location exceeds supported interface".into());
        }
        let side=usize::from(storage==3);
        // Older Vulkan versions can consume every component of aggregate
        // locations; do not admit sharing even when newer drivers allow it.
        for loc in location..end{
            let lanes=if shape.aggregate(){0..4}else{component..component+shape.lanes};
            for lane in lanes{
                if !occupied[side].insert((loc,lane)){return Err("overlapping stage location".into());}
            }
        }
        let dst=if storage==1{&mut result.inputs}else{&mut result.outputs};
        dst.insert((location,component),Variable{shape,flat:d.flat});
    }
    Ok(result)
}
/// Reflect numeric output classes independently of attachment formats.
fn raster_output_classes(vs:&[u32],ps:&[u32],layout:Option<&crate::vertex_input::Layout>,package_only:bool)->Result<BTreeMap<u32,Scalar>>{
    let v=reflect(vs,0)?;let p=reflect(ps,4)?;
    if let Some(layout)=layout{
        use crate::vertex_input::Numeric;
        if v.inputs.len()!=layout.types.len(){return Err("vertex input count mismatch".into());}
        for (&(location,component),input) in &v.inputs{
            let f=layout.types.get(&location).ok_or("missing vertex input location")?;
            let scalar=match f.numeric{Numeric::Float=>Scalar::Float,Numeric::Signed=>Scalar::Signed,Numeric::Unsigned=>Scalar::Unsigned};
            // All admitted scalar/vector inputs are 32-bit and occupy one
            // location. Vulkan vertex fetch supplies missing components
            // (0,0,0,1 as applicable) and discards unused extra components.
            // Keep the actual format extent in Layout; never widen reads.
            // This does not relax numeric class, semantic identity, or
            // VS-to-PS linkage, which still requires exact matching.
            if component!=0||input.shape.aggregate()||input.shape.scalar!=scalar{
                return Err("vertex input numeric class or shape mismatch".into());
            }
        }
    }else if !package_only&&!v.inputs.is_empty(){return Err("vertex input binding not implemented".into());}
    for (loc,input) in &p.inputs{
        let output=v.outputs.get(loc).ok_or_else(||format!("stage linkage missing vertex output {loc:?}"))?;
        if output.shape!=input.shape{return Err(format!("stage linkage type mismatch {loc:?}"));}
        if input.shape.scalar!=Scalar::Float&&!input.flat{return Err(format!("integer fragment input needs Flat {loc:?}"));}
    }
    let mut classes=BTreeMap::new();
    for (&(location,_),output) in &p.outputs{
        if location>=8||output.shape.aggregate()||
            classes.insert(location,output.shape.scalar).is_some_and(|c|c!=output.shape.scalar){
            return Err("unsupported fragment output location or class".into());
        }
    }
    Ok(classes)
}
/// A translator's semantic map must cover exactly the actual non-builtin
/// vertex inputs. No debug names, aliases or undeclared locations are used.
pub(crate) fn validate_semantic_locations(vs:&[u32],map:&crate::vertex_input::SemanticMap)->Result<()>{
    let interface=reflect(vs,0)?;
    let mut locations=BTreeSet::new();
    for (&(location,component),input) in &interface.inputs{
        if component!=0||input.shape.aggregate()||!locations.insert(location){
            return Err("unsupported named vertex input shape".into());
        }
    }
    let mapped=map.0.values().copied().collect::<BTreeSet<_>>();
    if mapped.len()!=map.0.len()||mapped!=locations{return Err("translator semantic map differs from reflected inputs".into());}
    Ok(())
}
/// A named layout is resolved against the exact normalized module, not
/// against dead locations declared by the original translation.
pub(crate) fn normalized_semantic_map(original:&[u32],candidate:&[u32],map:&crate::vertex_input::SemanticMap)->Result<crate::vertex_input::SemanticMap>{
    validate_semantic_locations(original,map)?;
    validate_normalized_interface(original,candidate,0)?;
    let interface=reflect(candidate,0)?;
    let mut filtered=map.clone();
    filtered.0.retain(|_,location|interface.inputs.contains_key(&(*location,0)));
    validate_semantic_locations(candidate,&filtered)?;
    Ok(filtered)
}
/// Retain the guest's complete slot/stride declaration but remove only
/// locations independently proved absent from the normalized module.
pub(crate) fn restrict_vertex_spec(original:&[u32],candidate:&[u32],spec:&mut crate::vertex_input::Spec)->Result<()>{
    validate_normalized_interface(original,candidate,0)?;
    let interface=reflect(candidate,0)?;
    let mut locations=BTreeSet::new();
    for (&(location,component),input) in &interface.inputs{
        if component!=0||input.shape.aggregate()||!locations.insert(location){
            return Err("unsupported normalized vertex input shape".into());
        }
    }
    spec.attributes.retain(|a|locations.contains(&a.location));
    if spec.attributes.len()!=locations.len(){return Err("missing normalized vertex location".into());}
    Ok(())
}
/// A compiler normalization may drop unused input locations; surviving
/// locations and all declared user outputs must retain their exact shape.
pub(crate) fn validate_normalized_interface(original:&[u32],candidate:&[u32],model:u32)->Result<()>{
    let a=reflect(original,model)?;let b=reflect(candidate,model)?;
    if b.outputs!=a.outputs||b.inputs.iter().any(|(k,v)|a.inputs.get(k)!=Some(v)){
        return Err("normalization changed graphics stage interface".into());
    }
    Ok(())
}
/// Structural validation independent of a particular attachment variant.
pub(crate) fn link_raster_program(vs:&[u32],ps:&[u32])->Result<()>{
    // Package validation establishes inter-stage linkage only. Pipeline
    // admission still requires a matching concrete input layout.
    raster_output_classes(vs,ps,None,true).map(|_|())
}
/// Validate the actual numeric class at variant creation and cache reuse.
pub(crate) fn link_raster_attachment(vs:&[u32],ps:&[u32],format:u32)->Result<()>{
    link_raster_vertex_attachment(vs,ps,format,None)
}
pub fn link_raster_vertex_attachment(vs:&[u32],ps:&[u32],format:u32,layout:Option<&crate::vertex_input::Layout>)->Result<()>{
    link_raster_attachments(vs,ps,&[format],layout)
}
pub(crate) fn link_raster_attachments(vs:&[u32],ps:&[u32],formats:&[u32],layout:Option<&crate::vertex_input::Layout>)->Result<()>{
    if formats.is_empty()||formats.len()>8{return Err("invalid attachment count".into());}
    let expected=formats.iter().map(|&format|{
        if let Some((signed,_))=crate::retail_format::integer_color(format){
            Ok(if signed{Scalar::Signed}else{Scalar::Unsigned})
        }else if crate::retail_format::float_color(format){Ok(Scalar::Float)}
        else{Err("unsupported raster attachment class")}
    }).collect::<std::result::Result<Vec<_>,_>>()?;
    for (location,class) in raster_output_classes(vs,ps,layout,false)?{
        if expected.get(location as usize)!=Some(&class){return Err("fragment output numeric class or location does not match attachment".into());}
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
    // Structural fixtures: fixed arrays of vec2 or mat2, with optional
    // second variable for collision tests. Driver validation is separate.
    fn aggregate_stage(model:u32,storage:u32,location:u32,columns:u32,counts:&[u32],extra:Option<u32>)->Vec<u32>{
        let mut w=vec![0x07230203,0x00010300,0,128,0];
        let mut entry=vec![model,1,u32::from_le_bytes(*b"main"),0,6];
        if extra.is_some(){entry.push(7);}
        op(&mut w,15,&entry);
        op(&mut w,22,&[2,32]);op(&mut w,23,&[3,2,2]);op(&mut w,21,&[8,32,0]);
        let mut base=3;
        if columns>1{op(&mut w,24,&[9,base,columns]);base=9;}
        for (i,&count) in counts.iter().enumerate(){
            let c=10+2*i as u32;op(&mut w,43,&[8,c,count]);
            op(&mut w,28,&[c+1,base,c]);base=c+1;
        }
        op(&mut w,32,&[4,storage,base]);op(&mut w,59,&[4,6,storage]);
        op(&mut w,71,&[6,30,location]);
        if let Some(loc)=extra{
            op(&mut w,32,&[5,storage,2]);op(&mut w,59,&[5,7,storage]);op(&mut w,71,&[7,30,loc]);
        }
        w
    }
    #[test]fn normalized_named_input_recovery(){
        let original=aggregate_stage(0,1,2,1,&[],Some(7));
        let candidate=aggregate_stage(0,1,2,1,&[],None);
        let mut wire=2u32.to_le_bytes().to_vec();
        for (loc,name) in [(2u32,"POSITION"),(7,"TEXCOORD")]{
            for n in [loc,0,name.len() as u32]{wire.extend(n.to_le_bytes());}
            let mut field=[0u8;64];field[..name.len()].copy_from_slice(name.as_bytes());wire.extend(field);
        }
        let map=crate::vertex_input::SemanticMap::decode(&wire).unwrap();
        let filtered=normalized_semantic_map(&original,&candidate,&map).unwrap();
        assert_eq!(filtered.0.len(),1);
        assert_eq!(filtered.0[&("POSITION".into(),0)],2);
        let spec=crate::vertex_input::NamedSpec{topology:4,
            bindings:vec![crate::vertex_input::Binding{slot:0,stride:8,per_instance:false}],
            attributes:vec![crate::vertex_input::NamedAttribute{name:"POSITION".into(),index:0,slot:0,offset:0,dxgi:16}]};
        assert!(spec.resolve(&map).is_err());
        assert_eq!(spec.resolve(&filtered).unwrap().attributes[0].location,2);
        assert!(normalized_semantic_map(&original,&aggregate_stage(0,1,3,1,&[],None),&map).is_err());
        assert!(normalized_semantic_map(&original,&aggregate_stage(0,3,2,1,&[],None),&map).is_err());
        assert!(normalized_semantic_map(&original,&candidate,&filtered).is_err());
    }
    #[test]fn aggregate_stage_linkage(){
        for columns in 1..=4{for counts in [&[][..],&[1][..],&[3][..],&[2,3][..]]{
            let span=columns*counts.iter().product::<u32>();
            let vs=aggregate_stage(0,3,7,columns,counts,None);
            let ps=aggregate_stage(4,1,7,columns,counts,None);
            assert!(link_raster_program(&vs,&ps).is_ok());
            assert!(link_raster_program(&vs,&aggregate_stage(4,1,8,columns,counts,None)).is_err());
            assert!(reflect(&aggregate_stage(0,3,4096-span,columns,counts,None),0).is_ok());
            assert!(reflect(&aggregate_stage(0,3,4097-span,columns,counts,None),0).is_err());
            assert!(reflect(&aggregate_stage(0,3,7,columns,counts,Some(7+span)),0).is_ok());
            assert!(reflect(&aggregate_stage(0,3,7,columns,counts,Some(6+span)),0).is_err());
        }}
        let vs=aggregate_stage(0,3,0,2,&[3],None);
        // Same occupied footprint does not imply matching type.
        assert!(link_raster_program(&vs,&aggregate_stage(4,1,0,3,&[2],None)).is_err());
        assert!(link_raster_program(&vs,&aggregate_stage(4,1,0,2,&[1,3],None)).is_err());
        assert!(link_raster_program(&vs,&aggregate_stage(4,3,0,2,&[3],None)).is_err());
        for counts in [&[0][..],&[4097][..],&[4096,4096][..],&[1;9][..]]{
            assert!(reflect(&aggregate_stage(0,3,0,1,counts,None),0).is_err());
        }
        let mut bad=vs.clone();op(&mut bad,71,&[6,31,0]);assert!(reflect(&bad,0).is_err());
        let mut bad=vs.clone();
        let mut at=5;while at<bad.len(){let n=(bad[at]>>16) as usize;if bad[at]&65535==43{bad[at]=(bad[at]&!65535)|50;}at+=n;}
        assert!(reflect(&bad,0).is_err());
        let mut bad=aggregate_stage(0,3,0,1,&[2],None);
        let mut at=5;while at<bad.len(){let n=(bad[at]>>16) as usize;if bad[at]&65535==28{bad[at+2]=bad[at+1];}at+=n;}
        assert!(reflect(&bad,0).is_err());
    }
    #[test]fn vertex_fetch_component_completion(){
        use crate::vertex_input::{Layout,Binding,Attribute};
        let limits=ash::vk::PhysicalDeviceLimits{max_vertex_input_attributes:32,max_vertex_input_bindings:32,
            max_vertex_input_binding_stride:2048,max_vertex_input_attribute_offset:2047,..Default::default()};
        let ps=stage(4,4,0,false,false);
        for (dxgi,stride) in [(41,4),(16,8),(6,12),(2,16)]{
            let layout=Layout::new(&[Binding{slot:0,stride,per_instance:false}],
                &[Attribute{location:0,slot:0,offset:0,dxgi}],&limits,|_|true).unwrap();
            for lanes in 2..=4{
                let mut vs=aggregate_stage(0,1,0,1,&[],None);
                // Replace the vec2 input width, keeping the input class.
                let mut at=5;while at<vs.len(){let n=(vs[at]>>16) as usize;if vs[at]&65535==23{vs[at+3]=lanes;}at+=n;}
                // PS with no user inputs/outputs: isolate vertex-fetch linking.
                let fragment=[0x07230203,0x00010300,0,32,0,(5<<16)|15,4,1,u32::from_le_bytes(*b"main"),0];
                assert!(raster_output_classes(&vs,&fragment,Some(&layout),false).is_ok());
            }
        }
        let uint=Layout::new(&[Binding{slot:0,stride:8,per_instance:false}],
            &[Attribute{location:0,slot:0,offset:0,dxgi:17}],&limits,|_|true).unwrap();
        let fragment=[0x07230203,0x00010300,0,32,0,(5<<16)|15,4,1,u32::from_le_bytes(*b"main"),0];
        assert!(raster_output_classes(&aggregate_stage(0,1,0,1,&[],None),&fragment,Some(&uint),false).is_err());
        assert!(link_raster_program(&stage(0,2,0,false,false),&ps).is_err());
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
