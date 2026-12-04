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
#[cfg(test)]
mod tests{
    use super::*;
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
