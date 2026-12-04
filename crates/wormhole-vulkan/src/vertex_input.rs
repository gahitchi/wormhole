// SPDX-License-Identifier: GPL-3.0-only
//! Checked input assembly for translated shader locations. Guest semantic
//! resolution is a separate compiler contract; no ordinal guessing.
use ash::vk;
use std::collections::BTreeMap;
use crate::Result;

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Numeric { Float, Signed, Unsigned }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Format { pub vk:vk::Format,pub bytes:u32,pub lanes:u32,pub numeric:Numeric,pub alignment:u32 }
pub fn format(dxgi:u32)->Option<Format>{
    use Numeric::*;
    // Three-component 32-bit and packed UINT formats are vertex-only
    // additions to the shared typed-format registry.
    let (vk,bytes,lanes,numeric,alignment)=match dxgi{
        6=>(vk::Format::R32G32B32_SFLOAT,12,3,Float,4),
        7=>(vk::Format::R32G32B32_UINT,12,3,Unsigned,4),
        8=>(vk::Format::R32G32B32_SINT,12,3,Signed,4),
        25=>(vk::Format::A2B10G10R10_UINT_PACK32,4,4,Unsigned,4),
        2|3|4|10..=14|16..=18|24|26|28|30..=32|34..=38|41..=43|49..=52|54|56..=59|61..=64=>{
            let f=crate::retail_format::info(dxgi)?;
            let numeric=match crate::retail_format::integer_color(dxgi){
                Some((true,_))=>Signed,Some((false,_))=>Unsigned,None=>Float,
            };
            let alignment=if matches!(dxgi,24|26){4}else{f.typed.bytes/f.components};
            (f.typed.vk,f.typed.bytes,f.components,numeric,alignment)
        },
        _=>return None,
    };
    Some(Format{vk,bytes,lanes,numeric,alignment})
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Binding {pub slot:u32,pub stride:u32,pub per_instance:bool}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Attribute {pub location:u32,pub slot:u32,pub offset:u32,pub dxgi:u32}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct View {pub slot:u32,pub offset:u64,pub bytes:u64,pub buffer_bytes:u64}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Draw {pub first_vertex:u32,pub vertices:u32,pub first_instance:u32,pub instances:u32}
pub struct Layout{
    pub bindings:Vec<vk::VertexInputBindingDescription>,
    pub attributes:Vec<vk::VertexInputAttributeDescription>,
    pub(crate) types:BTreeMap<u32,Format>,
    spans:BTreeMap<u32,(Binding,u32,u32)>,
}
impl Layout{
    pub fn new(bindings:&[Binding],attributes:&[Attribute],limits:&vk::PhysicalDeviceLimits,
               supported:impl Fn(vk::Format)->bool)->Result<Self>{
        if bindings.len()>32||attributes.len()>32||bindings.len()>limits.max_vertex_input_bindings as usize||
            attributes.len()>limits.max_vertex_input_attributes as usize{return Err("vertex input count limit".into());}
        let mut spans=BTreeMap::new();
        for &b in bindings{
            if b.slot>=32||b.slot>=limits.max_vertex_input_bindings||b.stride>limits.max_vertex_input_binding_stride||
                spans.insert(b.slot,(b,0u32,1u32)).is_some(){return Err("invalid or duplicate vertex binding".into());}
        }
        let mut types=BTreeMap::new();let mut lowered=Vec::new();
        for a in attributes{
            let f=format(a.dxgi).ok_or("unsupported vertex format")?;
            let (b,end,align)=spans.get_mut(&a.slot).ok_or("missing vertex binding")?;
            let extent=a.offset.checked_add(f.bytes).ok_or("vertex attribute overflow")?;
            if a.location>=32||a.location>=limits.max_vertex_input_attributes||a.offset>limits.max_vertex_input_attribute_offset||
                a.offset%f.alignment!=0||b.stride%f.alignment!=0||
                (b.stride!=0&&extent>b.stride)||!supported(f.vk)||types.insert(a.location,f).is_some(){
                return Err("invalid vertex attribute layout or device format".into());
            }
            *end=(*end).max(extent);*align=(*align).max(f.alignment);
            lowered.push(vk::VertexInputAttributeDescription{location:a.location,binding:a.slot,format:f.vk,offset:a.offset});
        }
        if spans.values().any(|(_,end,_)|*end==0){return Err("unused vertex binding".into());}
        lowered.sort_by_key(|a|a.location);
        let bindings=spans.values().map(|(b,_,_)|vk::VertexInputBindingDescription{binding:b.slot,stride:b.stride,
            input_rate:if b.per_instance{vk::VertexInputRate::INSTANCE}else{vk::VertexInputRate::VERTEX}}).collect();
        Ok(Self{bindings,attributes:lowered,types,spans})
    }
    /// Validate the complete set of view ranges before command recording.
    /// Returned intervals are resource-relative and include the actual
    /// first/last fetch, not the entire guest buffer. Zero stride is legal.
    pub fn ranges(&self,views:&[View],draw:Draw)->Result<BTreeMap<u32,(u64,u64)>>{
        if draw.vertices==0||draw.instances==0||u64::from(draw.vertices)*u64::from(draw.instances)>1048576||
            views.len()!=self.spans.len(){return Err("invalid draw extent or view count".into());}
        let vertex_last=draw.first_vertex.checked_add(draw.vertices-1).ok_or("vertex index overflow")?;
        let instance_last=draw.first_instance.checked_add(draw.instances-1).ok_or("instance index overflow")?;
        let mut result=BTreeMap::new();
        for view in views{
            let (b,extent,align)=self.spans.get(&view.slot).ok_or("unknown vertex view slot")?;
            let (first,last)=if b.per_instance{(draw.first_instance,instance_last)}else{(draw.first_vertex,vertex_last)};
            let begin=u64::from(first)*u64::from(b.stride);
            let end=u64::from(last).checked_mul(u64::from(b.stride)).and_then(|n|n.checked_add(u64::from(*extent))).ok_or("vertex fetch overflow")?;
            if view.offset%u64::from(*align)!=0||end>view.bytes||
                view.offset.checked_add(view.bytes).is_none_or(|n|n>view.buffer_bytes){
                return Err("vertex fetch outside bound view".into());
            }
            if result.insert(view.slot,(view.offset+begin,view.offset+end)).is_some(){return Err("duplicate vertex view".into());}
        }
        Ok(result)
    }
}
/// Translate standard list/strip topology. Adjacency, patches and
/// arbitrary instance divisors require separate enabled features.
pub fn topology(value:u32)->Result<vk::PrimitiveTopology>{
    Ok(match value{1=>vk::PrimitiveTopology::POINT_LIST,2=>vk::PrimitiveTopology::LINE_LIST,
        3=>vk::PrimitiveTopology::LINE_STRIP,4=>vk::PrimitiveTopology::TRIANGLE_LIST,
        5=>vk::PrimitiveTopology::TRIANGLE_STRIP,_=>return Err("unsupported primitive topology".into())})
}
#[cfg(test)]
mod tests{
    use super::*;
    use std::collections::BTreeSet;
    fn limits()->vk::PhysicalDeviceLimits{
        vk::PhysicalDeviceLimits{max_vertex_input_bindings:32,max_vertex_input_attributes:32,
            max_vertex_input_binding_stride:2048,max_vertex_input_attribute_offset:2047,..Default::default()}
    }
    #[test]fn format_registry(){
        let mut seen=BTreeSet::new();
        for id in 0..=115{
            if let Some(f)=format(id){
                assert!(seen.insert(f.vk.as_raw()));assert!(f.bytes>=f.alignment&&f.lanes>=1&&f.lanes<=4);
            }
        }
        assert_eq!(format(6).unwrap().bytes,12);assert_eq!(format(25).unwrap().numeric,Numeric::Unsigned);
        for id in [0,1,5,27,29,40,55,65,67,71,91]{assert!(format(id).is_none());}
        for id in 1..=5{assert!(topology(id).is_ok());}assert!(topology(6).is_err());
    }
    #[test]fn layout_and_range_matrix(){
        let bs=[Binding{slot:0,stride:16,per_instance:false},Binding{slot:7,stride:4,per_instance:true}];
        let ats=[Attribute{location:0,slot:0,offset:0,dxgi:6},Attribute{location:1,slot:0,offset:12,dxgi:28},
            Attribute{location:2,slot:7,offset:0,dxgi:42}];
        let l=Layout::new(&bs,&ats,&limits(),|_|true).unwrap();
        let vs=[View{slot:0,offset:32,bytes:96,buffer_bytes:128},View{slot:7,offset:16,bytes:16,buffer_bytes:32}];
        let draw=Draw{first_vertex:2,vertices:4,first_instance:1,instances:3};
        let got=l.ranges(&vs,draw).unwrap();assert_eq!(got[&0],(64,128));assert_eq!(got[&7],(20,32));
        for v in [View{bytes:95,..vs[0]},View{offset:33,..vs[0]},View{buffer_bytes:127,..vs[0]},View{slot:7,..vs[0]}]{
            assert!(l.ranges(&[v,vs[1]],draw).is_err());
        }
        for d in [Draw{vertices:0,..draw},Draw{first_vertex:u32::MAX,..draw},Draw{instances:u32::MAX,..draw}]{
            assert!(l.ranges(&vs,d).is_err());
        }
        assert!(Layout::new(&bs,&ats,&limits(),|f|f!=vk::Format::R32_UINT).is_err());
        assert!(Layout::new(&bs,&[ats[0],ats[0]],&limits(),|_|true).is_err());
        let zero=Layout::new(&[Binding{stride:0,..bs[0]}],&[ats[0]],&limits(),|_|true).unwrap();
        assert_eq!(zero.ranges(&[vs[0]],draw).unwrap()[&0],(32,44));
    }
}
