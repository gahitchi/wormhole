// SPDX-License-Identifier: GPL-3.0-only
//! Typed color formats for bounded single-mip, single-layer no-metadata textures.
//! No typeless aliases, depth, compressed, multisample or render-target admission.
use ash::vk;
#[derive(Clone,Copy,Debug)]
pub(crate) struct Typed { pub dxgi:u32, pub vk:vk::Format, pub bytes:u32 }
#[derive(Clone,Copy,Debug)]
pub(crate) struct FormatInfo{pub typed:Typed,pub gfx:u32,pub components:u32,pub xg:bool,pub general:bool,pub float_clear:bool,pub xg_storage:bool}
include!(concat!(env!("OUT_DIR"),"/retail_formats.rs"));
// Block formats intentionally stay outside the legacy per-texel/XG registry.
pub(crate) fn block_info(dxgi:u32)->Option<FormatInfo>{
    let (vk,bytes,gfx,components)=match dxgi{
        71=>(vk::Format::BC1_RGBA_UNORM_BLOCK,8,169,4),
        72=>(vk::Format::BC1_RGBA_SRGB_BLOCK,8,170,4),
        74=>(vk::Format::BC2_UNORM_BLOCK,16,171,4),
        75=>(vk::Format::BC2_SRGB_BLOCK,16,172,4),
        77=>(vk::Format::BC3_UNORM_BLOCK,16,173,4),
        78=>(vk::Format::BC3_SRGB_BLOCK,16,174,4),
        80=>(vk::Format::BC4_UNORM_BLOCK,8,175,1),
        81=>(vk::Format::BC4_SNORM_BLOCK,8,176,1),
        83=>(vk::Format::BC5_UNORM_BLOCK,16,177,2),
        84=>(vk::Format::BC5_SNORM_BLOCK,16,178,2),
        95=>(vk::Format::BC6H_UFLOAT_BLOCK,16,179,3),
        96=>(vk::Format::BC6H_SFLOAT_BLOCK,16,180,3),
        98=>(vk::Format::BC7_UNORM_BLOCK,16,181,4),
        99=>(vk::Format::BC7_SRGB_BLOCK,16,182,4),
        _=>return None,
    };
    Some(FormatInfo{typed:Typed{dxgi,vk,bytes},gfx,components,xg:false,general:false,float_clear:false,xg_storage:false})
}
pub(crate) fn block_width(format:vk::Format)->u32{
    if matches!(format,vk::Format::BC1_RGBA_UNORM_BLOCK|vk::Format::BC1_RGBA_SRGB_BLOCK|vk::Format::BC2_UNORM_BLOCK|vk::Format::BC2_SRGB_BLOCK|vk::Format::BC3_UNORM_BLOCK|vk::Format::BC3_SRGB_BLOCK|vk::Format::BC4_UNORM_BLOCK|vk::Format::BC4_SNORM_BLOCK|vk::Format::BC5_UNORM_BLOCK|vk::Format::BC5_SNORM_BLOCK|vk::Format::BC6H_UFLOAT_BLOCK|vk::Format::BC6H_SFLOAT_BLOCK|vk::Format::BC7_UNORM_BLOCK|vk::Format::BC7_SRGB_BLOCK){4}else{1}
}
pub(crate) fn info(dxgi:u32)->Option<FormatInfo>{ALL_FORMATS.binary_search_by_key(&dxgi,|f|f.typed.dxgi).ok().map(|i|ALL_FORMATS[i]).or_else(||block_info(dxgi))}
pub(crate) fn xg_format(dxgi:u32)->Option<Typed>{info(dxgi).filter(|f|f.xg).map(|f|f.typed)}
pub(crate) fn xg_storage(dxgi:u32)->bool{info(dxgi).is_some_and(|f|f.xg&&f.xg_storage)}
pub(crate) fn by_dxgi(dxgi:u32)->Option<Typed>{FORMATS.binary_search_by_key(&dxgi,|f|f.dxgi).ok().map(|i|FORMATS[i])}
pub(crate) fn by_vk(format:vk::Format)->Option<Typed>{FORMATS.iter().copied().find(|f|f.vk==format)}
// Native alpha-only linear textures use the actual maintenance5 format;
// this does not enable alpha in the legacy tiled format whitelist.
pub(crate) fn line_format(dxgi:u32)->Option<Typed>{
    if dxgi==65{info(dxgi).map(|f|f.typed)}else{by_dxgi(dxgi)}
}
/// Native typed colors whose Vulkan clear union uses float32 components.
pub(crate) fn float_color(dxgi:u32)->bool{
    info(dxgi).is_some_and(|f|f.float_clear)
}
/// Integer attachment type and component width. Only registered typed
/// formats, never typeless, depth or packed floating-point formats.
pub(crate) fn integer_color(dxgi:u32)->Option<(bool,u32)>{
    let f=info(dxgi)?;
    let signed=match dxgi{
        3|12|17|30|36|42|50|57|62=>false,
        4|14|18|32|38|43|52|59|64=>true,
        _=>return None,
    };
    Some((signed,f.typed.bytes*8/f.components))
}
pub(crate) fn integer_clear(dxgi:u32,rgba:[f32;4])->Option<vk::ClearColorValue>{
    let (signed,bits)=integer_color(dxgi)?;
    let (lo,hi)=if signed{(-(1i64<<(bits-1)),(1i64<<(bits-1))-1)}else{(0,(1i64<<bits)-1)};
    if !rgba.iter().all(|v|v.is_finite()&&v.fract()==0.0&&f64::from(*v)>=lo as f64&&f64::from(*v)<=hi as f64){return None;}
    Some(if signed{vk::ClearColorValue{int32:rgba.map(|v|v as i32)}}else{vk::ClearColorValue{uint32:rgba.map(|v|v as u32)}})
}
/// Semantic usage for native-owned typed 2D images. Actual format support,
/// dimensions and memory limits remain physical Vulkan queries.
pub(crate) fn native_plane_usage(dxgi:u32, flags:u32, width:u32, height:u32)
    -> Option<(vk::ImageUsageFlags,vk::FormatFeatureFlags)> {
    // Native-only packed format: do not admit an unverified XG swizzle.
    let f=info(dxgi).filter(|f|f.general)?.typed;
    if width==0||height==0||flags&!13!=0||flags==8||(dxgi==67&&flags!=0){return None;}
    if flags&4!=0&&matches!(f.vk,vk::Format::R8G8B8A8_SRGB|vk::Format::B8G8R8A8_SRGB){return None;}
    if flags&1!=0&&!float_color(dxgi)&&integer_color(dxgi).is_none(){return None;}
    let mut usage=vk::ImageUsageFlags::TRANSFER_SRC|vk::ImageUsageFlags::TRANSFER_DST;
    let mut features=vk::FormatFeatureFlags::TRANSFER_SRC|vk::FormatFeatureFlags::TRANSFER_DST;
    if flags&8==0{usage|=vk::ImageUsageFlags::SAMPLED;features|=vk::FormatFeatureFlags::SAMPLED_IMAGE;}
    if flags&4!=0{usage|=vk::ImageUsageFlags::STORAGE;features|=vk::FormatFeatureFlags::STORAGE_IMAGE;}
    if flags&1!=0{usage|=vk::ImageUsageFlags::COLOR_ATTACHMENT;features|=vk::FormatFeatureFlags::COLOR_ATTACHMENT;}
    Some((usage,features))
}
/// Match the sampled scalar of a native typed image independently of
/// its render-target clear representation. Packed floating point RGB9E5
/// can be sampled but has no supported clear or storage representation.
pub(crate) fn graphics_sampled_class(format:vk::Format)->Option<u32>{
    if block_width(format)==4{return Some(1);}
    let f=ALL_FORMATS.iter().find(|f|f.typed.vk==format)?;
    if let Some((signed,_))=integer_color(f.typed.dxgi){return Some(if signed{2}else{3});}
    if f.float_clear||matches!(f.typed.dxgi,65|67){Some(1)}else{None}
}
/// Match an explicit SPIR-V Image Format and sampled scalar class to
/// the exact registered Vulkan image format. No typeless aliases, swizzled
/// packed storage, or formatless access. Enumerants: Khronos SPIR-V registry.
pub(crate) fn graphics_storage_format(format:u32,scalar:u32)->Option<vk::Format>{
    let (dxgi,class)=match format{
        1=>(2,1),2=>(10,1),3=>(41,1),4=>(28,1),5=>(31,1),
        6=>(16,1),7=>(34,1),9=>(54,1),10=>(11,1),12=>(35,1),
        13=>(49,1),14=>(56,1),15=>(61,1),16=>(13,1),17=>(37,1),
        18=>(51,1),19=>(58,1),20=>(63,1),
        21=>(4,2),22=>(14,2),23=>(32,2),24=>(43,2),25=>(18,2),
        26=>(38,2),27=>(52,2),28=>(59,2),29=>(64,2),
        30=>(3,3),31=>(12,3),32=>(30,3),33=>(42,3),35=>(17,3),
        36=>(36,3),37=>(50,3),38=>(57,3),39=>(62,3),
        _=>return None,
    };
    if scalar!=class{return None;}
    let f=info(dxgi)?.typed;
    native_plane_usage(dxgi,4,1,1)?;
    Some(f.vk)
}
impl Typed {
    pub(crate) fn small_native(self,width:u32,height:u32)->bool {
        width>0&&height>0&&width<=16384&&height<=16384&&
        u64::from(width)*u64::from(height)*u64::from(self.bytes)<=65536
    }
    pub(crate) fn single_volume_tile(self,width:u32,height:u32,depth:u32)->bool {
        let (w,h,d)=match self.bytes{1=>(16,16,16),2=>(8,16,16),4=>(8,16,8),8=>(8,8,8),16=>(4,8,8),_=>return false};
        width>0&&height>0&&depth>0&&width<=w&&height<=h&&depth<=d
    }
    pub(crate) fn single_tile(self,width:u32,height:u32)->bool {
        let (w,h)=match self.bytes{1=>(64,64),2=>(64,32),4=>(32,32),8=>(32,16),16=>(16,16),_=>return false};
        width>0&&height>0&&width<=w&&height<=h
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn general_native_plane_usage_matrix(){
        for f in FORMATS {
            // Different sizes, including odd extents and planes larger than
            // the former 64 KiB restriction. Hardware bounds are separate.
            for (w,h) in [(1,1),(17,31),(257,513),(1920,1080),(4096,4096)]{
                let (u,p)=native_plane_usage(f.dxgi,0,w,h).unwrap();
                assert!(u.contains(vk::ImageUsageFlags::SAMPLED|vk::ImageUsageFlags::TRANSFER_SRC|vk::ImageUsageFlags::TRANSFER_DST));
                assert!(p.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE|vk::FormatFeatureFlags::TRANSFER_SRC|vk::FormatFeatureFlags::TRANSFER_DST));
                assert!(!u.intersects(vk::ImageUsageFlags::STORAGE|vk::ImageUsageFlags::COLOR_ATTACHMENT));
                let storage=native_plane_usage(f.dxgi,4,w,h);
                if matches!(f.dxgi,29|67){assert!(storage.is_none());}else{
                    let (u,p)=storage.unwrap();
                    assert!(u.contains(vk::ImageUsageFlags::SAMPLED|vk::ImageUsageFlags::STORAGE));
                    assert!(p.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE|vk::FormatFeatureFlags::STORAGE_IMAGE));
                }
                for flags in [1,5,9,13]{
                    let got=native_plane_usage(f.dxgi,flags,w,h);
                    let legal=(float_color(f.dxgi)||integer_color(f.dxgi).is_some())&&!(f.dxgi==29&&flags&4!=0);
                    assert_eq!(got.is_some(),legal);
                    if let Some((u,p))=got{
                        assert!(u.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT));
                        assert!(p.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT));
                        assert_eq!(u.contains(vk::ImageUsageFlags::SAMPLED),flags&8==0);
                        assert_eq!(u.contains(vk::ImageUsageFlags::STORAGE),flags&4!=0);
                    }
                }
                for flags in [2,8,0x00300004,0x80000000]{
                    assert!(native_plane_usage(f.dxgi,flags,w,h).is_none());
                }
            }
        }
        assert!(native_plane_usage(42,4,0,1).is_none());
        assert!(native_plane_usage(42,4,1,0).is_none());
        assert!(native_plane_usage(27,0,1,1).is_none());
        assert!(native_plane_usage(55,0,1,1).is_none());
    }
    #[test] fn packed_native_color_usage_preserves_format_and_permissions(){
        for (dxgi,format) in [(24,vk::Format::A2B10G10R10_UNORM_PACK32),(26,vk::Format::B10G11R11_UFLOAT_PACK32)]{
            let info=info(dxgi).unwrap();
            assert_eq!(info.typed.vk,format);assert_eq!(info.typed.bytes,4);
            assert!(by_dxgi(dxgi).is_none()); // XG execution stays unqualified.
            for flags in [0,1,4,5,9,13]{
                let (usage,features)=native_plane_usage(dxgi,flags,2560,1440).unwrap();
                assert_eq!(usage.contains(vk::ImageUsageFlags::STORAGE),flags&4!=0);
                assert_eq!(features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT),flags&1!=0);
            }
            assert!(native_plane_usage(dxgi,0x00c00005,2560,1440).is_none());
        }
    }
    #[test] fn native_bgra_usage_preserves_format_and_permissions(){
        for (dxgi,format) in [(87,vk::Format::B8G8R8A8_UNORM),(91,vk::Format::B8G8R8A8_SRGB)]{
            let info=info(dxgi).unwrap();
            assert!(info.general);
            assert_eq!(info.typed.vk,format);
            assert_eq!(info.typed.bytes,4);
            // Do not admit console tiling or reinterpret a storage shader's
            // declared RGBA8 format as BGRA8.
            assert!(by_dxgi(dxgi).is_none());
            assert_eq!(graphics_sampled_class(format),Some(1));
            for (w,h) in [(17,9),(994,624),(2560,1440)]{
                for flags in [0,1,4,5,9,13]{
                    let got=native_plane_usage(dxgi,flags,w,h);
                    if dxgi==91&&flags&4!=0{assert!(got.is_none());continue;}
                    let (u,f)=got.unwrap();
                    assert_eq!(u.contains(vk::ImageUsageFlags::STORAGE),flags&4!=0);
                    assert_eq!(u.contains(vk::ImageUsageFlags::SAMPLED),flags&8==0);
                    assert_eq!(f.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT),flags&1!=0);
                }
                assert!(native_plane_usage(dxgi,0x00c00005,w,h).is_none());
            }
        }
        assert_eq!(graphics_storage_format(4,1),Some(vk::Format::R8G8B8A8_UNORM));
    }
    #[test] fn graphics_sampled_scalar_matches_typed_image(){
        assert_eq!(graphics_sampled_class(vk::Format::R32G32_UINT),Some(3));
        assert_eq!(graphics_sampled_class(vk::Format::R32G32_SINT),Some(2));
        assert_eq!(graphics_sampled_class(vk::Format::R32G32_SFLOAT),Some(1));
        assert_eq!(graphics_sampled_class(vk::Format::E5B9G9R9_UFLOAT_PACK32),Some(1));
        assert_eq!(graphics_sampled_class(vk::Format::D32_SFLOAT),None);
    }
    #[test] fn graphics_storage_format_matches_registry_and_scalar(){
        assert_eq!(graphics_storage_format(35,3),Some(vk::Format::R32G32_UINT));
        assert_eq!(graphics_storage_format(6,1),Some(vk::Format::R32G32_SFLOAT));
        assert_eq!(graphics_storage_format(25,2),Some(vk::Format::R32G32_SINT));
        for format in 1..=39{
            let classes=(1..=3).filter(|&class|graphics_storage_format(format,class).is_some()).count();
            assert_eq!(classes,usize::from(!matches!(format,8|11|34)));
        }
        for scalar in 0..=4{assert!(graphics_storage_format(0,scalar).is_none());}
        assert!(graphics_storage_format(35,1).is_none());
        assert!(graphics_storage_format(4,3).is_none());
    }
    #[test] fn integer_clear_exact_union_and_bounds(){
        for f in ALL_FORMATS{
            let dxgi=f.typed.dxgi;
            if let Some((signed,bits))=integer_color(dxgi){
                let val=if signed{-7.0}else{7.0};
                let c=integer_clear(dxgi,[val;4]).unwrap();
                unsafe{if signed{assert_eq!(c.int32,[-7;4]);}else{assert_eq!(c.uint32,[7;4]);}}
                let bound=if signed{(1u64<<(bits-1)) as f32}else{(1u64<<bits) as f32};
                for invalid in [bound,0.5,f32::NAN,f32::INFINITY]{
                    assert!(integer_clear(dxgi,[invalid;4]).is_none());
                }
                if !signed{assert!(integer_clear(dxgi,[-1.0;4]).is_none());}
            }
        }
        assert!(integer_clear(28,[0.0;4]).is_none());
        assert!(integer_clear(67,[0.0;4]).is_none());
    }
    #[test] fn retail_typed_registry_exact_and_unique(){
        let mut d=std::collections::BTreeSet::new();let mut v=std::collections::BTreeSet::new();
        for f in FORMATS{assert!(d.insert(f.dxgi));assert!(v.insert(f.vk.as_raw()));
            assert_eq!(by_dxgi(f.dxgi).unwrap().vk,f.vk);assert_eq!(by_vk(f.vk).unwrap().dxgi,f.dxgi);
            assert!(f.single_tile(1,1));assert!(!f.single_tile(65,1));}
        assert_eq!(by_dxgi(30).unwrap().vk,vk::Format::R8G8B8A8_UINT);
        assert_eq!(by_dxgi(29).unwrap().vk,vk::Format::R8G8B8A8_SRGB);
        assert_eq!(by_dxgi(67).unwrap().vk,vk::Format::E5B9G9R9_UFLOAT_PACK32);
        assert_eq!(by_dxgi(67).unwrap().bytes,4);
        assert!(by_dxgi(27).is_none());assert!(by_dxgi(55).is_none());
    }
}
