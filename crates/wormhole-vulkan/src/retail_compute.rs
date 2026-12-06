// SPDX-License-Identifier: GPL-3.0-only
//! Local, exact-identity compute pipeline library. The descriptor contract is
//! produced by validated SPIR-V reflection. Creation is separate from dispatch:
//! these handles must never enter the legacy fixture/root-data dispatch path.
use ash::{vk,Device};
use crate::{retail_descriptor as rd,retail_vk_descriptor as vd};
use std::sync::Arc;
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
struct Entry{root:Vec<u8>,shader:Vec<u8>,words:Vec<u32>,bindings:Vec<Binding>,plan:Option<rd::Plan>,samplers:BTreeMap<(u32,u32),[u32;13]>}
fn take<'a>(input:&mut &'a [u8],n:usize)->Result<&'a [u8],String>{
    if n>input.len(){return Err("truncated compute package".into());}
    let (a,b)=input.split_at(n);*input=b;Ok(a)
}
fn word(input:&mut &[u8])->Result<u32,String>{Ok(u32::from_le_bytes(take(input,4)?.try_into().unwrap()))}
fn blob<'a>(input:&mut &'a [u8],size:usize)->Result<&'a [u8],String>{
    if size==0||size>MAX_BLOB{return Err("compute blob limit".into());}take(input,size)
}
/* Bounded structural preflight before calling a driver. The trusted
 * package preparation must still run spirv-val; this is not a full validator. */
