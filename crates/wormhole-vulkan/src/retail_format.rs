// SPDX-License-Identifier: GPL-3.0-only
//! Typed color formats for bounded single-mip, single-layer no-metadata textures.
//! No typeless aliases, depth, compressed, multisample or render-target admission.
use ash::vk;
#[derive(Clone,Copy,Debug)]
pub(crate) struct Typed { pub dxgi:u32, pub vk:vk::Format, pub bytes:u32 }
pub(crate) const FORMATS:[Typed;37]=[
    Typed{dxgi:2,vk:vk::Format::R32G32B32A32_SFLOAT,bytes:16},
    Typed{dxgi:3,vk:vk::Format::R32G32B32A32_UINT,bytes:16},
    Typed{dxgi:4,vk:vk::Format::R32G32B32A32_SINT,bytes:16},
    Typed{dxgi:10,vk:vk::Format::R16G16B16A16_SFLOAT,bytes:8},
    Typed{dxgi:11,vk:vk::Format::R16G16B16A16_UNORM,bytes:8},
    Typed{dxgi:12,vk:vk::Format::R16G16B16A16_UINT,bytes:8},
    Typed{dxgi:13,vk:vk::Format::R16G16B16A16_SNORM,bytes:8},
    Typed{dxgi:14,vk:vk::Format::R16G16B16A16_SINT,bytes:8},
    Typed{dxgi:16,vk:vk::Format::R32G32_SFLOAT,bytes:8},
    Typed{dxgi:17,vk:vk::Format::R32G32_UINT,bytes:8},
    Typed{dxgi:18,vk:vk::Format::R32G32_SINT,bytes:8},
    Typed{dxgi:28,vk:vk::Format::R8G8B8A8_UNORM,bytes:4},
    Typed{dxgi:29,vk:vk::Format::R8G8B8A8_SRGB,bytes:4},
    Typed{dxgi:30,vk:vk::Format::R8G8B8A8_UINT,bytes:4},
    Typed{dxgi:31,vk:vk::Format::R8G8B8A8_SNORM,bytes:4},
    Typed{dxgi:32,vk:vk::Format::R8G8B8A8_SINT,bytes:4},
    Typed{dxgi:34,vk:vk::Format::R16G16_SFLOAT,bytes:4},
    Typed{dxgi:35,vk:vk::Format::R16G16_UNORM,bytes:4},
    Typed{dxgi:36,vk:vk::Format::R16G16_UINT,bytes:4},
    Typed{dxgi:37,vk:vk::Format::R16G16_SNORM,bytes:4},
    Typed{dxgi:38,vk:vk::Format::R16G16_SINT,bytes:4},
    Typed{dxgi:41,vk:vk::Format::R32_SFLOAT,bytes:4},
    Typed{dxgi:42,vk:vk::Format::R32_UINT,bytes:4},
    Typed{dxgi:43,vk:vk::Format::R32_SINT,bytes:4},
    Typed{dxgi:49,vk:vk::Format::R8G8_UNORM,bytes:2},
    Typed{dxgi:50,vk:vk::Format::R8G8_UINT,bytes:2},
    Typed{dxgi:51,vk:vk::Format::R8G8_SNORM,bytes:2},
    Typed{dxgi:52,vk:vk::Format::R8G8_SINT,bytes:2},
    Typed{dxgi:54,vk:vk::Format::R16_SFLOAT,bytes:2},
    Typed{dxgi:56,vk:vk::Format::R16_UNORM,bytes:2},
    Typed{dxgi:57,vk:vk::Format::R16_UINT,bytes:2},
    Typed{dxgi:58,vk:vk::Format::R16_SNORM,bytes:2},
    Typed{dxgi:59,vk:vk::Format::R16_SINT,bytes:2},
    Typed{dxgi:61,vk:vk::Format::R8_UNORM,bytes:1},
    Typed{dxgi:62,vk:vk::Format::R8_UINT,bytes:1},
    Typed{dxgi:63,vk:vk::Format::R8_SNORM,bytes:1},
    Typed{dxgi:64,vk:vk::Format::R8_SINT,bytes:1},
];
pub(crate) fn by_dxgi(dxgi:u32)->Option<Typed>{FORMATS.iter().copied().find(|f|f.dxgi==dxgi)}
pub(crate) fn by_vk(format:vk::Format)->Option<Typed>{FORMATS.iter().copied().find(|f|f.vk==format)}
/// General native-owned, single-layer, single-mip sampled/storage plane.
/// The guest ABI owns layout and flag normalization; the backend owns the
/// actual format feature and extent checks. No dimensions from title traces
/// or per-format allocation thresholds are needed for this contract.
/// Explicit Xbox tiled backing, render-target clears, depth and MSAA are
/// separate operation/ownership contracts, not implicitly enabled here.
pub(crate) fn native_plane_usage(dxgi:u32, flags:u32, width:u32, height:u32)
    -> Option<(vk::ImageUsageFlags,vk::FormatFeatureFlags)> {
    let f=by_dxgi(dxgi)?;
    if width==0||height==0||!matches!(flags,0|4){return None;}
    if flags==4&&f.vk==vk::Format::R8G8B8A8_SRGB{return None;}
    let mut usage=vk::ImageUsageFlags::TRANSFER_SRC|vk::ImageUsageFlags::TRANSFER_DST|vk::ImageUsageFlags::SAMPLED;
    let mut features=vk::FormatFeatureFlags::TRANSFER_SRC|vk::FormatFeatureFlags::TRANSFER_DST|vk::FormatFeatureFlags::SAMPLED_IMAGE;
    if flags==4{usage|=vk::ImageUsageFlags::STORAGE;features|=vk::FormatFeatureFlags::STORAGE_IMAGE;}
    Some((usage,features))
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
                if f.dxgi==29{assert!(storage.is_none());}else{
                    let (u,p)=storage.unwrap();
                    assert!(u.contains(vk::ImageUsageFlags::SAMPLED|vk::ImageUsageFlags::STORAGE));
                    assert!(p.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE|vk::FormatFeatureFlags::STORAGE_IMAGE));
                }
                for flags in [1,2,8,0x00300004,0x80000000]{
                    assert!(native_plane_usage(f.dxgi,flags,w,h).is_none());
                }
            }
        }
        assert!(native_plane_usage(42,4,0,1).is_none());
        assert!(native_plane_usage(42,4,1,0).is_none());
        assert!(native_plane_usage(27,0,1,1).is_none());
        assert!(native_plane_usage(55,0,1,1).is_none());
    }
    #[test] fn retail_typed_registry_exact_and_unique(){
        let mut d=std::collections::BTreeSet::new();let mut v=std::collections::BTreeSet::new();
        for f in FORMATS{assert!(d.insert(f.dxgi));assert!(v.insert(f.vk.as_raw()));
            assert_eq!(by_dxgi(f.dxgi).unwrap().vk,f.vk);assert_eq!(by_vk(f.vk).unwrap().dxgi,f.dxgi);
            assert!(f.single_tile(1,1));assert!(!f.single_tile(65,1));}
        assert_eq!(by_dxgi(30).unwrap().vk,vk::Format::R8G8B8A8_UINT);
        assert_eq!(by_dxgi(29).unwrap().vk,vk::Format::R8G8B8A8_SRGB);
        assert!(by_dxgi(27).is_none());assert!(by_dxgi(55).is_none());
    }
}
