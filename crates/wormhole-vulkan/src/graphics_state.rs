// SPDX-License-Identifier: GPL-3.0-only
//! Semantic lowering of standard D3D12 raster, depth and blend state.
//! This is not a decoder for Xbox packed PSOs. Callers must normalize
//! the guest ABI, check physical features and bind the actual shaders.
use ash::vk;
use crate::Result;

pub fn comparison(n:u32)->Result<vk::CompareOp>{
    use vk::CompareOp as V;
    Ok(match n{1=>V::NEVER,2=>V::LESS,3=>V::EQUAL,4=>V::LESS_OR_EQUAL,
        5=>V::GREATER,6=>V::NOT_EQUAL,7=>V::GREATER_OR_EQUAL,8=>V::ALWAYS,
        _=>return Err("unknown comparison function".into())})
}
pub fn stencil_op(n:u32)->Result<vk::StencilOp>{
    use vk::StencilOp as V;
    Ok(match n{1=>V::KEEP,2=>V::ZERO,3=>V::REPLACE,4=>V::INCREMENT_AND_CLAMP,
        5=>V::DECREMENT_AND_CLAMP,6=>V::INVERT,7=>V::INCREMENT_AND_WRAP,8=>V::DECREMENT_AND_WRAP,
        _=>return Err("unknown stencil operation".into())})
}
pub fn blend_factor(n:u32,alpha:bool)->Result<vk::BlendFactor>{
    use vk::BlendFactor as V;
    Ok(match n{
        1=>V::ZERO,2=>V::ONE,
        3 if !alpha=>V::SRC_COLOR,4 if !alpha=>V::ONE_MINUS_SRC_COLOR,
        5=>V::SRC_ALPHA,6=>V::ONE_MINUS_SRC_ALPHA,
        7=>V::DST_ALPHA,8=>V::ONE_MINUS_DST_ALPHA,
        9 if !alpha=>V::DST_COLOR,10 if !alpha=>V::ONE_MINUS_DST_COLOR,
        11 if !alpha=>V::SRC_ALPHA_SATURATE,
        14=>if alpha{V::CONSTANT_ALPHA}else{V::CONSTANT_COLOR},
        15=>if alpha{V::ONE_MINUS_CONSTANT_ALPHA}else{V::ONE_MINUS_CONSTANT_COLOR},
        16 if !alpha=>V::SRC1_COLOR,17 if !alpha=>V::ONE_MINUS_SRC1_COLOR,
        18=>V::SRC1_ALPHA,19=>V::ONE_MINUS_SRC1_ALPHA,
        _=>return Err("unsupported blend factor or alpha component".into())
    })
}
pub fn blend_op(n:u32)->Result<vk::BlendOp>{
    use vk::BlendOp as V;
    Ok(match n{1=>V::ADD,2=>V::SUBTRACT,3=>V::REVERSE_SUBTRACT,4=>V::MIN,5=>V::MAX,
        _=>return Err("unknown blend operation".into())})
}
pub fn logic_op(n:u32)->Result<vk::LogicOp>{
    use vk::LogicOp as V;
    Ok(match n{0=>V::CLEAR,1=>V::SET,2=>V::COPY,3=>V::COPY_INVERTED,4=>V::NO_OP,
        5=>V::INVERT,6=>V::AND,7=>V::NAND,8=>V::OR,9=>V::NOR,10=>V::XOR,11=>V::EQUIVALENT,
        12=>V::AND_REVERSE,13=>V::AND_INVERTED,14=>V::OR_REVERSE,15=>V::OR_INVERTED,
        _=>return Err("unknown logic operation".into())})
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct BlendTarget{
    pub enabled:bool,pub src:u32,pub dst:u32,pub op:u32,
    pub src_alpha:u32,pub dst_alpha:u32,pub op_alpha:u32,pub write_mask:u32,
}
impl BlendTarget{
    pub fn lower(self,dual_source:bool)->Result<vk::PipelineColorBlendAttachmentState>{
        if self.write_mask&!15!=0{return Err("invalid color write mask".into());}
        let mut v=vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(self.enabled).color_write_mask(vk::ColorComponentFlags::from_raw(self.write_mask));
        if self.enabled{
            if !dual_source&&[self.src,self.dst,self.src_alpha,self.dst_alpha].iter().any(|n|(16..=19).contains(n)){
                return Err("dual-source blending unavailable".into());
            }
            v=v.src_color_blend_factor(blend_factor(self.src,false)?)
                .dst_color_blend_factor(blend_factor(self.dst,false)?).color_blend_op(blend_op(self.op)?)
                .src_alpha_blend_factor(blend_factor(self.src_alpha,true)?)
                .dst_alpha_blend_factor(blend_factor(self.dst_alpha,true)?).alpha_blend_op(blend_op(self.op_alpha)?);
        }
        Ok(v)
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct StencilFace {pub fail:u32,pub depth_fail:u32,pub pass:u32,pub compare:u32}
impl StencilFace {
    fn lower(self,read:u32,write:u32,reference:u32)->Result<vk::StencilOpState>{
        Ok(vk::StencilOpState::default().fail_op(stencil_op(self.fail)?)
            .depth_fail_op(stencil_op(self.depth_fail)?).pass_op(stencil_op(self.pass)?)
            .compare_op(comparison(self.compare)?).compare_mask(read).write_mask(write).reference(reference))
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct DepthStencil {
    pub depth_test:bool,pub depth_write:bool,pub depth_compare:u32,pub stencil_test:bool,
    pub front:StencilFace,pub back:StencilFace,pub read_mask:u32,pub write_mask:u32,
}
impl DepthStencil{
    pub(crate) fn decode(words:[u32;14],format:vk::Format)->Result<Self>{
        let [test,write,compare,stencil,read_mask,write_mask,ff,fd,fp,fc,bf,bd,bp,bc]=words;
        if test>1||write>1||stencil>1||write>test{return Err("invalid depth enable or write state".into());}
        let result=Self{depth_test:test!=0,depth_write:write!=0,depth_compare:compare,stencil_test:stencil!=0,
            front:StencilFace{fail:ff,depth_fail:fd,pass:fp,compare:fc},
            back:StencilFace{fail:bf,depth_fail:bd,pass:bp,compare:bc},read_mask,write_mask};
        let has_stencil=matches!(format,vk::Format::D32_SFLOAT_S8_UINT|vk::Format::D24_UNORM_S8_UINT);
        result.lower(format!=vk::Format::UNDEFINED,has_stencil,0)?;
        if format==vk::Format::UNDEFINED||(!result.depth_test&&!result.stencil_test){
            return Err("depth execution requires active depth or stencil state".into());
        }
        Ok(result)
    }
    pub fn lower(self,has_depth:bool,has_stencil:bool,reference:u32)->Result<vk::PipelineDepthStencilStateCreateInfo<'static>>{
        if (self.depth_test&&!has_depth)||(self.stencil_test&&!has_stencil)||self.read_mask>255||self.write_mask>255||reference>255{
            return Err("depth/stencil attachment or mask mismatch".into());
        }
        let mut v=vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(self.depth_test).depth_write_enable(self.depth_test&&self.depth_write).stencil_test_enable(self.stencil_test);
        if self.depth_test{v=v.depth_compare_op(comparison(self.depth_compare)?);}
        if self.stencil_test{v=v.front(self.front.lower(self.read_mask,self.write_mask,reference)?)
            .back(self.back.lower(self.read_mask,self.write_mask,reference)?);}
        Ok(v)
    }
}
/// Translate raster state for the conservative negative-height viewport
/// convention used by the existing D3D clip-space path. The caller must
/// choose front face consistently with its actual shader/viewport transform.
/// DepthClipEnable=false needs an explicit supported depth-clamp policy.
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Raster {
    pub fill:u32,pub cull:u32,pub counter_clockwise:bool,pub depth_clip:bool,
    pub depth_bias:f32,pub bias_clamp:f32,pub slope_bias:f32,
}
impl Raster{
    pub fn lower(self,wireframe:bool,depth_clamp:bool,bias_clamp:bool)->Result<vk::PipelineRasterizationStateCreateInfo<'static>>{
        let polygon=match self.fill{2 if wireframe=>vk::PolygonMode::LINE,3=>vk::PolygonMode::FILL,
            _=>return Err("unsupported fill mode".into())};
        let cull=match self.cull{1=>vk::CullModeFlags::NONE,2=>vk::CullModeFlags::FRONT,3=>vk::CullModeFlags::BACK,
            _=>return Err("unknown cull mode".into())};
        if !self.depth_clip&&!depth_clamp{return Err("depth clamp unavailable".into());}
        if ![self.depth_bias,self.bias_clamp,self.slope_bias].iter().all(|v|v.is_finite())||
            (self.bias_clamp!=0.0&&!bias_clamp){return Err("invalid or unsupported depth bias".into());}
        Ok(vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(polygon).cull_mode(cull)
            .front_face(if self.counter_clockwise{vk::FrontFace::COUNTER_CLOCKWISE}else{vk::FrontFace::CLOCKWISE})
            .depth_clamp_enable(!self.depth_clip).line_width(1.0)
            .depth_bias_enable(self.depth_bias!=0.0||self.slope_bias!=0.0)
            .depth_bias_constant_factor(self.depth_bias).depth_bias_clamp(self.bias_clamp).depth_bias_slope_factor(self.slope_bias))
    }
}
/// Immutable graphics state that must participate in native PSO identity.
/// Floats are stored as exact bits; invalid encodings are rejected before use.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct RasterProfile(pub [u32;9]);
impl Default for RasterProfile{
    fn default()->Self{Self([1,u32::MAX,0,3,1,1,0,0,0])}
}
impl RasterProfile{
    pub(crate) fn decode(words:[u32;9])->Result<Self>{
        let [samples,_,alpha,fill,cull,ccw,_,clamp,slope]=words;
        if !matches!(samples,1|2|4|8)||alpha>1||!matches!(fill,2|3)||!matches!(cull,1|2|3)||ccw>1||
            !f32::from_bits(clamp).is_finite()||!f32::from_bits(slope).is_finite()||
            (alpha!=0&&samples==1){return Err("unsupported raster/multisample state".into());}
        Ok(Self(words))
    }
    pub(crate) fn samples(self)->u32{self.0[0]}
    pub(crate) fn raster(self,clip:bool)->Raster{
        Raster{fill:self.0[3],cull:self.0[4],counter_clockwise:self.0[5]!=0,depth_clip:clip,
            depth_bias:(self.0[6] as i32) as f32,bias_clamp:f32::from_bits(self.0[7]),slope_bias:f32::from_bits(self.0[8])}
    }
}
/// D3D viewport and signed scissor are snapshotted at draw recording.
#[derive(Clone,Copy,Debug,PartialEq)]
pub(crate) struct DrawState{pub viewport:[f32;6],pub scissor:[i32;4]}
impl DrawState{
    pub(crate) fn decode(bytes:&[u8])->Result<Self>{
        if bytes.len()!=40{return Err("invalid dynamic draw state extent".into());}
        let at=|i:usize|u32::from_le_bytes(bytes[4*i..4*i+4].try_into().unwrap());
        Ok(Self{viewport:std::array::from_fn(|i|f32::from_bits(at(i))),scissor:std::array::from_fn(|i|at(i+6) as i32)})
    }
    pub(crate) fn lower(self,width:u32,height:u32,limits:&vk::PhysicalDeviceLimits)->Result<(vk::Viewport,vk::Rect2D)>{
        let [x,y,w,h,near,far]=self.viewport;
        let [left,top,right,bottom]=self.scissor;
        let [lo,hi]=limits.viewport_bounds_range;
        if !self.viewport.iter().all(|n|n.is_finite())||w<=0.||h<=0.||
            w>limits.max_viewport_dimensions[0] as f32||h>limits.max_viewport_dimensions[1] as f32||
            x<lo||y<lo||x+w>hi||y+h>hi||near<0.||far>1.||near>far||left>right||top>bottom||
            width>i32::MAX as u32||height>i32::MAX as u32{
            return Err("invalid viewport or scissor".into());
        }
        let x0=left.clamp(0,width as i32);let x1=right.clamp(0,width as i32);
        let y0=top.clamp(0,height as i32);let y1=bottom.clamp(0,height as i32);
        Ok((vk::Viewport{x,y:y+h,width:w,height:-h,min_depth:near,max_depth:far},
            vk::Rect2D{offset:vk::Offset2D{x:x0,y:y0},extent:vk::Extent2D{width:(x1-x0) as u32,height:(y1-y0) as u32}}))
    }
}
/// A native dynamic-rendering graphics pipeline request. Shader translation,
/// stage-interface linkage, descriptor layouts and enabled device features
/// must be validated by the caller before constructing this request.
pub struct PipelineDesc<'a>{
    pub stages:&'a [vk::PipelineShaderStageCreateInfo<'a>],
    pub bindings:&'a [vk::VertexInputBindingDescription],
    pub attributes:&'a [vk::VertexInputAttributeDescription],
    pub topology:vk::PrimitiveTopology,
    pub primitive_restart:bool,
    pub raster:Raster,
    pub depth:DepthStencil,
    pub blend:&'a [BlendTarget],
    pub independent_blend:bool,
    pub logic:Option<u32>,
    pub samples:vk::SampleCountFlags,
    pub sample_mask:&'a [u32],
    pub alpha_to_coverage:bool,
    pub color:&'a [vk::Format],
    pub depth_format:vk::Format,
    pub stencil_format:vk::Format,
    pub layout:vk::PipelineLayout,
}
#[derive(Clone,Copy,Debug,Default)]
pub struct PipelineFeatures {
    pub wireframe:bool,pub depth_clamp:bool,pub bias_clamp:bool,
    pub dual_source_blend:bool,pub independent_blend:bool,pub logic_op:bool,
}
impl PipelineDesc<'_>{
    /// Caller supplies enabled features, not merely features supported by
    /// the physical device. All raw shader/layout handles must be live and
    /// owned by d; their reflected interfaces must already be linked.
    /// On success the caller owns the returned pipeline.
    pub unsafe fn create(&self,d:&ash::Device,cache:vk::PipelineCache,features:PipelineFeatures)->Result<vk::Pipeline>{
        if self.layout==vk::PipelineLayout::null()||self.color.len()>8||
            self.blend.len()!=self.color.len()||
            self.stages.len()!=2||
            self.stages.iter().filter(|s|s.stage==vk::ShaderStageFlags::VERTEX).count()!=1||
            self.stages.iter().filter(|s|s.stage==vk::ShaderStageFlags::FRAGMENT).count()!=1||
            self.stages.iter().any(|s|s.module==vk::ShaderModule::null())||
            !matches!(self.topology,vk::PrimitiveTopology::POINT_LIST|vk::PrimitiveTopology::LINE_LIST|
                vk::PrimitiveTopology::LINE_STRIP|vk::PrimitiveTopology::TRIANGLE_LIST|vk::PrimitiveTopology::TRIANGLE_STRIP)||
            (self.primitive_restart&&!matches!(self.topology,vk::PrimitiveTopology::LINE_STRIP|vk::PrimitiveTopology::TRIANGLE_STRIP))||
            !matches!(self.samples,vk::SampleCountFlags::TYPE_1|vk::SampleCountFlags::TYPE_2|vk::SampleCountFlags::TYPE_4|
                vk::SampleCountFlags::TYPE_8|vk::SampleCountFlags::TYPE_16|vk::SampleCountFlags::TYPE_32|vk::SampleCountFlags::TYPE_64)||
            self.sample_mask.len()!=self.samples.as_raw().div_ceil(32) as usize{
            return Err("invalid or unsupported native graphics pipeline shape".into());
        }
        let mut binding_ids=std::collections::BTreeSet::new();
        for b in self.bindings{if !binding_ids.insert(b.binding){return Err("duplicate vertex binding".into());}}
        let mut locations=std::collections::BTreeSet::new();
        for a in self.attributes{
            if !locations.insert(a.location)||!binding_ids.contains(&a.binding)||a.format==vk::Format::UNDEFINED{
                return Err("invalid vertex attribute".into());
            }
        }
        if self.independent_blend&&!features.independent_blend{return Err("independent blending unavailable".into());}
        if self.blend.windows(2).any(|p|p[0]!=p[1])&&!self.independent_blend{return Err("non-independent blend target mismatch".into());}
        if self.logic.is_some()&&(!features.logic_op||self.blend.iter().any(|b|b.enabled)){
            return Err("unsupported logic/blend combination".into());
        }
        let vertex=vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(self.bindings).vertex_attribute_descriptions(self.attributes);
        let assembly=vk::PipelineInputAssemblyStateCreateInfo::default().topology(self.topology).primitive_restart_enable(self.primitive_restart);
        let viewport=vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster=self.raster.lower(features.wireframe,features.depth_clamp,features.bias_clamp)?;
        let samples=vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(self.samples)
            .sample_mask(self.sample_mask).alpha_to_coverage_enable(self.alpha_to_coverage);
        let depth=self.depth.lower(self.depth_format!=vk::Format::UNDEFINED,self.stencil_format!=vk::Format::UNDEFINED,0)?;
        let targets=self.blend.iter().map(|b|b.lower(features.dual_source_blend)).collect::<Result<Vec<_>>>()?;
        let mut blend=vk::PipelineColorBlendStateCreateInfo::default().attachments(&targets);
        if let Some(op)=self.logic{blend=blend.logic_op_enable(true).logic_op(logic_op(op)?);}
        let mut dynamics=vec![vk::DynamicState::VIEWPORT,vk::DynamicState::SCISSOR];
        if self.blend.iter().any(|b|b.enabled&&[b.src,b.dst,b.src_alpha,b.dst_alpha].iter().any(|n|matches!(*n,14|15))){
            dynamics.push(vk::DynamicState::BLEND_CONSTANTS);
        }
        if self.depth.stencil_test{dynamics.push(vk::DynamicState::STENCIL_REFERENCE);}
        let dynamic=vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamics);
        let mut rendering=vk::PipelineRenderingCreateInfo::default().color_attachment_formats(self.color)
            .depth_attachment_format(self.depth_format).stencil_attachment_format(self.stencil_format);
        let info=vk::GraphicsPipelineCreateInfo::default().stages(self.stages).vertex_input_state(&vertex)
            .input_assembly_state(&assembly).viewport_state(&viewport).rasterization_state(&raster)
            .multisample_state(&samples).depth_stencil_state(&depth).color_blend_state(&blend)
            .dynamic_state(&dynamic).layout(self.layout).push_next(&mut rendering);
        match unsafe{d.create_graphics_pipelines(cache,&[info],None)}{
            Ok(mut p) if p.len()==1=>Ok(p.remove(0)),
            Ok(p)=>{for v in p{unsafe{d.destroy_pipeline(v,None)}}Err("unexpected pipeline count".into())},
            Err((p,e))=>{for v in p{if v!=vk::Pipeline::null(){unsafe{d.destroy_pipeline(v,None)}}}Err(e.to_string())}
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn raster_profile_validation(){
        let mut words=RasterProfile::default().0;
        words[0]=4;words[2]=1;words[4]=3;words[6]=(-2i32) as u32;
        let p=RasterProfile::decode(words).unwrap();
        assert_eq!(p.samples(),4);assert_eq!(p.raster(true).depth_bias,-2.);
        for (i,v) in [(0,3),(2,2),(3,0),(4,4),(5,2),(7,f32::NAN.to_bits()),(8,f32::INFINITY.to_bits())]{
            let mut bad=words;bad[i]=v;assert!(RasterProfile::decode(bad).is_err());
        }
    }
    #[test]fn dynamic_draw_bounds(){
        let limits=vk::PhysicalDeviceLimits{max_viewport_dimensions:[4096,4096],viewport_bounds_range:[-8192.,8191.],..Default::default()};
        let state=DrawState{viewport:[2.,3.,5.,4.,0.2,0.8],scissor:[-1,2,100,6]};
        let (v,r)=state.lower(8,8,&limits).unwrap();
        assert_eq!((v.x,v.y,v.width,v.height,v.min_depth,v.max_depth),(2.,7.,5.,-4.,0.2,0.8));
        assert_eq!((r.offset.x,r.offset.y,r.extent.width,r.extent.height),(0,2,8,4));
        let outside=DrawState{scissor:[20,20,30,30],..state}.lower(8,8,&limits).unwrap().1;
        assert_eq!(outside.extent.width,0);assert_eq!(outside.extent.height,0);
        for (i,n) in [(0,f32::NAN),(1,-8193.),(2,0.),(3,4097.),(4,0.9),(5,1.1)]{
            let mut bad=state;bad.viewport[i]=n;assert!(bad.lower(8,8,&limits).is_err());
        }
        assert!(DrawState{scissor:[2,0,1,1],..state}.lower(8,8,&limits).is_err());
    }
    #[test]fn depth_execution_contract(){
        let words=[1,1,2,1,255,255,1,1,3,8,1,1,3,8];
        let d=DepthStencil::decode(words,vk::Format::D32_SFLOAT_S8_UINT).unwrap();
        assert!(d.depth_test&&d.depth_write&&d.stencil_test);
        assert!(DepthStencil::decode(words,vk::Format::D32_SFLOAT).is_err());
        assert!(DepthStencil::decode(words,vk::Format::UNDEFINED).is_err());
        for (index,value) in [(0,2),(1,2),(2,9),(3,2),(4,256),(6,9),(13,0)]{
            let mut bad=words;bad[index]=value;
            assert!(DepthStencil::decode(bad,vk::Format::D32_SFLOAT_S8_UINT).is_err());
        }
    }
    #[test]fn state_matrix(){
        for n in 1..=8 {assert!(comparison(n).is_ok());assert!(stencil_op(n).is_ok());}
        assert!(comparison(0).is_err());assert!(stencil_op(9).is_err());
        for n in 0..16{assert!(logic_op(n).is_ok());}assert!(logic_op(16).is_err());
        for n in 1..=5{assert!(blend_op(n).is_ok());}assert!(blend_op(0).is_err());
        for mask in 0..16{for op in 1..=5{
            let b=BlendTarget{enabled:true,src:5,dst:6,op,src_alpha:2,dst_alpha:1,op_alpha:1,write_mask:mask};
            let v=b.lower(false).unwrap();assert_eq!(v.color_write_mask.as_raw(),mask);
            assert_eq!(v.src_color_blend_factor,vk::BlendFactor::SRC_ALPHA);
            assert!(BlendTarget{src:16,..b}.lower(false).is_err());
        }}
        let face=StencilFace{fail:1,depth_fail:4,pass:3,compare:8};
        for depth in [false,true]{for stencil in [false,true]{for compare in 1..=8{
            let d=DepthStencil{depth_test:depth,depth_write:true,depth_compare:compare,stencil_test:stencil,
                front:face,back:face,read_mask:255,write_mask:3};
            let v=d.lower(true,true,17).unwrap();assert_eq!(v.depth_write_enable,if depth{vk::TRUE}else{vk::FALSE});
            assert_eq!(d.lower(false,false,17).is_err(),depth||stencil);
        }}}
        for cull in 1..=3{for ccw in [false,true]{for clip in [false,true]{
            let r=Raster{fill:3,cull,counter_clockwise:ccw,depth_clip:clip,depth_bias:0.,bias_clamp:0.,slope_bias:0.};
            assert!(r.lower(false,true,false).is_ok());assert_eq!(r.lower(false,false,false).is_ok(),clip);
            assert!(Raster{fill:2,..r}.lower(false,true,false).is_err());
            assert!(Raster{depth_bias:f32::NAN,..r}.lower(true,true,true).is_err());
        }}}
    }
}
