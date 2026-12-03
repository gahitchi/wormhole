// SPDX-License-Identifier: GPL-3.0-only
//! Local, exact-identity compute pipeline library. The descriptor contract is
//! produced by validated SPIR-V reflection. Creation is separate from dispatch:
//! these handles must never enter the legacy fixture/root-data dispatch path.
use ash::{vk,Device};
use crate::retail_descriptor as rd;
use sha2::{Digest,Sha256};
use serde_json::Value;
use std::{collections::{BTreeMap,BTreeSet},fs,io::{Read,Cursor},path::Path};
const MAX_BLOB:usize=1024*1024;
const MAX_PACKAGE:usize=128*1024*1024;
const MAX_ENTRIES:usize=64;
#[derive(Clone,Copy,Debug)]
struct Binding{set:u32,binding:u32,kind:u32}
impl Binding{
    fn descriptor_type(self)->vk::DescriptorType{match self.kind{
        0=>vk::DescriptorType::SAMPLED_IMAGE,1=>vk::DescriptorType::STORAGE_IMAGE,
        2=>vk::DescriptorType::UNIFORM_BUFFER,3=>vk::DescriptorType::SAMPLER,_=>unreachable!(),
    }}
}
struct Entry{root:Vec<u8>,shader:Vec<u8>,words:Vec<u32>,bindings:Vec<Binding>,plan:Option<rd::Plan>}
fn take<'a>(input:&mut &'a [u8],n:usize)->Result<&'a [u8],String>{
    if n>input.len(){return Err("truncated compute package".into());}
    let (a,b)=input.split_at(n);*input=b;Ok(a)
}
fn word(input:&mut &[u8])->Result<u32,String>{Ok(u32::from_le_bytes(take(input,4)?.try_into().unwrap()))}
fn blob<'a>(input:&mut &'a [u8],size:usize)->Result<&'a [u8],String>{
    if size==0||size>MAX_BLOB{return Err("compute blob limit".into());}take(input,size)
}
fn read_entries(mut input:&[u8])->Result<Vec<Entry>,String>{
    if take(&mut input,8)?!=b"WHCSO1\0\0"{return Err("compute package magic".into());}
    let count=word(&mut input)? as usize;if !(1..=MAX_ENTRIES).contains(&count){return Err("compute package count".into());}
    let mut entries:Vec<Entry>=Vec::with_capacity(count);
    for _ in 0..count{
        let root_len=word(&mut input)? as usize;let cs_len=word(&mut input)? as usize;
        let spv_len=word(&mut input)? as usize;let n=word(&mut input)? as usize;
        if !(1..=32).contains(&n){return Err("compute descriptor count".into());}
        let root=blob(&mut input,root_len)?;let shader=blob(&mut input,cs_len)?;
        crate::containers::validate_if_container(root)?;crate::containers::validate_if_container(shader)?;
        let bytes=blob(&mut input,spv_len)?;
        let words=ash::util::read_spv(&mut Cursor::new(bytes)).map_err(|e|e.to_string())?;
        let mut bindings=Vec::with_capacity(n);let mut unique=BTreeSet::new();
        for _ in 0..n{
            let set=word(&mut input)?;let binding=word(&mut input)?;let kind=word(&mut input)?;
            if set>1||kind>3||binding/1024!=kind||!unique.insert((set,binding)){return Err("invalid compute binding namespace".into());}
            bindings.push(Binding{set,binding,kind});
        }
        if entries.iter().any(|e|e.root==root&&e.shader==shader){return Err("duplicate compute identity".into());}
        entries.push(Entry{root:root.to_vec(),shader:shader.to_vec(),words,bindings,plan:None});
    }
    if !input.is_empty(){return Err("trailing compute package bytes".into());}Ok(entries)
}
// The qualification compiler records physical user-data offsets outside WHCSO1.
// Join all three exact input identities before using a single such offset.
fn number(value:&Value,key:&str)->Result<u32,String>{
    value[key].as_u64().and_then(|n|n.try_into().ok()).ok_or_else(||format!("invalid binding field {key}"))
}
fn attach_plans(entries:&mut [Entry],bytes:&[u8])->Result<(),String>{
    let rows:Vec<Value>=serde_json::from_slice(bytes).map_err(|_|"invalid binding manifest")?;
    if rows.len()!=entries.len(){return Err("binding manifest inventory".into());}
    for (index,(row,entry)) in rows.iter().zip(entries).enumerate(){
        let digest=|data:&[u8]|Sha256::digest(data).iter().map(|b|format!("{b:02x}")).collect::<String>();
        let spv:Vec<_>=entry.words.iter().flat_map(|w|w.to_le_bytes()).collect();
        if number(row,"index")? as usize!=index || row["root_sha256"]!=digest(&entry.root)
            || row["shader_sha256"]!=digest(&entry.shader) || row["normalized_spirv_sha256"]!=digest(&spv){
            return Err("binding manifest identity mismatch".into());
        }
        if row.get("physical_resources")==Some(&Value::Null){continue;}
        let physical=row["physical_resources"].as_array().ok_or("missing physical bindings")?;
        let reflected=row["bindings"].as_array().ok_or("missing reflected bindings")?;
        if reflected.len()!=entry.bindings.len()||physical.len()>32{return Err("binding count mismatch".into());}
        let sig=crate::containers::root_signature(&entry.root)?;
        // The corroborated compute mappings are relative to the single table at s4.
        if sig.parameters.len()!=1||sig.parameters[0].visibility!=0||
           !matches!(sig.parameters[0].binding,crate::rootsig::Binding::Table(_)){continue;}
        let mut offsets=BTreeMap::new();
        for p in physical{
            let set=number(p,"set")?;let register=number(p,"register")?;let kind=number(p,"kind")?;
            let offset=number(p,"byte_offset")?;
            if kind>2||register>=1024||offset%32!=0||offset/32>=32||
               number(p,"normalized_binding")?!=register+1024*kind||
               offsets.insert((set,register,kind),offset).is_some(){return Err("invalid physical binding".into());}
        }
        let mut reqs=Vec::new();
        for b in &entry.bindings{
            let mut matching=reflected.iter().filter(|v|v["set"]==b.set&&v["binding"]==b.binding);
            let v=matching.next().ok_or("missing shader binding")?;
            if matching.next().is_some()||number(v,"count")?!=1{return Err("ambiguous shader binding".into());}
            let register=b.binding%1024;
            let (kind,shape)=match (b.kind,v["kind"].as_str()){
                (k @ (0|1),Some(name)) if name==if k==0{"sampled_image"}else{"storage_image"}=>{
                    let dimension=match v["dimension"].as_str(){Some("1D")=>rd::Dimension::D1,Some("2D")=>rd::Dimension::D2,_=>return Err("unsupported image dimension".into())};
                    let arrayed=number(v,"arrayed")?;
                    if arrayed>1||number(v,"multisampled")?!=0{return Err("unsupported image shape".into());}
                    let storage_format=match (k,v["format"].as_str()){
                        (0,Some("Unknown"))=>None,(1,Some("Rgba32f"))=>Some(vk::Format::R32G32B32A32_SFLOAT),
                        (1,Some("R32ui"))=>Some(vk::Format::R32_UINT),_=>return Err("unsupported shader format".into()),
                    }.map(|f|f.as_raw() as u32);
                    (if k==0{rd::Kind::SampledImage}else{rd::Kind::StorageImage},rd::Shape::Image{dimension,arrayed:arrayed!=0,storage_format})
                }
                (2,Some("uniform_buffer"))=>(rd::Kind::UniformBuffer,rd::Shape::Uniform),
                (3,Some("sampler"))=>(rd::Kind::Sampler,rd::Shape::Sampler),
                _=>return Err("shader binding class mismatch".into()),
            };
            let source=if kind==rd::Kind::Sampler{
                if sig.static_samplers.iter().filter(|s|s[10]==register&&s[11]==b.set&&s[12]==0).count()!=1{return Err("static sampler mismatch".into());}
                rd::Source::StaticSampler{space:b.set,register}
            }else{
                let byte_offset=offsets.remove(&(b.set,register,b.kind)).ok_or("missing physical source")?;
                rd::Source::Table{root_parameter:0,byte_offset}
            };
            reqs.push(rd::Requirement{binding:rd::Binding{set:b.set,register,kind},source,shape});
        }
        if !offsets.is_empty(){return Err("unmatched physical binding".into());}
        entry.plan=Some(rd::Plan::new(reqs).map_err(|_|"invalid descriptor plan")?);
    }
    Ok(())
}
fn request(mut input:&[u8])->Result<(&[u8],&[u8]),String>{
    let n=word(&mut input)? as usize;let m=word(&mut input)? as usize;
    let root=blob(&mut input,n)?;let shader=blob(&mut input,m)?;
    if !input.is_empty(){return Err("trailing compute request bytes".into());}Ok((root,shader))
}
// D3D12_STATIC_SAMPLER_DESC (RTS0 1.0/1.1).
// Only ordinary point/linear filtering and float borders are admitted.
// Comparison, reduction, anisotropic and mirror-once profiles require
// independently qualified feature/format/translation support.
fn static_sampler_info(s:&[u32;13],limits:&vk::PhysicalDeviceLimits)->Option<vk::SamplerCreateInfo<'static>>{
    if s[0]&!0x15!=0||s[12]!=0{return None;}
    let address=|n|match n{
        1=>Some(vk::SamplerAddressMode::REPEAT),2=>Some(vk::SamplerAddressMode::MIRRORED_REPEAT),
        3=>Some(vk::SamplerAddressMode::CLAMP_TO_EDGE),4=>Some(vk::SamplerAddressMode::CLAMP_TO_BORDER),_=>None,
    };
    let filter=|bit|if s[0]&bit!=0{vk::Filter::LINEAR}else{vk::Filter::NEAREST};
    let border=match s[7]{
        0=>vk::BorderColor::FLOAT_TRANSPARENT_BLACK,1=>vk::BorderColor::FLOAT_OPAQUE_BLACK,
        2=>vk::BorderColor::FLOAT_OPAQUE_WHITE,_=>return None,
    };
    let (bias,min,max)=(f32::from_bits(s[4]),f32::from_bits(s[8]),f32::from_bits(s[9]));
    if !bias.is_finite()||!min.is_finite()||!max.is_finite()
        ||bias.abs()>limits.max_sampler_lod_bias||min<0.0||max<min{return None;}
    Some(vk::SamplerCreateInfo::default().min_filter(filter(0x10)).mag_filter(filter(0x4))
        .mipmap_mode(if s[0]&1!=0{vk::SamplerMipmapMode::LINEAR}else{vk::SamplerMipmapMode::NEAREST})
        .address_mode_u(address(s[1])?).address_mode_v(address(s[2])?).address_mode_w(address(s[3])?)
        .mip_lod_bias(bias).min_lod(min).max_lod(max).border_color(border))
}