fn validate_compute_spirv(words:&[u32])->Result<(),String>{
    if words.len()<5||words[0]!=0x07230203||words[1]<0x00010000||words[1]>0x00010600||
       words[1]&0xff0000ff!=0||words[3]==0||words[4]!=0{return Err("invalid SPIR-V header".into());}
    let mut body=&words[5..];let mut models=0;let mut mains=0;
    while let Some(&head)=body.first(){
        let n=(head>>16) as usize;
        if n==0||n>body.len(){return Err("invalid SPIR-V instruction extent".into());}
        let op=&body[..n];
        match head&65535{
            14=>{if n!=3{return Err("invalid SPIR-V memory model".into());}models+=1;},
            15=>{
                if n<4||op[2]==0||op[2]>=words[3]{return Err("invalid SPIR-V entry point".into());}
                if op[1]==5&&n>=5&&op[3]==u32::from_le_bytes(*b"main")&&op[4]==0{mains+=1;}
            },
            _=>{}
        }
        body=&body[n..];
    }
    if models!=1||mains!=1{return Err("compute main or memory model absent/ambiguous".into());}
    Ok(())
}
fn logical_addressing(words:&[u32])->bool{
    if validate_compute_spirv(words).is_err(){return false;}
    let mut body=&words[5..];
    while let Some(&head)=body.first(){
        let n=(head>>16) as usize;
        if head&65535==14{return body[1]==0;}
        body=&body[n..];
    }
    false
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
        validate_compute_spirv(&words)?;
        let mut bindings=Vec::with_capacity(n);let mut unique=BTreeSet::new();
        for _ in 0..n{
            let set=word(&mut input)?;let binding=word(&mut input)?;let kind=word(&mut input)?;
            if set>1||kind>3||binding/1024!=kind||!unique.insert((set,binding)){return Err("invalid compute binding namespace".into());}
            bindings.push(Binding{set,binding,kind});
        }
        let inventory=crate::shader_reflection::reflect(&words,5)?;
        if inventory.push_constants||inventory.bindings.len()!=bindings.len(){return Err("compute shader/layout inventory mismatch".into());}
        for actual in &inventory.bindings{
            use crate::rootsig::DescriptorKind;
            let kind=match actual.kind{DescriptorKind::SampledImage=>0,DescriptorKind::StorageImage=>1,DescriptorKind::ConstantBuffer=>2,DescriptorKind::Sampler=>3,_=>return Err("compute shader descriptor kind unsupported".into())};
            if actual.count!=1||!bindings.iter().any(|b|b.set==actual.set&&b.binding==actual.binding&&b.kind==kind){
                return Err("compute shader/layout coordinate or kind mismatch".into());
            }
        }
        if entries.iter().any(|e|e.root==root&&e.shader==shader){return Err("duplicate compute identity".into());}
        entries.push(Entry{root:root.to_vec(),shader:shader.to_vec(),words,bindings,plan:None,samplers:BTreeMap::new()});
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
    for (index,(row,entry)) in rows.iter().zip(entries.iter()).enumerate(){
        let digest=|data:&[u8]|Sha256::digest(data).iter().map(|b|format!("{b:02x}")).collect::<String>();
        let spv:Vec<_>=entry.words.iter().flat_map(|w|w.to_le_bytes()).collect();
        if number(row,"index")? as usize!=index || row["root_sha256"]!=digest(&entry.root)
            || row["shader_sha256"]!=digest(&entry.shader) || row["normalized_spirv_sha256"]!=digest(&spv){
            return Err("binding manifest identity mismatch".into());
        }
    }
    // Identity and manifest framing are global integrity gates. Only after
    // all identities agree do we attempt independently qualified plans.
    for (index,(row,entry)) in rows.iter().zip(entries.iter_mut()).enumerate(){
        entry.plan=None;entry.samplers.clear();
        match build_plan(row,entry){
            Ok(Some((plan,samplers)))=>{
                entry.plan=Some(plan);entry.samplers=samplers;
                println!("V07 RETAIL_COMPUTE_PLAN_READY index={index}");
            },
            Ok(None)=>println!("V07 RETAIL_COMPUTE_PLAN_ABSENT index={index}"),
            Err(reason)=>{
                // Never publish partial bindings. A creation-only pipeline
                // has no dispatch plan, so RPC 87/80 cannot submit work.
                eprintln!("V07 RETAIL_COMPUTE_PLAN_REJECT index={index} reason={reason}");
            },
        }
    }
    Ok(())
}
type PlanWithSamplers=(rd::Plan,BTreeMap<(u32,u32),[u32;13]>);
fn build_plan(row:&Value,entry:&Entry)->Result<Option<PlanWithSamplers>,String>{
        let absent=row.get("physical_resources")==Some(&Value::Null);
        let sig=match crate::containers::root_signature(&entry.root){
            Ok(sig)=>sig,Err(_) if absent=>return Ok(None),Err(e)=>return Err(e),
        };
        let mut inline=None;
        let mut derived=Vec::new();
        if absent{
            let Ok(evidence)=crate::containers::PhysicalComputeBindings::parse(&entry.shader) else{return Ok(None);};
            // Only recover this ABI when the original metadata and exact
            // translated scalar block both identify the same root constant.
            for b in &entry.bindings{
                if b.kind==2{
                    if let Some(parameter)=evidence.inline_constant_parameter(&sig,b.set,b.binding%1024){
                        if inline.is_some(){return Err("multiple inline constant bindings".into());}
                        if !crate::shader_reflection::singleton_root_uniform(&entry.words,b.set,b.binding){
                            println!("V07 RETAIL_COMPUTE_INLINE_CONSTANT_LAYOUT_UNSUPPORTED parameter={parameter}");
                            return Ok(None);
                        }
                        inline=Some((b.set,b.binding,parameter));
                    }
                }
            }
            let Some((set,binding,_))=inline else{return Ok(None);};
            for b in &entry.bindings{
                if b.kind==3||(b.set,b.binding)==(set,binding){continue;}
                let register=b.binding%1024;
                let slots:Vec<_>=(0..32).map(|i|i*32).filter(|&offset|
                    evidence.corroborates(b.kind,b.set,register,offset)).collect();
                if slots.len()!=1{return Err("inline profile table evidence not unique".into());}
                derived.push(serde_json::json!({"set":b.set,"register":register,"kind":b.kind,
                    "byte_offset":slots[0],"normalized_binding":b.binding}));
            }
        }
        let physical=if absent{&derived}else{row["physical_resources"].as_array().ok_or("missing physical bindings")?};
        let reflected=row["bindings"].as_array().ok_or("missing reflected bindings")?;
        if reflected.len()!=entry.bindings.len()||physical.len()>32{return Err("binding count mismatch".into());}
        // Physical table zero plus an optional independently corroborated
        // singleton inline root constant. No other parameter is ignored.
        if sig.parameters.len()!=1+usize::from(inline.is_some())||sig.parameters[0].visibility!=0||
           !matches!(sig.parameters[0].binding,crate::rootsig::Binding::Table(_))||
           inline.is_some_and(|(_,_,parameter)|parameter!=1){return Err("unsupported compute root topology".into());}
        // Physical byte positions are compiler-correlated, NOT the logical
        // root range offsets. Independently require the register/class/space
        // to be declared in exactly one root range.
        crate::rootsig::retained_root_cost(&sig)?;
        if sig.flags!=0{return Err("unsupported compute root flags".into());}
        let crate::rootsig::Binding::Table(ranges)=&sig.parameters[0].binding else{unreachable!()};
        let mut offsets=BTreeMap::new();let mut physical_slots=BTreeSet::new();let mut compact=false;
        for p in physical{
            let set=number(p,"set")?;let register=number(p,"register")?;let kind=number(p,"kind")?;
            let offset=number(p,"byte_offset")?;
            if kind>2||set>1||register>=1024||offset%32!=0||offset/32>=32||
               number(p,"normalized_binding")?!=register+1024*kind||
               !physical_slots.insert(offset)||
               offsets.insert((set,register,kind),offset).is_some(){return Err("invalid physical binding coordinates".into());}
            let class=match kind{
                0=>crate::rootsig::RegisterClass::Srv,
                1=>crate::rootsig::RegisterClass::Uav,
                2=>crate::rootsig::RegisterClass::Cbv,
                _=>unreachable!(),
            };
            // Use the canonical root resolver. Never equate a physical
            // descriptor byte offset with a logical register number.
            match sig.resolve_register(class,set,register,0)?{
                Some(crate::rootsig::BindingLocation::Table{parameter:0,..})=>{},
                None if ranges.iter().any(|r|r.kind==kind&&r.space==set)=>compact=true,
                None=>return Err("physical descriptor class/space absent from table".into()),
                _=>return Err("physical descriptor resolves to non-table source".into()),
            }
        }
        if compact||entry.shader.starts_with(b"DXBC"){
            // A logical root range is not evidence of a physical slot.
            // Every real DXBC plan must independently corroborate its
            // physical coordinates, even if the logical root matches.
            // Public synthetic non-container controls retain their explicit map.
            let evidence=crate::containers::PhysicalComputeBindings::parse(&entry.shader)?;
            for (&(space,register,kind),&offset) in &offsets{
                if !evidence.corroborates(kind,space,register,offset){
                    return Err(format!("physical shader evidence mismatch: class={kind} space={space} register={register} offset={offset}"));
                }
            }
        }
        let inventory=crate::shader_reflection::reflect(&entry.words,5)?;
        let mut reqs=Vec::new();let mut samplers=BTreeMap::new();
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
                    let actual=inventory.bindings.iter().find(|r|r.set==b.set&&r.binding==b.binding)
                        .and_then(|r|r.image).ok_or("missing SPIR-V image shape")?;
                    let dim=match dimension{rd::Dimension::D1=>0,rd::Dimension::D2=>1};
                    let image_format=match v["format"].as_str(){Some("Unknown")=>0,Some("Rgba32f")=>1,Some("R32ui")=>33,_=>return Err("unsupported reflected image format".into())};
                    if actual.dim!=dim||actual.arrayed!=(arrayed!=0)||actual.multisampled||actual.format!=image_format{
                        return Err("manifest/SPIR-V image shape mismatch".into());
                    }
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
                let mut matching=sig.static_samplers.iter().filter(|s|s[10]==register&&s[11]==b.set&&s[12]==0);
                let sampler=*matching.next().ok_or("static sampler mismatch")?;
                if matching.next().is_some(){return Err("duplicate static sampler".into());}
                samplers.insert((b.set,register),sampler);
                rd::Source::StaticSampler{space:b.set,register}
            }else if let Some((_,_,parameter))=inline.filter(|&(set,binding,_)|(set,binding)==(b.set,b.binding)){
                rd::Source::RootConstant{root_parameter:parameter as u32}
            }else{
                let byte_offset=offsets.remove(&(b.set,register,b.kind)).ok_or("missing physical source")?;
                rd::Source::Table{root_parameter:0,byte_offset}
            };
            reqs.push(rd::Requirement{binding:rd::Binding{set:b.set,register,kind},source,shape});
        }
        if !offsets.is_empty(){return Err("unmatched physical binding".into());}
        let plan=rd::Plan::new(reqs).map_err(|_|"invalid descriptor plan")?;
        if compact{println!("V07 RETAIL_COMPUTE_COMPACT_TABLE_CORROBORATED resources={}",physical.len());}
        Ok(Some((plan,samplers)))
}
fn request(mut input:&[u8])->Result<(&[u8],&[u8]),String>{
    let n=word(&mut input)? as usize;let m=word(&mut input)? as usize;
    let root=blob(&mut input,n)?;let shader=blob(&mut input,m)?;
    if !input.is_empty(){return Err("trailing compute request bytes".into());}Ok((root,shader))
}
// D3D12 basic min/mag/mip filter bitfields. Only ordinary float sampling;
// anisotropy, comparison, reduction and mirror-once require separate feature
// and semantic qualification. No substitution for unsupported samplers.
fn sampler_info(s:[u32;13],limits:&vk::PhysicalDeviceLimits)->Option<vk::SamplerCreateInfo<'static>>{
    if s[0]&!0x15!=0||s[5]>16||!(1..=8).contains(&s[6])||s[12]!=0{return None;}
    let address=|n|match n{
        1=>Some(vk::SamplerAddressMode::REPEAT),2=>Some(vk::SamplerAddressMode::MIRRORED_REPEAT),
        3=>Some(vk::SamplerAddressMode::CLAMP_TO_EDGE),4=>Some(vk::SamplerAddressMode::CLAMP_TO_BORDER),_=>None,
    };
    let border=match s[7]{0=>vk::BorderColor::FLOAT_TRANSPARENT_BLACK,1=>vk::BorderColor::FLOAT_OPAQUE_BLACK,
        2=>vk::BorderColor::FLOAT_OPAQUE_WHITE,_=>return None};
    let (bias,lo,hi)=(f32::from_bits(s[4]),f32::from_bits(s[8]),f32::from_bits(s[9]));
    if !bias.is_finite()||bias.abs()>limits.max_sampler_lod_bias||!lo.is_finite()||!hi.is_finite()||lo<0.0||hi<lo{return None;}
    let filter=|bit|if s[0]&bit!=0{vk::Filter::LINEAR}else{vk::Filter::NEAREST};
    Some(vk::SamplerCreateInfo::default().min_filter(filter(0x10)).mag_filter(filter(4))
        .mipmap_mode(if s[0]&1!=0{vk::SamplerMipmapMode::LINEAR}else{vk::SamplerMipmapMode::NEAREST})
        .address_mode_u(address(s[1])?).address_mode_v(address(s[2])?).address_mode_w(address(s[3])?)
        .mip_lod_bias(bias).min_lod(lo).max_lod(hi).border_color(border))
}
/// Decode the ordinary, non-comparison subset of the exact four-DWORD
/// GFX10 sampler record emitted by the guest provider. The record alone
/// cannot distinguish every original comparison/reduction state. Caller
/// must establish ordinary sampling semantics from the shader and source.
fn physical_sampler_info(w:[u32;4],limits:&vk::PhysicalDeviceLimits,
    integer_border:bool)->Option<vk::SamplerCreateInfo<'static>>{
    // Reject reduction, anisotropy, comparison and unknown fields. The
    // provider sets the fixed compatibility bit in word 2.
    if w[0]&!0x1ff!=0||w[1]&!0x00ff_ffff!=0||
        w[2]&!(0x3fff|(3<<20)|(3<<22)|(3<<26)|(1<<29))!=0||
        w[2]&(1<<29)==0||w[3]&0x3fff_ffff!=0{return None;}
    let address=|n|match n{
        0=>Some(vk::SamplerAddressMode::REPEAT),
        1=>Some(vk::SamplerAddressMode::MIRRORED_REPEAT),
        2=>Some(vk::SamplerAddressMode::CLAMP_TO_EDGE),
        6=>Some(vk::SamplerAddressMode::CLAMP_TO_BORDER),
        _=>None,
    };
    let filter=|n|match n{0=>Some(vk::Filter::NEAREST),1=>Some(vk::Filter::LINEAR),_=>None};
    let min=filter((w[2]>>22)&3)?;let mag=filter((w[2]>>20)&3)?;
    let mip=match (w[2]>>26)&3{1=>vk::SamplerMipmapMode::NEAREST,2=>vk::SamplerMipmapMode::LINEAR,_=>return None};
    if integer_border&&(min!=vk::Filter::NEAREST||mag!=vk::Filter::NEAREST||mip!=vk::SamplerMipmapMode::NEAREST){return None;}
    let border=match (w[3]>>30,integer_border){
        (0,false)=>vk::BorderColor::FLOAT_TRANSPARENT_BLACK,(1,false)=>vk::BorderColor::FLOAT_OPAQUE_BLACK,
        (2,false)=>vk::BorderColor::FLOAT_OPAQUE_WHITE,(0,true)=>vk::BorderColor::INT_TRANSPARENT_BLACK,
        (1,true)=>vk::BorderColor::INT_OPAQUE_BLACK,(2,true)=>vk::BorderColor::INT_OPAQUE_WHITE,_=>return None};
    let lo=(w[1]&4095) as f32/256.0;let hi=((w[1]>>12)&4095) as f32/256.0;
    let bias=(((w[2]&0x3fff)<<18) as i32>>18) as f32/256.0;
    if lo>hi||hi>15.0||bias.abs()>limits.max_sampler_lod_bias{return None;}
    Some(vk::SamplerCreateInfo::default().min_filter(min).mag_filter(mag).mipmap_mode(mip)
        .address_mode_u(address(w[0]&7)?).address_mode_v(address((w[0]>>3)&7)?)
        .address_mode_w(address((w[0]>>6)&7)?).min_lod(lo).max_lod(hi).mip_lod_bias(bias).border_color(border))
}
pub(crate) struct NativeSampler{device:Device,pub(crate) handle:vk::Sampler,pub(crate) linear:bool}
impl NativeSampler{
    /// Materialize a guest physical sampler only after the caller proves
    /// the ordinary sampling profile and the associated image scalar class.
    pub(crate) fn from_physical_graphics(device:&Device,key:[u32;4],integer:bool,
        limits:&vk::PhysicalDeviceLimits)->Result<Self,Box<dyn std::error::Error>>{
        let info=physical_sampler_info(key,limits,integer).ok_or("unsupported physical sampler state")?;
        let linear=info.min_filter==vk::Filter::LINEAR||info.mag_filter==vk::Filter::LINEAR||
            info.mipmap_mode==vk::SamplerMipmapMode::LINEAR;
        let handle=unsafe{device.create_sampler(&info,None)?};
        Ok(Self{device:device.clone(),handle,linear})
    }
    /// Compact ordinary D3D sampler snapshot: filter/address bytes, bias,
    /// min/max LOD, and reserved zero. No guest handle or pointer is used.
    pub(crate) fn from_graphics_wire(device:&Device,packed:u64,lods:u64,reserved:u64,limits:&vk::PhysicalDeviceLimits)->Result<Self,Box<dyn std::error::Error>>{
        let mode=packed as u32;
        if reserved!=0||(1..=3).contains(&((mode>>8)&255))==false||
            !(1..=3).contains(&((mode>>16)&255))||!(1..=3).contains(&(mode>>24)){
            return Err("unsupported dynamic sampler address or reserved bits".into());
        }
        let words=[mode&255,(mode>>8)&255,(mode>>16)&255,mode>>24,(packed>>32) as u32,1,8,0,lods as u32,(lods>>32) as u32,0,0,0];
        Self::graphics(device,words,limits)
    }
    /// Shared sampler materialization, after stage visibility was validated
    /// by the graphics root-signature resolver. The same supported filter,
    /// border, address and LOD semantics apply at either bind point.
    pub(crate) fn graphics(device:&Device,mut words:[u32;13],limits:&vk::PhysicalDeviceLimits)->Result<Self,Box<dyn std::error::Error>>{
        words[12]=0;
        let info=sampler_info(words,limits).ok_or("unsupported graphics sampler state")?;
        let handle=unsafe{device.create_sampler(&info,None)?};
        Ok(Self{device:device.clone(),handle,linear:words[0]&0x15!=0})
    }
}
impl Drop for NativeSampler{fn drop(&mut self){unsafe{self.device.destroy_sampler(self.handle,None);}}}
struct Pipeline{device:Device,sets:Vec<vk::DescriptorSetLayout>,layout:vk::PipelineLayout,pipeline:vk::Pipeline,shared_layout:Option<Arc<vd::Layout>>,samplers:BTreeMap<(u32,u32),Arc<NativeSampler>>}
impl Drop for Pipeline{fn drop(&mut self){unsafe{
    if self.pipeline!=vk::Pipeline::null(){self.device.destroy_pipeline(self.pipeline,None);}
    if self.shared_layout.is_none()&&self.layout!=vk::PipelineLayout::null(){self.device.destroy_pipeline_layout(self.layout,None);}
    for set in self.sets.drain(..){self.device.destroy_descriptor_set_layout(set,None);}
}}}
impl Pipeline{
    fn new(device:&Device,cache:Option<vk::PipelineCache>,entry:&Entry,limits:&vk::PhysicalDeviceLimits)->Result<Self,vk::Result>{
        let mut result=Self{device:device.clone(),sets:Vec::new(),layout:vk::PipelineLayout::null(),pipeline:vk::Pipeline::null(),shared_layout:None,samplers:BTreeMap::new()};
        let mut counts=[0u32;4];for b in &entry.bindings{counts[b.kind as usize]+=1;}
        let stage=[limits.max_per_stage_descriptor_sampled_images,limits.max_per_stage_descriptor_storage_images,
            limits.max_per_stage_descriptor_uniform_buffers,limits.max_per_stage_descriptor_samplers];
        let layout=[limits.max_descriptor_set_sampled_images,limits.max_descriptor_set_storage_images,
            limits.max_descriptor_set_uniform_buffers,limits.max_descriptor_set_samplers];
        if limits.max_bound_descriptor_sets<2||counts.iter().sum::<u32>()>limits.max_per_stage_resources||
            (0..4).any(|i|counts[i]>stage[i]||counts[i]>layout[i]){return Err(vk::Result::ERROR_INITIALIZATION_FAILED);}
        if let Some(plan)=&entry.plan{
            let shared=unsafe{vd::Layout::new(device,plan.clone(),limits)}.map_err(|e|match e{
                vd::Error::Vulkan(v)=>v,_=>vk::Result::ERROR_INITIALIZATION_FAILED})?;
            result.layout=shared.pipeline_layout();
            result.shared_layout=Some(shared);
            for (&key,&s) in &entry.samplers{
                if let Some(info)=sampler_info(s,limits){
                    let handle=unsafe{device.create_sampler(&info,None)}?;
                    result.samplers.insert(key,Arc::new(NativeSampler{device:device.clone(),handle,linear:s[0]&0x15!=0}));
                }
            }
        }else{
            // Always retain spaces 0 and 1, including empty trailing set 1.
            // Creation-only entries never acquire a fabricated descriptor plan.
            for set in 0..2{
                let bindings:Vec<_>=entry.bindings.iter().filter(|b|b.set==set).map(|b|vk::DescriptorSetLayoutBinding::default()
                    .binding(b.binding).descriptor_type(b.descriptor_type()).descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE)).collect();
                result.sets.push(unsafe{device.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),None)}?);
            }
            result.layout=unsafe{device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&result.sets),None)}?;
        }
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
    /// Public software-Vulkan control only: original metadata validation
    /// is exercised separately by the container tests. This constructor
    /// is never present in a production build.
    #[cfg(test)]
    pub(crate) fn inline_control(words:Vec<u32>)->Result<(Self,Vec<u8>),String>{
        if !crate::shader_reflection::singleton_root_uniform(&words,0,2055){
            return Err("synthetic inline block layout".into());
        }
        let root=b"synthetic inline root".to_vec();let shader=b"synthetic inline shader".to_vec();
        let mut request=Vec::new();
        request.extend((root.len() as u32).to_le_bytes());request.extend((shader.len() as u32).to_le_bytes());
        request.extend(&root);request.extend(&shader);
        let plan=rd::Plan::new(vec![
            rd::Requirement{binding:rd::Binding{set:0,register:7,kind:rd::Kind::UniformBuffer},
                source:rd::Source::RootConstant{root_parameter:1},shape:rd::Shape::Uniform},
            rd::Requirement{binding:rd::Binding{set:1,register:5,kind:rd::Kind::StorageImage},
                source:rd::Source::Table{root_parameter:0,byte_offset:0},shape:rd::Shape::Image{
                    dimension:rd::Dimension::D2,arrayed:false,storage_format:Some(vk::Format::R32G32B32A32_SFLOAT.as_raw() as u32)}},
        ]).map_err(|_|"synthetic inline plan")?;
        let entry=Entry{root,shader,words,bindings:vec![Binding{set:0,binding:2055,kind:2},
            Binding{set:1,binding:1029,kind:1}],plan:Some(plan),samplers:BTreeMap::new()};
        Ok((Self{entries:vec![entry],pipelines:BTreeMap::new()},request))
    }
    #[cfg(test)]
    pub(crate) fn sparse_sample_control(words:Vec<u32>)->Result<(Self,Vec<u8>),String>{
        let root=b"synthetic sparse sample root".to_vec();let shader=b"synthetic sparse sample shader".to_vec();
        let mut request=Vec::new();
        request.extend((root.len() as u32).to_le_bytes());request.extend((shader.len() as u32).to_le_bytes());
        request.extend(&root);request.extend(&shader);
        let source=|byte_offset|rd::Source::Table{root_parameter:0,byte_offset};
        let plan=rd::Plan::new(vec![
            rd::Requirement{binding:rd::Binding{set:0,register:0,kind:rd::Kind::SampledImage},source:source(0),
                shape:rd::Shape::Image{dimension:rd::Dimension::D2,arrayed:false,storage_format:None}},
            rd::Requirement{binding:rd::Binding{set:0,register:0,kind:rd::Kind::Sampler},
                source:rd::Source::StaticSampler{space:0,register:0},shape:rd::Shape::Sampler},
            rd::Requirement{binding:rd::Binding{set:0,register:0,kind:rd::Kind::StorageImage},source:source(32),
                shape:rd::Shape::Image{dimension:rd::Dimension::D2,arrayed:false,storage_format:Some(vk::Format::R8G8B8A8_UNORM.as_raw() as u32)}},
        ]).map_err(|_|"synthetic sparse sample plan")?;
        let entry=Entry{root,shader,words,bindings:vec![Binding{set:0,binding:0,kind:0},
            Binding{set:0,binding:1024,kind:1},Binding{set:0,binding:3072,kind:3}],plan:Some(plan),
            samplers:BTreeMap::from([((0,0),[0,3,3,3,0,1,1,0,0,0,0,0,0])])};
        Ok((Self{entries:vec![entry],pipelines:BTreeMap::new()},request))
    }
    pub(crate) fn load(path:&Path)->Result<Self,String>{
        if !path.is_absolute()||!fs::symlink_metadata(path).map_err(|e|e.to_string())?.file_type().is_file(){return Err("invalid compute package path".into());}
        let mut bytes=Vec::new();fs::File::open(path).map_err(|e|e.to_string())?.take((MAX_PACKAGE+1) as u64).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        if bytes.len()>MAX_PACKAGE{return Err("compute package budget".into());}
        let mut entries=read_entries(&bytes)?;
        if let Some(path)=std::env::var_os("WORMHOLE_NATIVE_RETAIL_BINDINGS"){
            let path=Path::new(&path);
            if !path.is_absolute()||!fs::symlink_metadata(path).is_ok_and(|m|m.is_file()){return Err("invalid binding manifest file".into());}
            let mut metadata=Vec::new();
            fs::File::open(path).map_err(|_|"open binding manifest")?.take(1024*1024+1).read_to_end(&mut metadata).map_err(|_|"read binding manifest")?;
            if metadata.len()>1024*1024{return Err("binding manifest budget".into());}
            attach_plans(&mut entries,&metadata)?;
        }
        Ok(Self{entries,pipelines:BTreeMap::new()})
    }
    pub(crate) fn plan(&self,index:usize)->Option<&rd::Plan>{self.entries.get(index)?.plan.as_ref()}
    // Only the logical addressing model proves that the descriptor
    // inventory bounds shader-visible memory. Physical pointers are opaque.
    pub(crate) fn logical_addressing(&self,index:usize)->bool{
        self.entries.get(index).is_some_and(|entry|logical_addressing(&entry.words))
    }
    pub(crate) fn pipeline(&self,index:usize)->Option<vk::Pipeline>{Some(self.pipelines.get(&index)?.pipeline)}
    pub(crate) fn layout(&self,index:usize)->Option<Arc<vd::Layout>>{self.pipelines.get(&index)?.shared_layout.clone()}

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

    pub(crate) fn sampler(&self,index:usize,space:u32,register:u32)->Option<Arc<NativeSampler>>{
        self.pipelines.get(&index)?.samplers.get(&(space,register)).cloned()
    }
    pub(crate) fn dispatch_plan(&self,index:usize)->Option<&rd::Plan>{
        let entry=self.entries.get(index)?;
        let plan=self.plan(index)?;
        let mut table=false;
        for r in plan.requirements(){
            match (r.shape,r.source){
                (rd::Shape::Image{..}|rd::Shape::Uniform,rd::Source::Table{..})=>table=true,
                (rd::Shape::Uniform,rd::Source::RootConstant{..})=>{},
                (rd::Shape::Sampler,rd::Source::StaticSampler{space,register})=>{
                    self.pipelines.get(&index)?.samplers.get(&(space,register))?;
                },
                _=>return None,
            }
        }
        (table&&Self::float_images(&entry.words)).then_some(plan)
    }
    #[cfg(test)]
    pub(crate) fn image_plan(&self,index:usize)->Option<&rd::Plan>{
        let entry=self.entries.get(index)?;
        let plan=self.plan(index)?;
        (plan.requirements().iter().all(|r|matches!(r.shape,rd::Shape::Image{..}))&&Self::float_images(&entry.words)).then_some(plan)
    }
    pub(crate) fn create(&mut self,device:&Device,cache:Option<vk::PipelineCache>,data:&[u8],limits:&vk::PhysicalDeviceLimits)->Result<usize,crate::persistent::Error>{
        use crate::persistent::Error;
        let (root,shader)=request(data).map_err(|_|Error::Invalid)?;
        let Some(index)=self.entries.iter().position(|e|e.root==root&&e.shader==shader)else{
            println!("V07 RETAIL_COMPUTE_UNKNOWN_IDENTITY");return Err(Error::Invalid);
        };
        if !self.pipelines.contains_key(&index){
            let e=&self.entries[index];let pipeline=Pipeline::new(device,cache,e,limits).map_err(|err|{
                eprintln!("V07 RETAIL_COMPUTE_DRIVER_REJECT index={index} result={err:?}");
                if err==vk::Result::ERROR_DEVICE_LOST{Error::Backend}else{Error::Invalid}
            })?;
            self.pipelines.insert(index,pipeline);
            println!("V07 RETAIL_COMPUTE_DRIVER_CREATED index={index} descriptors={}",e.bindings.len());
            println!("V07 RETAIL_COMPUTE_CREATION_PROFILE index={index} plan_attached={}",u8::from(e.plan.is_some()));
        }
        Ok(index)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn manifest_identity_precedes_descriptor_use(){
        let mut entry=Entry{root:b"r".to_vec(),shader:b"compute".to_vec(),words:vec![0x07230203],
            bindings:Vec::new(),plan:None,samplers:BTreeMap::new()};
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
            assert_eq!(library.entries.iter().filter(|e|e.plan.as_ref().is_some_and(|p|
                !p.requirements().iter().any(|r|matches!(r.source,rd::Source::RootConstant{..})))).count(),32);
            assert_eq!((0..42).filter(|&i|library.image_plan(i).is_some()).collect::<Vec<_>>(),[9]);
            println!("V07 PHYSICAL_PLAN_AUDIT identities=42 physical=32 image_only=1");
        }
    }
    #[test]fn invalid_plan_isolated_but_identity_remains_global(){
        let make=|shader:u8|Entry{root:b"r".to_vec(),shader:vec![shader],words:vec![0x07230203],
            bindings:Vec::new(),plan:None,samplers:BTreeMap::new()};
        let mut entries=[make(1),make(2)];
        let digest=|data:&[u8]|Sha256::digest(data).iter().map(|b|format!("{b:02x}")).collect::<String>();
        let rows:Vec<_>=entries.iter().enumerate().map(|(index,e)|serde_json::json!({
            "index":index,"root_sha256":digest(&e.root),"shader_sha256":digest(&e.shader),
            "normalized_spirv_sha256":digest(&e.words[0].to_le_bytes()),
            "bindings":[],"physical_resources":if index==0{serde_json::json!([])}else{Value::Null}
        })).collect();
        assert!(build_plan(&rows[0],&entries[0]).is_err());
        assert!(build_plan(&rows[1],&entries[1]).unwrap().is_none());
        attach_plans(&mut entries,serde_json::to_string(&rows).unwrap().as_bytes()).unwrap();
        assert!(entries.iter().all(|e|e.plan.is_none()&&e.samplers.is_empty()));
        let mut wrong=rows;wrong[1]["shader_sha256"]=Value::Null;
        assert!(attach_plans(&mut entries,serde_json::to_string(&wrong).unwrap().as_bytes()).is_err());
    }
    #[test]fn physical_sampler_profile_preserves_quantized_fields(){
        let l=vk::PhysicalDeviceLimits{max_sampler_lod_bias:2.0,..Default::default()};
        let base=[1<<3|2<<6,128|(1024<<12),0x3f00|(1<<20)|(1<<22)|(2<<26)|(1<<29),0];
        let info=physical_sampler_info(base,&l,false).unwrap();
        assert_eq!(info.mip_lod_bias,-1.0);assert_eq!(info.min_lod,0.5);assert_eq!(info.max_lod,4.0);
        assert_eq!(info.min_filter,vk::Filter::LINEAR);assert_eq!(info.mag_filter,vk::Filter::LINEAR);
        assert_eq!(info.mipmap_mode,vk::SamplerMipmapMode::LINEAR);
        assert_eq!(info.address_mode_u,vk::SamplerAddressMode::REPEAT);
        assert_eq!(info.address_mode_v,vk::SamplerAddressMode::MIRRORED_REPEAT);
        assert_eq!(info.address_mode_w,vk::SamplerAddressMode::CLAMP_TO_EDGE);
        assert!(physical_sampler_info(base,&l,true).is_none());
        let point=[6,0,1<<26|1<<29,2<<30];
        assert_eq!(physical_sampler_info(point,&l,true).unwrap().border_color,vk::BorderColor::INT_OPAQUE_WHITE);
        for (i,v) in [(0,1<<9),(0,1<<12),(0,1<<29),(0,3),(1,1<<24),(1,4095<<12),
            (2,1<<26),(2,3<<20|1<<26|1<<29),(2,0x1000|1<<26|1<<29),(3,3<<30),(3,1)]{
            let mut bad=base;bad[i]=v;assert!(physical_sampler_info(bad,&l,false).is_none(),"{i} {v:x}");
        }
    }
    #[test]fn static_sampler_profile_preserves_fields(){
        let l=vk::PhysicalDeviceLimits{max_sampler_lod_bias:2.0,..Default::default()};
        let base=[0x15,1,2,3,0,1,8,0,0,1.0f32.to_bits(),7,1,0];
        let linear=sampler_info(base,&l).unwrap();
        assert_eq!(linear.min_filter,vk::Filter::LINEAR);assert_eq!(linear.mag_filter,vk::Filter::LINEAR);
        assert_eq!(linear.mipmap_mode,vk::SamplerMipmapMode::LINEAR);
        assert_eq!(linear.address_mode_u,vk::SamplerAddressMode::REPEAT);
        assert_eq!(linear.address_mode_v,vk::SamplerAddressMode::MIRRORED_REPEAT);
        assert_eq!(linear.address_mode_w,vk::SamplerAddressMode::CLAMP_TO_EDGE);
        let mut point=base;point[0]=0;point[1]=4;point[7]=2;point[4]=(-1.0f32).to_bits();
        let info=sampler_info(point,&l).unwrap();
        assert_eq!(info.min_filter,vk::Filter::NEAREST);assert_eq!(info.border_color,vk::BorderColor::FLOAT_OPAQUE_WHITE);assert_eq!(info.mip_lod_bias,-1.0);
        for (i,v) in [(0,0x55),(0,0x80),(0,0x100),(1,5),(4,f32::NAN.to_bits()),(4,3.0f32.to_bits()),
            (6,9),(7,3),(8,2.0f32.to_bits()),(9,f32::INFINITY.to_bits()),(12,5)]{
            let mut bad=base;bad[i]=v;assert!(sampler_info(bad,&l).is_none());
        }
    }
    #[test]fn compute_spirv_structural_bounds(){
        let mut words=vec![0x07230203,0x00010600,0,9,0,
            (3<<16)|14,0,1,(5<<16)|15,5,1,u32::from_le_bytes(*b"main"),0];
        assert!(validate_compute_spirv(&words).is_ok());
        for n in 0..words.len(){assert!(validate_compute_spirv(&words[..n]).is_err());}
        words.push(0);assert!(validate_compute_spirv(&words).is_err());words.pop();
        words[9]=4;assert!(validate_compute_spirv(&words).is_err());words[9]=5;
        words[10]=9;assert!(validate_compute_spirv(&words).is_err());words[10]=1;
        words.extend_from_within(8..13);assert!(validate_compute_spirv(&words).is_err());
    }
    #[test]fn retail_compute_request_bounds(){
        let mut b=vec![];b.extend(1u32.to_le_bytes());b.extend(2u32.to_le_bytes());b.extend([1,2,3]);
        assert_eq!(request(&b).unwrap(),(&[1][..],&[2,3][..]));
        b.push(4);assert!(request(&b).is_err());assert!(request(&b[..7]).is_err());
        assert!(read_entries(b"WHCSO1\0\0\0\0\0\0").is_err());
    }
}

#[cfg(test)]
mod core_address_model_tests{
    use super::*;
    #[test]fn logical_model_is_required_for_precise_dependencies(){
        let mut words=vec![0x07230203,0x00010300,0,2,0,(3<<16)|14,0,1,(5<<16)|15,5,1,u32::from_le_bytes(*b"main"),0];
        assert!(logical_addressing(&words));
        words[6]=5348;assert!(!logical_addressing(&words));
        words[6]=0;words.pop();assert!(!logical_addressing(&words));
    }
}