struct Pipeline{device:Device,sets:Vec<vk::DescriptorSetLayout>,layout:vk::PipelineLayout,pipeline:vk::Pipeline}
impl Drop for Pipeline{fn drop(&mut self){unsafe{
    if self.pipeline!=vk::Pipeline::null(){self.device.destroy_pipeline(self.pipeline,None);}
    if self.layout!=vk::PipelineLayout::null(){self.device.destroy_pipeline_layout(self.layout,None);}
    for set in self.sets.drain(..){self.device.destroy_descriptor_set_layout(set,None);}
}}}
impl Pipeline{
    fn new(device:&Device,cache:Option<vk::PipelineCache>,entry:&Entry)->Result<Self,vk::Result>{
        let mut result=Self{device:device.clone(),sets:Vec::new(),layout:vk::PipelineLayout::null(),pipeline:vk::Pipeline::null()};
        // Match the materializer's two-set layout even for shaders using only set zero.
        for set in 0..2{
            let bindings:Vec<_>=entry.bindings.iter().filter(|b|b.set==set).map(|b|vk::DescriptorSetLayoutBinding::default()
                .binding(b.binding).descriptor_type(b.descriptor_type()).descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE)).collect();
            result.sets.push(unsafe{device.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),None)}?);
        }
        result.layout=unsafe{device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&result.sets),None)}?;
        let module=unsafe{device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&entry.words),None)}?;
        let stage=vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
        let infos=[vk::ComputePipelineCreateInfo::default().stage(stage).layout(result.layout)];
        let created=unsafe{device.create_compute_pipelines(cache.unwrap_or(vk::PipelineCache::null()),&infos,None)};
        unsafe{device.destroy_shader_module(module,None);}
        match created{
            Ok(mut pipes)=>{if pipes.len()!=1{for p in pipes{unsafe{device.destroy_pipeline(p,None);}}return Err(vk::Result::ERROR_UNKNOWN);}
                result.pipeline=pipes.pop().unwrap();if result.pipeline==vk::Pipeline::null(){return Err(vk::Result::ERROR_UNKNOWN);}Ok(result)},
            Err((pipes,e))=>{for p in pipes{if p!=vk::Pipeline::null(){unsafe{device.destroy_pipeline(p,None);}}}Err(e)}
        }
    }
}
pub(crate) struct Library{entries:Vec<Entry>,pipelines:BTreeMap<usize,Pipeline>}
impl Library{
    // Public, synthetic qualification input. Exercises exact manifest joins
    // and root signature parsing without exporting any title packages.
    #[cfg(test)]
    pub(crate) fn synthetic_static_sampler(words:Vec<u32>,filter:u32)->(Self,Vec<u8>){
        let mut payload=vec![1u32,1,24,1,84,0, 0,0,36, 2,44,
            0,1,0,0,0, 1,1,0,1,1];
        payload.extend([filter,4,3,3,0,1,8,2,0,0,0,0,0]);
        let payload:Vec<u8>=payload.iter().flat_map(|w|w.to_le_bytes()).collect();
        let mut root:Vec<u8>=[0x43425844u32,0,0,0,0,1,(44+payload.len()) as u32,1,36,
            0x30535452,payload.len() as u32].iter().flat_map(|w|w.to_le_bytes()).collect();
        root.extend(payload);
        let shader=b"public-static-sampler-control".to_vec();
        let bindings=vec![Binding{set:0,binding:0,kind:0},Binding{set:1,binding:1024,kind:1},
            Binding{set:0,binding:3072,kind:3}];
        let mut entry=Entry{root,shader,words,bindings,plan:None};
        let digest=|data:&[u8]|Sha256::digest(data).iter().map(|b|format!("{b:02x}")).collect::<String>();
        let spirv:Vec<u8>=entry.words.iter().flat_map(|w|w.to_le_bytes()).collect();
        let manifest=serde_json::json!([{
            "index":0,"root_sha256":digest(&entry.root),"shader_sha256":digest(&entry.shader),
            "normalized_spirv_sha256":digest(&spirv),
            "physical_resources":[
                {"set":0,"register":0,"kind":0,"byte_offset":0,"normalized_binding":0},
                {"set":1,"register":0,"kind":1,"byte_offset":32,"normalized_binding":1024}],
            "bindings":[
                {"set":0,"binding":0,"kind":"sampled_image","count":1,"dimension":"1D","arrayed":0,"multisampled":0,"format":"Unknown"},
                {"set":1,"binding":1024,"kind":"storage_image","count":1,"dimension":"1D","arrayed":0,"multisampled":0,"format":"Rgba32f"},
                {"set":0,"binding":3072,"kind":"sampler","count":1}]
        }]);
        attach_plans(std::slice::from_mut(&mut entry),manifest.to_string().as_bytes()).unwrap();
        let mut request=Vec::new();
        request.extend((entry.root.len() as u32).to_le_bytes());
        request.extend((entry.shader.len() as u32).to_le_bytes());
        request.extend(&entry.root);request.extend(&entry.shader);
        (Self{entries:vec![entry],pipelines:BTreeMap::new()},request)
    }
    pub(crate) fn load(path:&Path)->Result<Self,String>{
        let metadata=std::env::var_os("WORMHOLE_NATIVE_RETAIL_BINDINGS");
        Self::load_with_manifest(path,metadata.as_deref().map(Path::new))
    }
    fn load_with_manifest(path:&Path,manifest:Option<&Path>)->Result<Self,String>{
        if !path.is_absolute()||!fs::symlink_metadata(path).map_err(|e|e.to_string())?.file_type().is_file(){return Err("invalid compute package path".into());}
        let mut bytes=Vec::new();fs::File::open(path).map_err(|e|e.to_string())?.take((MAX_PACKAGE+1) as u64).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        if bytes.len()>MAX_PACKAGE{return Err("compute package budget".into());}
        let mut entries=read_entries(&bytes)?;
        if let Some(path)=manifest{
            if !path.is_absolute()||!fs::symlink_metadata(path).is_ok_and(|m|m.is_file()){return Err("invalid binding manifest file".into());}
            let mut metadata=Vec::new();
            fs::File::open(path).map_err(|_|"open binding manifest")?.take(1024*1024+1).read_to_end(&mut metadata).map_err(|_|"read binding manifest")?;
            if metadata.len()>1024*1024{return Err("binding manifest budget".into());}
            attach_plans(&mut entries,&metadata)?;
        }
        Ok(Self{entries,pipelines:BTreeMap::new()})
    }
    fn audit(&self)->Value{
        // Use the real parser and sampler admission logic, but a permissive
        // artificial bias limit: no hardware capability is inferred here.
        let limits=vk::PhysicalDeviceLimits{max_sampler_lod_bias:f32::MAX,..Default::default()};
        let mut rows=Vec::new();let mut ready=0;let mut physical=0;
        for (index,e) in self.entries.iter().enumerate(){
            let mut reasons=Vec::new();let mut required_bias=0.0f32;
            let mut counts=[0u32;4];for b in &e.bindings{counts[b.kind as usize]+=1;}
            if e.plan.is_none(){reasons.push("no_physical_plan");}
            else{
                physical+=1;
                if !Self::float_images(&e.words){reasons.push("non_float_or_no_images");}
                if let Some(plan)=&e.plan{
                    for req in plan.requirements(){
                        if let rd::Source::StaticSampler{space,register}=req.source{
                            match self.static_sampler(index,space,register,&limits){
                                Some(info)=>required_bias=required_bias.max(info.mip_lod_bias.abs()),
                                None=>{if !reasons.contains(&"unsupported_static_sampler"){reasons.push("unsupported_static_sampler");}}
                            }
                        }
                    }
                }
            }
            if reasons.is_empty(){ready+=1;}
            rows.push(serde_json::json!({"index":index,"physical_plan":e.plan.is_some(),
                "sampled_images":counts[0],"storage_images":counts[1],"uniform_buffers":counts[2],"samplers":counts[3],
                "minimum_device_lod_bias_limit":required_bias,"static_profile_candidate":reasons.is_empty(),"blockers":reasons}));
        }
        serde_json::json!({"schema":1,"scope":"static_admission_only","identities":self.entries.len(),
            "physical_plans":physical,"static_profile_candidates":ready,"gpu_execution_verified":false,"entries":rows})
    }
    pub(crate) fn plan(&self,index:usize)->Option<&rd::Plan>{self.entries.get(index)?.plan.as_ref()}
    pub(crate) fn pipeline(&self,index:usize)->Option<vk::Pipeline>{Some(self.pipelines.get(&index)?.pipeline)}

    // Restrict live sampling to 32-bit floating-point images. Check the
    // scalar type in every OpTypeImage, including those with Unknown format.
    fn float_images(words:&[u32])->bool{
        if words.len()<5{return false;}
        let mut floats=BTreeSet::new();
        let mut images=0;
        let mut body=&words[5..];
        while let Some(&head)=body.first(){
            let count=(head>>16) as usize;
            if count==0||count>body.len(){return false;}
            let op=&body[..count];
            match head&65535 {
                22 if count==3&&op[2]==32=>{floats.insert(op[1]);},
                25=>{if count<9||!floats.contains(&op[2]){return false;}images+=1;},
                _=>{}
            }
            body=&body[count..];
        }
        images!=0
    }

    // The wire image table supplies only image views. Static samplers are
    // resolved from the exact root signature, never from that guest table.
    pub(crate) fn image_sampler_plan(&self,index:usize)->Option<&rd::Plan>{
        let entry=self.entries.get(index)?;
        let plan=self.plan(index)?;
        (plan.requirements().iter().all(|r|matches!(r.shape,rd::Shape::Image{..}|rd::Shape::Sampler))
            &&plan.requirements().iter().any(|r|matches!(r.shape,rd::Shape::Image{..}))
            &&Self::float_images(&entry.words)).then_some(plan)
    }
    pub(crate) fn static_sampler(&self,index:usize,space:u32,register:u32,
        limits:&vk::PhysicalDeviceLimits)->Option<vk::SamplerCreateInfo<'static>>{
        let entry=self.entries.get(index)?;
        let sig=crate::containers::root_signature(&entry.root).ok()?;
        let mut matches=sig.static_samplers.iter().filter(|s|(s[10],s[11],s[12])==(register,space,0));
        let words=matches.next()?;
        if matches.next().is_some(){return None;}
        static_sampler_info(words,limits)
    }
    pub(crate) fn typed_plan(&self,index:usize)->Option<&rd::Plan>{
        let entry=self.entries.get(index)?;
        let plan=self.plan(index)?;
        (plan.requirements().iter().any(|r|matches!(r.shape,rd::Shape::Image{..}))
            &&Self::float_images(&entry.words)).then_some(plan)
    }
    #[cfg(test)]
    pub(crate) fn image_plan(&self,index:usize)->Option<&rd::Plan>{
        let entry=self.entries.get(index)?;
        let plan=self.plan(index)?;
        (plan.requirements().iter().all(|r|matches!(r.shape,rd::Shape::Image{..}))&&Self::float_images(&entry.words)).then_some(plan)
    }
    pub(crate) fn create(&mut self,device:&Device,cache:Option<vk::PipelineCache>,data:&[u8])->Result<usize,crate::persistent::Error>{
        use crate::persistent::Error;
        let (root,shader)=request(data).map_err(|_|Error::Invalid)?;
        let Some(index)=self.entries.iter().position(|e|e.root==root&&e.shader==shader)else{
            println!("V07 RETAIL_COMPUTE_UNKNOWN_IDENTITY");return Err(Error::Invalid);
        };
        if !self.pipelines.contains_key(&index){
            let e=&self.entries[index];let pipeline=Pipeline::new(device,cache,e).map_err(|err|{
                eprintln!("V07 RETAIL_COMPUTE_DRIVER_REJECT index={index} result={err:?}");
                if err==vk::Result::ERROR_DEVICE_LOST{Error::Backend}else{Error::Invalid}
            })?;
            self.pipelines.insert(index,pipeline);
            println!("V07 RETAIL_COMPUTE_DRIVER_CREATED index={index} descriptors={}",e.bindings.len());
        }
        Ok(index)
    }
}
/// Read-only audit using the exact runtime package/manifest parser.
pub fn audit_compute_inventory(package:&Path,manifest:&Path)->Result<Value,String>{
    Ok(Library::load_with_manifest(package,Some(manifest))?.audit())
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn manifest_identity_precedes_descriptor_use(){
        let mut entry=Entry{root:b"r".to_vec(),shader:b"compute".to_vec(),words:vec![0x07230203],
            bindings:Vec::new(),plan:None};
        let digest=|data:&[u8]|Sha256::digest(data).iter().map(|b|format!("{b:02x}")).collect::<String>();
        let row=serde_json::json!({"index":0,"root_sha256":digest(&entry.root),"shader_sha256":digest(&entry.shader),
            "normalized_spirv_sha256":digest(&entry.words[0].to_le_bytes()),"physical_resources":null});
        for key in ["index","root_sha256","shader_sha256","normalized_spirv_sha256"]{
            let mut changed=row.clone();changed[key]=Value::Null;
            assert!(attach_plans(std::slice::from_mut(&mut entry),serde_json::json!([changed]).to_string().as_bytes()).is_err());
        }
        attach_plans(std::slice::from_mut(&mut entry),serde_json::json!([row]).to_string().as_bytes()).unwrap();
        assert!(entry.plan.is_none());
        // Optional read-only audit of a locally supplied qualification inventory.
        if let Some(pkg)=std::env::var_os("WH_TEST_QUALIFIED_COMPUTE"){
            let library=Library::load(Path::new(&pkg)).unwrap();
            assert_eq!(library.entries.len(),42);
            assert_eq!(library.entries.iter().filter(|e|e.plan.is_some()).count(),32);
            assert_eq!((0..42).filter(|&i|library.image_plan(i).is_some()).collect::<Vec<_>>(),[9]);
            println!("V07 PHYSICAL_PLAN_AUDIT identities=42 physical=32 image_only=1");
        }
    }
    #[test]
    fn audit_inventory_reports_missing_plan_and_never_claims_execution(){
        let entry=Entry{root:b"r".to_vec(),shader:b"compute".to_vec(),words:vec![0x07230203],
            bindings:vec![Binding{set:0,binding:0,kind:0}],plan:None};
        let lib=Library{entries:vec![entry],pipelines:BTreeMap::new()};
        let report=lib.audit();
        assert_eq!(report["identities"],1);
        assert_eq!(report["physical_plans"],0);
        assert_eq!(report["static_profile_candidates"],0);
        assert_eq!(report["gpu_execution_verified"],false);
        assert_eq!(report["entries"][0]["blockers"][0],"no_physical_plan");
        assert_eq!(report["entries"][0]["sampled_images"],1);
    }
    #[test]
    fn static_sampler_mapping_is_exact_and_fail_closed(){
        let limits=vk::PhysicalDeviceLimits{max_sampler_lod_bias:2.0,..Default::default()};
        let mut s=[0x11,1,2,4,0.5f32.to_bits(),1,8,2,0,4.0f32.to_bits(),3,1,0];
        let info=static_sampler_info(&s,&limits).unwrap();
        assert_eq!(info.min_filter,vk::Filter::LINEAR);
        assert_eq!(info.mag_filter,vk::Filter::NEAREST);
        assert_eq!(info.mipmap_mode,vk::SamplerMipmapMode::LINEAR);
        assert_eq!(info.address_mode_u,vk::SamplerAddressMode::REPEAT);
        assert_eq!(info.address_mode_v,vk::SamplerAddressMode::MIRRORED_REPEAT);
        assert_eq!(info.address_mode_w,vk::SamplerAddressMode::CLAMP_TO_BORDER);
        assert_eq!(info.border_color,vk::BorderColor::FLOAT_OPAQUE_WHITE);
        assert_eq!((info.mip_lod_bias,info.min_lod,info.max_lod),(0.5,0.0,4.0));
        for (index,value) in [(0,0x55),(0,0x80),(0,0x100),(0,2),(1,5),(7,3),
            (4,3.0f32.to_bits()),(4,f32::NAN.to_bits()),(8,5.0f32.to_bits()),(12,1)]{
            let mut bad=s;bad[index]=value;assert!(static_sampler_info(&bad,&limits).is_none());
        }
        s[0]=0;assert_eq!(static_sampler_info(&s,&limits).unwrap().min_filter,vk::Filter::NEAREST);
    }
    #[test]fn retail_compute_request_bounds(){
        let mut b=vec![];b.extend(1u32.to_le_bytes());b.extend(2u32.to_le_bytes());b.extend([1,2,3]);
        assert_eq!(request(&b).unwrap(),(&[1][..],&[2,3][..]));
        b.push(4);assert!(request(&b).is_err());assert!(request(&b[..7]).is_err());
        assert!(read_entries(b"WHCSO1\0\0\0\0\0\0").is_err());
    }
}
