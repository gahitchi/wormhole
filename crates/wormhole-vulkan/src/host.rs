// SPDX-License-Identifier: GPL-3.0-only
//! V01 standalone foundation smoke, not an Xbox device or renderer.
use crate::{gpu,recycle_gpu};
use ash::{vk, Device, Entry, Instance};
use std::path::Path;
use wormhole_vulkan::{runtime::{self,Backend,Reference},shader};
use std::error::Error;
use std::ffi::{c_void, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const TIMEOUT_NS: u64 = 5_000_000_000;

unsafe extern "system" fn validation_callback(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _kind: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    user: *mut c_void,
) -> vk::Bool32 {
    if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        if let Some(errors) = unsafe { user.cast::<AtomicUsize>().as_ref() } {
            errors.fetch_add(1, Ordering::Relaxed);
        }
    }
    if let Some(data) = unsafe { data.as_ref() } {
        if !data.p_message.is_null() {
            let msg = unsafe { CStr::from_ptr(data.p_message) };
            eprintln!("Vulkan validation {severity:?}: {}", msg.to_string_lossy());
        }
    }
    vk::FALSE
}

struct InstanceGuard {
    instance: Instance,
    debug: ash::ext::debug_utils::Instance,
    messenger: Option<vk::DebugUtilsMessengerEXT>,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            if let Some(messenger) = self.messenger {
                self.debug.destroy_debug_utils_messenger(messenger, None);
            }
            self.instance.destroy_instance(None);
        }
    }
}

struct DeviceGuard {
    device: Device,
    semaphore: Option<vk::Semaphore>,
    cache: Option<vk::PipelineCache>,
    disk_cache:Option<crate::pipeline_cache::DiskCache>,
}

impl Drop for DeviceGuard {
    fn drop(&mut self) {
        unsafe {
            // Complete any submitted work before destroying its synchronization objects.
            let idle=self.device.device_wait_idle().is_ok();
            if let Some(cache)=self.cache {
                if idle{
                    if let Some(disk)=&self.disk_cache{
                        match self.device.get_pipeline_cache_data(cache){
                            Ok(bytes)=>disk.save(&bytes),
                            Err(e)=>eprintln!("CORE PIPELINE_CACHE_READBACK {e:?}"),
                        }
                    }
                }
                self.device.destroy_pipeline_cache(cache,None);
            }
            if let Some(semaphore) = self.semaphore {
                self.device.destroy_semaphore(semaphore, None);
            }
            self.device.destroy_device(None);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RequiredFeatures {
    api_version: u32,
    timeline: bool,
    synchronization2: bool,
    dynamic_rendering: bool,
}

impl RequiredFeatures {
    fn supported(self) -> bool {
        self.api_version >= vk::API_VERSION_1_3
            && self.timeline
            && self.synchronization2
            && self.dynamic_rendering
    }
}

// Vulkan vendor/device IDs, not a physical PCI bus address.
fn parse_device_id(raw: &str) -> Result<(u32,u32)> {
    let (vendor,device)=raw.split_once(':').ok_or("expected vendor:device")?;
    fn hex(s:&str)->Result<u32>{
        if s.len()!=4 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("device ID fields must contain exactly four hex digits".into());
        }
        Ok(u32::from_str_radix(s,16)?)
    }
    Ok((hex(vendor)?,hex(device)?))
}

#[derive(Clone, Copy, Default)]
struct Requirements { mesh:bool, graphics:bool, bc:bool, images:bool, translated:bool, bda:bool }
impl Requirements {
    fn for_plan(plan:Option<&runtime::Plan>, translated:Option<(&Path,u32,bool,u8)>)->Self{
    let needs_mesh=plan.is_some_and(|p|p.commands().iter().any(|c|matches!(c,runtime::Command::ImageMeshDraw{..})));
    let needs_graphics_translation=plan.is_some_and(|p|p.commands().iter().any(|c|matches!(c,runtime::Command::ImageTranslatedDraw{..}|runtime::Command::ImageVertexDraw{..}|runtime::Command::ImageBindlessDraw{..})));
    let needs_bc=plan.is_some_and(|p|p.images().values().any(|d|d.format.compressed()));
    let needs_images=translated.is_some_and(|(_,_,_,kind)|kind!=0) || plan.is_some_and(|p|p.commands().iter().any(|c|matches!(c,runtime::Command::ImageBindlessDraw{..})));
    let needs_translated=translated.is_some() || plan.is_some_and(|p|p.commands().iter().any(|c|matches!(c,runtime::Command::Translated{..})));
    let needs_bda=needs_translated || plan.is_some_and(|p|p.commands().iter().any(|c|matches!(c,runtime::Command::AddressAdd{..})));
        Self{mesh:needs_mesh,graphics:needs_graphics_translation,bc:needs_bc,images:needs_images,translated:needs_translated,bda:needs_bda}
    }
    fn from_mask(mask:u32)->Result<Self>{
        if mask & !63 != 0 {return Err("unknown feature bit".into());}
        Ok(Self{mesh:mask&1!=0,graphics:mask&2!=0,bc:mask&4!=0,images:mask&8!=0,translated:mask&16!=0,bda:mask&48!=0})
    }
    fn mask(self)->u32{u32::from(self.mesh)|u32::from(self.graphics)<<1|u32::from(self.bc)<<2|u32::from(self.images)<<3|u32::from(self.translated)<<4|u32::from(self.bda)<<5}
}
// Capacity is opt-in. The original qualification profile must not drift.
// Bounds preserve the existing 32-bit inline-root aperture and reserve
// physical space for staging/images outside the contiguous buffer arena.
fn validate_mvp_capacity(get:&impl Fn(&str)->Option<String>,cpu:bool)->Result<bool>{
    let capacity=get("WORMHOLE_NATIVE_MVP_CAPACITY");
    let keys=["WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB","WORMHOLE_NATIVE_GPU_ARENA_MIB",
              "WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB","WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB"];
    if capacity.is_none(){
        if get(keys[0]).as_deref()!=Some("128")||get(keys[1]).as_deref()!=Some("32")||
           get(keys[2]).is_some()||get(keys[3]).is_some(){
            return Err("MVP fixed capacity profile mismatch".into());
        }
        return Ok(false);
    }
    if capacity.as_deref()!=Some("1"){return Err("MVP invalid capacity opt-in".into());}
    let number=|key:&str|->Result<u64>{
        let value=get(key).ok_or_else(||format!("MVP missing {key}"))?;
        if value.is_empty()||value.len()>4||!value.bytes().all(|b|b.is_ascii_digit())||
           (value.len()>1&&value.starts_with('0')){return Err(format!("MVP invalid {key}").into());}
        Ok(value.parse::<u64>()?)
    };
    let logical=number(keys[0])?;
    let arena=number(keys[1])?;
    let physical=number(keys[2])?;
    if !(128..=8192).contains(&logical)||!(32..=4095).contains(&arena)||
       physical>logical||arena+64>physical{
        return Err("MVP invalid logical/physical/arena capacity relationship".into());
    }
    if cpu{
        if get(keys[3]).is_some(){return Err("MVP software capacity must not demand live-budget extension".into());}
    }else if !(64..=1024).contains(&number(keys[3])?){
        return Err("MVP hardware capacity requires 64..1024 MiB live reserve".into());
    }
    Ok(true)
}
// The consolidated synthetic profile is explicit and fail-closed.
// Production title features are negotiated separately; do not infer them.
fn validate_mvp_profile(mask:u32,get:impl Fn(&str)->Option<String>)->Result<bool>{
    let Some(profile)=get("WORMHOLE_NATIVE_MVP") else{return Ok(false);};
    // The historical MVP has graphics + translated compute (18).
    // An explicitly opted-in private bindless recording observation also
    // negotiates the input-assembly/BDA bit (32). Never broaden the normal
    // MVP contract or imply that recording qualifies retail draw execution.
    let recording=get("WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING");
    let input=get("WORMHOLE_NATIVE_INPUT_ASSEMBLY");
    let capture=get("WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR");
    let capture_profile=recording.as_deref()==Some("1")&&input.as_deref()==Some("1")&&
        capture.as_deref().is_some_and(|p|std::path::Path::new(p).is_absolute());
    if profile!="1"||!(mask==18&&recording.is_none()&&input.as_deref()!=Some("1")||
        mask==50&&capture_profile){
        return Err(format!("invalid consolidated MVP feature mask {mask} (private recording requires explicit input assembly and capture directory)").into());
    }
    for (name,value) in [
        ("WORMHOLE_NATIVE_GRAPHICS","1"),("WORMHOLE_NATIVE_COMPUTE","1"),
        ("WORMHOLE_NATIVE_PRESENT","1"),("WORMHOLE_NATIVE_INLINE_ROOTS","1"),
        ("WORMHOLE_NATIVE_DESCRIPTOR_HEAPS","1"),("WORMHOLE_NATIVE_BUFFER_TABLES","1"),
        ("WORMHOLE_NATIVE_TEXTURE_HEAPS","1"),
    ]{
        if get(name).as_deref()!=Some(value){return Err(format!("MVP missing or invalid {name}").into());}
    }
    let xmem=match get("WORMHOLE_NATIVE_MVP_XMEM").as_deref(){None=>false,Some("1")=>true,_=>return Err("MVP invalid XMem profile".into())};
    for name in ["WORMHOLE_NATIVE_XMEM_ACCESS","WORMHOLE_NATIVE_XMEM_WRITEBACK"]{
        let value=get(name);
        if (xmem&&value.as_deref()!=Some("1"))||(!xmem&&value.is_some()){return Err(format!("MVP invalid {name}").into());}
    }
    for name in ["WORMHOLE_NATIVE_SPARSE_BUFFERS","WORMHOLE_NATIVE_SPARSE_IMAGES","WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS","WORMHOLE_NATIVE_SPARSE_IMAGE_CONTROL","WORMHOLE_NATIVE_XBOX_SPARSE",
        "WORMHOLE_NATIVE_RESIDENCY","WORMHOLE_NATIVE_ASYNC_COPY","WORMHOLE_NATIVE_ASYNC_COMPUTE","WORMHOLE_NATIVE_ASYNC_ORDERED","WORMHOLE_NATIVE_XDAT_HELPER"]{
        if get(name).is_some(){return Err(format!("MVP incompatible {name}").into());}
    }
    for name in ["WORMHOLE_NATIVE_COMPUTE_JIT_SCRIPT","WORMHOLE_NATIVE_COMPUTE_JIT_SOURCE",
        "WORMHOLE_NATIVE_SHADER_CACHE"]{
        if !get(name).is_some_and(|p|std::path::Path::new(&p).is_absolute()){
            return Err(format!("MVP invalid {name}").into());
        }
    }
    let cpu=get("WORMHOLE_REQUIRE_CPU").as_deref()==Some("1");
    let device=get("WORMHOLE_REQUIRE_DEVICE_ID");
    if cpu==device.is_some()||device.as_deref().is_some_and(|s|parse_device_id(s).is_err()){
        return Err("MVP requires exactly one explicit GPU selector".into());
    }
    if get("WORMHOLE_NATIVE_DYNAMIC_PRESENT").is_some_and(|s|s!="1"){return Err("MVP invalid dynamic presentation flag".into());}
    validate_mvp_capacity(&get,cpu)?;
    Ok(true)
}
#[cfg(test)]
mod mvp_profile_tests{
    use super::*;
    #[test]
    fn exact_profile_and_incompatible_switches(){
        let mut env=std::collections::BTreeMap::from([
            ("WORMHOLE_NATIVE_MVP","1"),("WORMHOLE_NATIVE_GRAPHICS","1"),
            ("WORMHOLE_NATIVE_COMPUTE","1"),("WORMHOLE_NATIVE_PRESENT","1"),
            ("WORMHOLE_NATIVE_INLINE_ROOTS","1"),("WORMHOLE_NATIVE_DESCRIPTOR_HEAPS","1"),
            ("WORMHOLE_NATIVE_BUFFER_TABLES","1"),("WORMHOLE_NATIVE_TEXTURE_HEAPS","1"),
            ("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB","128"),("WORMHOLE_NATIVE_GPU_ARENA_MIB","32"),
            ("WORMHOLE_NATIVE_COMPUTE_JIT_SCRIPT","/local/script"),("WORMHOLE_NATIVE_COMPUTE_JIT_SOURCE","/local/source"),
            ("WORMHOLE_NATIVE_SHADER_CACHE","/local/cache"),("WORMHOLE_REQUIRE_CPU","1"),
        ]);
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).unwrap());
        assert!(validate_mvp_profile(2,|k|env.get(k).map(|v|v.to_string())).is_err());
        assert!(validate_mvp_profile(50,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_INPUT_ASSEMBLY","1");
        assert!(validate_mvp_profile(50,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING","1");
        assert!(validate_mvp_profile(50,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR","relative");
        assert!(validate_mvp_profile(50,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR","/private/captures");
        assert!(validate_mvp_profile(50,|k|env.get(k).map(|v|v.to_string())).unwrap());
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        assert!(validate_mvp_profile(51,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.remove("WORMHOLE_NATIVE_INPUT_ASSEMBLY");
        env.remove("WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING");
        env.remove("WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR");
        env.insert("WORMHOLE_NATIVE_XBOX_SPARSE","1");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.remove("WORMHOLE_NATIVE_XBOX_SPARSE");
        env.insert("WORMHOLE_NATIVE_XMEM_ACCESS","1");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_MVP_XMEM","1");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_XMEM_WRITEBACK","1");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).unwrap());
        env.insert("WORMHOLE_NATIVE_MVP_XMEM","0");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.remove("WORMHOLE_NATIVE_MVP_XMEM");
        env.remove("WORMHOLE_NATIVE_XMEM_ACCESS");
        env.remove("WORMHOLE_NATIVE_XMEM_WRITEBACK");
        env.insert("WORMHOLE_NATIVE_MVP_CAPACITY","1");
        env.insert("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB","256");
        env.insert("WORMHOLE_NATIVE_GPU_ARENA_MIB","96");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB","192");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).unwrap());
        env.insert("WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB","159");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB","0192");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB","192");
        env.remove("WORMHOLE_NATIVE_MVP_CAPACITY");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_MVP_CAPACITY","1");
        env.insert("WORMHOLE_REQUIRE_DEVICE_ID","10de:28e1");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.remove("WORMHOLE_REQUIRE_CPU");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        env.insert("WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB","512");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).unwrap());
        env.remove("WORMHOLE_NATIVE_PRESENT");
        assert!(validate_mvp_profile(18,|k|env.get(k).map(|v|v.to_string())).is_err());
        assert!(!validate_mvp_profile(0,|_|None).unwrap());
    }
}
// The KHR and EXT entry points have identical sample semantics but
// distinct extension enablement and dispatch names.
enum CalibrationLoader {
    Khr(ash::khr::calibrated_timestamps::Device),
    Ext(ash::ext::calibrated_timestamps::Device),
}
impl CalibrationLoader {
    fn sample(&self,domain:vk::TimeDomainKHR)->Result<(Vec<u64>,u64)>{
        let info=[vk::CalibratedTimestampInfoKHR::default().time_domain(vk::TimeDomainKHR::DEVICE),
                  vk::CalibratedTimestampInfoKHR::default().time_domain(domain)];
        Ok(unsafe{match self{
            Self::Khr(loader)=>loader.get_calibrated_timestamps(&info)?,
            Self::Ext(loader)=>loader.get_calibrated_timestamps(&info)?,
        }})
    }
}
fn calibration_domain(domains:&[vk::TimeDomainKHR])->Option<vk::TimeDomainKHR>{
    if !domains.contains(&vk::TimeDomainKHR::DEVICE){return None;}
    [vk::TimeDomainKHR::CLOCK_MONOTONIC, vk::TimeDomainKHR::CLOCK_MONOTONIC_RAW]
        .into_iter().find(|domain|domains.contains(domain))
}

/// Field order is intentional: destroy device, instance, then loader/callback data.
pub(crate) struct Context {
    buffers:Option<crate::persistent::Store>,
    calibration:Option<(CalibrationLoader,vk::TimeDomainKHR,u32)>,
    device_guard:DeviceGuard,
    guard:InstanceGuard,
    _entry:Entry,
    errors:Box<AtomicUsize>,
    physical:vk::PhysicalDevice,
    family:u32,
    queue:vk::Queue,
    semaphore:vk::Semaphore,
    requirements:Requirements,
    require_cpu:bool,
    failed:bool,
}
impl Context {
    fn new(requirements:Requirements,persistent_cache:bool)->Result<Self>{
        Self::new_profile(requirements,persistent_cache,false)
    }
    fn new_profile(requirements:Requirements,persistent_cache:bool,raytrace:bool)->Result<Self>{
        Self::new_profile_retail(requirements,persistent_cache,raytrace,false)
    }
    fn new_profile_retail(requirements:Requirements,persistent_cache:bool,raytrace:bool,retail_raster:bool)->Result<Self>{
        if raytrace&&(!persistent_cache||!requirements.bda){return Err("native AS requires persistent BDA profile".into());}
        let Requirements{mesh:needs_mesh,graphics:needs_graphics_translation,bc:needs_bc,images:needs_images,translated:needs_translated,bda:needs_bda}=requirements;
    let errors = Box::new(AtomicUsize::new(0));
    // The callback's user pointer remains valid until after instance destruction.
    let entry = unsafe { Entry::load()? };
    let version = unsafe { entry.try_enumerate_instance_version()? }
        .unwrap_or(vk::API_VERSION_1_0);
    if version < vk::API_VERSION_1_3 {
        return Err("Vulkan loader does not support 1.3".into());
    }
    let layer = c"VK_LAYER_KHRONOS_validation";
    let layers = unsafe { entry.enumerate_instance_layer_properties()? };
    let validation=layers.iter().find(|p| unsafe { CStr::from_ptr(p.layer_name.as_ptr()) } == layer)
        .ok_or("Khronos validation layer is required, not optional")?;
    println!("validation_layer spec={}.{}.{} implementation={}",vk::api_version_major(validation.spec_version),
        vk::api_version_minor(validation.spec_version),vk::api_version_patch(validation.spec_version),validation.implementation_version);
    let layer_names = [layer.as_ptr()];
    let present=persistent_cache&&std::env::var("WORMHOLE_NATIVE_PRESENT").as_deref()==Ok("1");
    let sparse=persistent_cache&&std::env::var("WORMHOLE_NATIVE_SPARSE_BUFFERS").as_deref()==Ok("1");
    let sparse_images=persistent_cache&&std::env::var("WORMHOLE_NATIVE_SPARSE_IMAGES").as_deref()==Ok("1");
    let mut extensions=vec![ash::ext::debug_utils::NAME.as_ptr()];
    if present{extensions.extend([ash::khr::surface::NAME.as_ptr(),ash::khr::xlib_surface::NAME.as_ptr()]);}
    let app = vk::ApplicationInfo::default()
        .application_name(c"Wormhole V01")
        .api_version(vk::API_VERSION_1_3);
    let mut debug_info = vk::DebugUtilsMessengerCreateInfoEXT::default()
        .message_severity(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
            | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING)
        .message_type(vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
            | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
            | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE)
        .pfn_user_callback(Some(validation_callback))
        .user_data(std::ptr::from_ref(errors.as_ref()).cast_mut().cast());
    let info = vk::InstanceCreateInfo::default()
        .application_info(&app)
        .enabled_layer_names(&layer_names)
        .enabled_extension_names(&extensions)
        .push_next(&mut debug_info);
    let instance = unsafe { entry.create_instance(&info, None)? };
    let debug = ash::ext::debug_utils::Instance::new(&entry, &instance);
    let mut guard = InstanceGuard { instance, debug, messenger: None };
    guard.messenger = Some(unsafe { guard.debug.create_debug_utils_messenger(&debug_info, None)? });
    let instance = &guard.instance;

    let require_cpu = std::env::var_os("WORMHOLE_REQUIRE_CPU").is_some();
    let required_id=match std::env::var("WORMHOLE_REQUIRE_DEVICE_ID") {
        Ok(value)=>Some(parse_device_id(&value)?),
        Err(std::env::VarError::NotPresent)=>None,
        Err(error)=>return Err(error.into()),
    };
    if require_cpu && required_id.is_some() {
        return Err("CPU-only and explicit hardware selection cannot be combined".into());
    }
    let mut candidates = Vec::new();
    for physical in unsafe { instance.enumerate_physical_devices()? } {
        let props = unsafe { instance.get_physical_device_properties(physical) };
        if props.api_version < vk::API_VERSION_1_3 {
            continue;
        }
        let name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }.to_string_lossy();
        let mut f11 = vk::PhysicalDeviceVulkan11Features::default();
        let mut f12 = vk::PhysicalDeviceVulkan12Features::default();
        let mut f13 = vk::PhysicalDeviceVulkan13Features::default();
        {
            let mut features = vk::PhysicalDeviceFeatures2::default()
                .push_next(&mut f11)
                .push_next(&mut f12)
                .push_next(&mut f13);
            unsafe { instance.get_physical_device_features2(physical, &mut features) };
        }
        let required = RequiredFeatures {
            api_version: props.api_version,
            timeline: f12.timeline_semaphore == vk::TRUE,
            synchronization2: f13.synchronization2 == vk::TRUE,
            dynamic_rendering: f13.dynamic_rendering == vk::TRUE,
        };
        println!("adapter={name} type={:?} vendor={:04x} device={:04x} features={required:?}",
            props.device_type, props.vendor_id, props.device_id);
        let core=unsafe{instance.get_physical_device_features(physical)};
        if sparse||sparse_images{
            let combined=unsafe{instance.get_physical_device_queue_family_properties(physical)}.iter().any(|q|q.queue_count>0&&q.queue_flags.contains(vk::QueueFlags::GRAPHICS|vk::QueueFlags::COMPUTE|vk::QueueFlags::SPARSE_BINDING));
            println!("V02L SPARSE_CAPS vendor={:04x} device={:04x} binding={} residency={} combined_queue={combined}",props.vendor_id,props.device_id,core.sparse_binding==vk::TRUE,core.sparse_residency_buffer==vk::TRUE);
            println!("CORE SPARSE_IMAGE_CAPS image2d={} image3d={} strict={}",
                core.sparse_residency_image2_d==vk::TRUE,core.sparse_residency_image3_d==vk::TRUE,
                props.sparse_properties.residency_non_resident_strict==vk::TRUE);
            if core.sparse_binding!=vk::TRUE||(sparse&&core.sparse_residency_buffer!=vk::TRUE)||
                (sparse_images&&core.sparse_residency_image2_d!=vk::TRUE)||!combined{continue;}
        }
        if needs_mesh{
            let ext=unsafe{instance.enumerate_device_extension_properties(physical)?};
            if !ext.iter().any(|e|unsafe{CStr::from_ptr(e.extension_name.as_ptr())}==ash::ext::mesh_shader::NAME){continue;}
            let mut mesh=vk::PhysicalDeviceMeshShaderFeaturesEXT::default();
            let mut features=vk::PhysicalDeviceFeatures2::default().push_next(&mut mesh);
            unsafe{instance.get_physical_device_features2(physical,&mut features);}
            if mesh.mesh_shader!=vk::TRUE{continue;}
        }
        if raytrace&&!crate::raytrace::available(instance,physical)?{continue;}
        if retail_raster && (f13.shader_demote_to_helper_invocation!=vk::TRUE || core.depth_clamp!=vk::TRUE || core.robust_buffer_access!=vk::TRUE) {continue;}
        if needs_graphics_translation && f11.shader_draw_parameters!=vk::TRUE {continue;}
        if needs_bc && core.texture_compression_bc!=vk::TRUE {continue;}
        if needs_translated && core.shader_int64!=vk::TRUE {continue;}
        if needs_images && (f12.runtime_descriptor_array!=vk::TRUE || f12.descriptor_indexing!=vk::TRUE ||
            core.shader_sampled_image_array_dynamic_indexing!=vk::TRUE){continue;}
        if !required.supported() || (needs_bda && f12.buffer_device_address!=vk::TRUE) || (require_cpu && props.device_type != vk::PhysicalDeviceType::CPU)
            || required_id.is_some_and(|id| id != (props.vendor_id,props.device_id)
                || props.device_type == vk::PhysicalDeviceType::CPU) {
            continue;
        }
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        if let Some(family) = families.iter().position(|q| q.queue_count > 0
            && q.queue_flags.contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
            && (!(sparse||sparse_images)||q.queue_flags.contains(vk::QueueFlags::SPARSE_BINDING))) {
            let priority = match props.device_type {
                vk::PhysicalDeviceType::DISCRETE_GPU => 0,
                vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
                _ => 2,
            };
            candidates.push((priority, physical, family as u32, name.into_owned()));
        }
    }
    candidates.sort_by_key(|c| c.0);
    if required_id.is_some() && candidates.len()!=1 {
        return Err(format!("explicit device selector matched {} compatible non-CPU adapters; expected exactly one",candidates.len()).into());
    }
    let (_, physical, family, name) = candidates.into_iter().next()
        .ok_or("no compatible Vulkan 1.3 graphics/compute queue and device")?;
    println!("selected={name} queue_family={family}");
    let selected=unsafe{instance.get_physical_device_properties(physical)};
    println!("selected_identity vendor={:04x} device={:04x} type={:?} driver_version_raw={} api_version_raw={}",
        selected.vendor_id,selected.device_id,selected.device_type,selected.driver_version,selected.api_version);
    let mut f12_inventory=vk::PhysicalDeviceVulkan12Features::default();
    let mut f13_inventory=vk::PhysicalDeviceVulkan13Features::default();
    {
        let mut f=vk::PhysicalDeviceFeatures2::default().push_next(&mut f12_inventory).push_next(&mut f13_inventory);
        unsafe{instance.get_physical_device_features2(physical,&mut f)};
    }
    let mut subgroup=vk::PhysicalDeviceSubgroupProperties::default();
    let mut subgroup_control=vk::PhysicalDeviceSubgroupSizeControlProperties::default();
    {
        let mut p=vk::PhysicalDeviceProperties2::default().push_next(&mut subgroup).push_next(&mut subgroup_control);
        unsafe{instance.get_physical_device_properties2(physical,&mut p)};
    }
    println!("capabilities_available bda={} descriptor_indexing={} runtime_descriptor_array={} subgroup_size_control={} subgroup_size={} min_subgroup_size={} max_subgroup_size={} required_subgroup_stages={:?}",
        f12_inventory.buffer_device_address==vk::TRUE,f12_inventory.descriptor_indexing==vk::TRUE,
        f12_inventory.runtime_descriptor_array==vk::TRUE,f13_inventory.subgroup_size_control==vk::TRUE,
        subgroup.subgroup_size,subgroup_control.min_subgroup_size,subgroup_control.max_subgroup_size,
        subgroup_control.required_subgroup_size_stages);
    let memory=unsafe{instance.get_physical_device_memory_properties(physical)};
    for (i,heap) in memory.memory_heaps[..memory.memory_heap_count as usize].iter().enumerate() {
        println!("memory_heap index={i} bytes={} flags={:?}",heap.size,heap.flags);
    }
    for (i,ty) in memory.memory_types[..memory.memory_type_count as usize].iter().enumerate() {
        println!("memory_type index={i} heap={} flags={:?}",ty.heap_index,ty.property_flags);
    }
    println!("V02L SPARSE_BUFFERS enabled={sparse}");
    let copy_mode=std::env::var("WORMHOLE_NATIVE_PARALLEL_COPIES").unwrap_or_default();
    if !matches!(copy_mode.as_str(),""|"0"|"1"|"shared-test"){return Err("invalid parallel copy mode".into());}
    let available_queues=unsafe{instance.get_physical_device_queue_family_properties(physical)}[family as usize].queue_count;
    let physical_copy_lane=persistent_cache&&copy_mode=="1"&&available_queues>=2;
    let test_copy_lane=persistent_cache&&copy_mode=="shared-test"&&std::env::var("WORMHOLE_REQUIRE_CPU").as_deref()==Ok("1");
    if copy_mode=="shared-test"&&!test_copy_lane{return Err("shared-copy test requires CPU persistent context".into());}
    let priorities=[1.0,1.0];
    let queues=[vk::DeviceQueueCreateInfo::default().queue_family_index(family)
        .queue_priorities(&priorities[..if physical_copy_lane{2}else{1}])];
    if persistent_cache&&copy_mode=="1"&&!physical_copy_lane{println!("CORE COPY_LANE unavailable same_family_queues={available_queues}");}
    let mut f11=vk::PhysicalDeviceVulkan11Features::default().shader_draw_parameters(needs_graphics_translation);
    // Enable optional descriptor indexing features individually. A device
    // without them remains usable for fixed-index graphics and other paths.
    let graphics_indexing=retail_raster||needs_graphics_translation;
    let enabled_indexing=graphics_indexing&&f12_inventory.descriptor_indexing==vk::TRUE;
    let mut f12 = vk::PhysicalDeviceVulkan12Features::default().timeline_semaphore(true).buffer_device_address(needs_bda)
        .descriptor_indexing(needs_images||enabled_indexing)
        .runtime_descriptor_array(needs_images||(graphics_indexing&&f12_inventory.runtime_descriptor_array==vk::TRUE))
        .shader_uniform_buffer_array_non_uniform_indexing(graphics_indexing&&f12_inventory.shader_uniform_buffer_array_non_uniform_indexing==vk::TRUE)
        .shader_sampled_image_array_non_uniform_indexing(graphics_indexing&&f12_inventory.shader_sampled_image_array_non_uniform_indexing==vk::TRUE)
        .shader_storage_buffer_array_non_uniform_indexing(graphics_indexing&&f12_inventory.shader_storage_buffer_array_non_uniform_indexing==vk::TRUE)
        .shader_storage_image_array_non_uniform_indexing(graphics_indexing&&f12_inventory.shader_storage_image_array_non_uniform_indexing==vk::TRUE);
    let mut f13 = vk::PhysicalDeviceVulkan13Features::default()
        .synchronization2(true).dynamic_rendering(true).shader_demote_to_helper_invocation(retail_raster);
    let cube_array=unsafe{instance.get_physical_device_features(physical)}.image_cube_array==vk::TRUE;
    println!("V07 CUBE_ARRAY_FEATURE enabled={cube_array}");
    let independent_blend=retail_raster&&unsafe{instance.get_physical_device_features(physical)}.independent_blend==vk::TRUE;
    let available_core=unsafe{instance.get_physical_device_features(physical)};
    // Native graphics physical-table shaders also use 64-bit addresses.
    // The graphics+BDA profile must enable this feature when advertised,
    // independently of the translated-compute requirement bit.
    let shader_int64=needs_translated||(needs_graphics_translation&&needs_bda&&available_core.shader_int64==vk::TRUE);
    println!("V07 SHADER_INT64 enabled={shader_int64}");
    let core=vk::PhysicalDeviceFeatures::default().image_cube_array(cube_array).shader_int64(shader_int64).depth_clamp(retail_raster).robust_buffer_access(retail_raster)
        .independent_blend(independent_blend)
        .shader_storage_image_extended_formats(retail_raster&&available_core.shader_storage_image_extended_formats==vk::TRUE)
        .fragment_stores_and_atomics(retail_raster&&available_core.fragment_stores_and_atomics==vk::TRUE)
        .vertex_pipeline_stores_and_atomics(retail_raster&&available_core.vertex_pipeline_stores_and_atomics==vk::TRUE)
        .fill_mode_non_solid(retail_raster&&unsafe{instance.get_physical_device_features(physical)}.fill_mode_non_solid==vk::TRUE)
        .depth_bias_clamp(retail_raster&&unsafe{instance.get_physical_device_features(physical)}.depth_bias_clamp==vk::TRUE)
        .shader_sampled_image_array_dynamic_indexing(needs_images||(graphics_indexing&&available_core.shader_sampled_image_array_dynamic_indexing==vk::TRUE))
        .shader_uniform_buffer_array_dynamic_indexing(graphics_indexing&&available_core.shader_uniform_buffer_array_dynamic_indexing==vk::TRUE)
        .shader_storage_buffer_array_dynamic_indexing(graphics_indexing&&available_core.shader_storage_buffer_array_dynamic_indexing==vk::TRUE)
        .shader_storage_image_array_dynamic_indexing(graphics_indexing&&available_core.shader_storage_image_array_dynamic_indexing==vk::TRUE)
        .texture_compression_bc(needs_bc||(sparse_images&&available_core.texture_compression_bc==vk::TRUE))
        .sparse_binding(sparse||sparse_images).sparse_residency_buffer(sparse).sparse_residency_image2_d(sparse_images);
    println!("V07 GRAPHICS_DESCRIPTOR_INDEXING dynamic_uniform={} dynamic_sampled={} dynamic_storage_buffer={} dynamic_storage_image={} nonuniform_uniform={} nonuniform_sampled={} nonuniform_storage_buffer={} nonuniform_storage_image={}",
        core.shader_uniform_buffer_array_dynamic_indexing==vk::TRUE,core.shader_sampled_image_array_dynamic_indexing==vk::TRUE,
        core.shader_storage_buffer_array_dynamic_indexing==vk::TRUE,core.shader_storage_image_array_dynamic_indexing==vk::TRUE,
        f12.shader_uniform_buffer_array_non_uniform_indexing==vk::TRUE,f12.shader_sampled_image_array_non_uniform_indexing==vk::TRUE,
        f12.shader_storage_buffer_array_non_uniform_indexing==vk::TRUE,f12.shader_storage_image_array_non_uniform_indexing==vk::TRUE);
    let mut extension_names=if needs_mesh{vec![ash::ext::mesh_shader::NAME.as_ptr()]}else{vec![]};
    // A8 is optional. The instance targets Vulkan 1.3, so use the KHR
    // feature/extension pair rather than requiring a Vulkan 1.4 device.
    let available=unsafe{instance.enumerate_device_extension_properties(physical)?};
    let mut maintenance5_features=vk::PhysicalDeviceMaintenance5FeaturesKHR::default();
    let maintenance5=if available.iter().any(|e|unsafe{CStr::from_ptr(e.extension_name.as_ptr())}==ash::khr::maintenance5::NAME){
        unsafe{instance.get_physical_device_features2(physical,&mut vk::PhysicalDeviceFeatures2::default().push_next(&mut maintenance5_features));}
        maintenance5_features.maintenance5==vk::TRUE
    }else{false};
    let mut maintenance5_enable=vk::PhysicalDeviceMaintenance5FeaturesKHR::default().maintenance5(maintenance5);
    if maintenance5{extension_names.push(ash::khr::maintenance5::NAME.as_ptr());}
    println!("V07 MAINTENANCE5 enabled={maintenance5}");
    if present{extension_names.push(ash::khr::swapchain::NAME.as_ptr());}
    if raytrace{extension_names.extend([ash::khr::acceleration_structure::NAME.as_ptr(),ash::khr::deferred_host_operations::NAME.as_ptr()]);}
    // Optional capability: absence must not prevent title initialization.
    // Query only extensions advertised by the selected physical device.
    let mut calibration_choice=None;
    if persistent_cache{
        let available=unsafe{instance.enumerate_device_extension_properties(physical)?};
        let has=|name:&CStr|available.iter().any(|e|unsafe{CStr::from_ptr(e.extension_name.as_ptr())}==name);
        let bits=unsafe{instance.get_physical_device_queue_family_properties(physical)}[family as usize].timestamp_valid_bits;
        if (1..=64).contains(&bits){
            if has(ash::khr::calibrated_timestamps::NAME){
                let loader=ash::khr::calibrated_timestamps::Instance::new(&entry,&instance);
                if let Ok(domains)=unsafe{loader.get_physical_device_calibrateable_time_domains(physical)}{
                    if let Some(domain)=calibration_domain(&domains){calibration_choice=Some((true,domain,bits));}
                }
            }
            if calibration_choice.is_none()&&has(ash::ext::calibrated_timestamps::NAME){
                let loader=ash::ext::calibrated_timestamps::Instance::new(&entry,&instance);
                if let Ok(domains)=unsafe{loader.get_physical_device_calibrateable_time_domains(physical)}{
                    if let Some(domain)=calibration_domain(&domains){calibration_choice=Some((false,domain,bits));}
                }
            }
        }
        if let Some((khr,domain,bits))=calibration_choice{
            extension_names.push(if khr{ash::khr::calibrated_timestamps::NAME.as_ptr()}else{ash::ext::calibrated_timestamps::NAME.as_ptr()});
            println!("V07 CLOCK_CALIBRATION_AVAILABLE khr={khr} domain={domain:?} valid_bits={bits}");
        }else{println!("V07 CLOCK_CALIBRATION_UNSUPPORTED");}
    }
    let mut mesh=vk::PhysicalDeviceMeshShaderFeaturesEXT::default().mesh_shader(needs_mesh);
    let mut accel=vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(raytrace);
    let mut create = vk::DeviceCreateInfo::default().enabled_features(&core).enabled_extension_names(&extension_names)
        .queue_create_infos(&queues)
        .push_next(&mut f11)
        .push_next(&mut f12)
        .push_next(&mut f13);
    if maintenance5{create=create.push_next(&mut maintenance5_enable);}
    if needs_mesh{create=create.push_next(&mut mesh);}
    if raytrace{create=create.push_next(&mut accel);}
    let device = unsafe { instance.create_device(physical, &create, None)? };
    let mut device_guard = DeviceGuard { device, semaphore: None, cache: None, disk_cache:None };
    let device = &device_guard.device;
    let queue = unsafe { device.get_device_queue(family, 0) };
    let mut timeline = vk::SemaphoreTypeCreateInfo::default()
        .semaphore_type(vk::SemaphoreType::TIMELINE).initial_value(0);
    let create = vk::SemaphoreCreateInfo::default().push_next(&mut timeline);
    let semaphore = unsafe { device.create_semaphore(&create, None)? };
    device_guard.semaphore = Some(semaphore);
    let before = unsafe { device.get_semaphore_counter_value(semaphore)? };
    if before != 0 {
        return Err(format!("initial timeline value was {before}, expected 0").into());
    }
    let signal = [vk::SemaphoreSubmitInfo::default()
        .semaphore(semaphore).value(1)
        .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
    let submit = [vk::SubmitInfo2::default().signal_semaphore_infos(&signal)];
    unsafe { device.queue_submit2(queue, &submit, vk::Fence::null())? };
    let semaphores = [semaphore];
    let values = [1];
    let wait = vk::SemaphoreWaitInfo::default().semaphores(&semaphores).values(&values);
    unsafe { device.wait_semaphores(&wait, TIMEOUT_NS)? };
    let after = unsafe { device.get_semaphore_counter_value(semaphore)? };
    if after != 1 {
        return Err(format!("timeline value was {after}, expected 1").into());
    }

        if persistent_cache {
            let props=unsafe{guard.instance.get_physical_device_properties(physical)};
            device_guard.disk_cache=crate::pipeline_cache::DiskCache::configured(&props);
            let initial=device_guard.disk_cache.as_ref().map_or_else(Vec::new,|disk|disk.load());
            let create=vk::PipelineCacheCreateInfo::default().initial_data(&initial);
            device_guard.cache=Some(match unsafe{device_guard.device.create_pipeline_cache(&create,None)}{
                Ok(cache)=>cache,
                Err(e) if !initial.is_empty()=>{
                    eprintln!("CORE PIPELINE_CACHE_DRIVER_REJECT {e:?}");
                    unsafe{device_guard.device.create_pipeline_cache(&vk::PipelineCacheCreateInfo::default(),None)?}
                },
                Err(e)=>return Err(e.into()),
            });
        }
        if errors.load(Ordering::Relaxed)!=0{return Err("validation error during context initialization".into());}
        let mut buffers=if persistent_cache{Some(crate::persistent::Store::new(&guard.instance,&device_guard.device,physical,family,queue,semaphore,device_guard.cache,needs_graphics_translation,needs_bda,needs_translated,sparse,sparse_images,raytrace,cube_array,maintenance5,if present{Some(crate::presentation::Loaders::new(&entry,&guard.instance,&device_guard.device))}else{None}).map_err(|e|format!("persistent buffer initialization: {e:?}"))?)}else{None};
        if physical_copy_lane||test_copy_lane{
            let copy_queue=if physical_copy_lane{unsafe{device_guard.device.get_device_queue(family,1)}}else{queue};
            buffers.as_mut().ok_or("copy lane needs persistent store")?.enable_copy_lane(copy_queue)
                .map_err(|e|format!("copy lane initialization: {e:?}"))?;
        }
        let calibration=calibration_choice.map(|(khr,domain,bits)|{
            let loader=if khr{CalibrationLoader::Khr(ash::khr::calibrated_timestamps::Device::new(&guard.instance,&device_guard.device))}
                else{CalibrationLoader::Ext(ash::ext::calibrated_timestamps::Device::new(&guard.instance,&device_guard.device))};
            (loader,domain,bits)
        });
        Ok(Self{buffers,calibration,device_guard,guard,_entry:entry,errors,physical,family,queue,semaphore,requirements,require_cpu,failed:false})
    }
    pub(crate) fn session(mask:u32)->Result<Self>{
        if validate_mvp_profile(mask,|key|std::env::var(key).ok())?{
            println!("MVP PROFILE accepted mask={mask} backend=native-vulkan");
            if std::env::var("WORMHOLE_NATIVE_MVP_XMEM").as_deref()==Ok("1"){println!("MVP XMEM PROFILE accepted staged_copy_only=1");}
        }
        let retail=std::env::var_os("WORMHOLE_NATIVE_RETAIL_PSO");
        let library=std::env::var_os("WORMHOLE_NATIVE_RETAIL_PSO_LIBRARY");
        let jit=std::env::var_os("WORMHOLE_NATIVE_GRAPHICS_JIT_SCRIPT");
        let enabled=retail.is_some()||library.is_some()||jit.is_some();
        let requirements=Requirements::from_mask(mask)?;
        if [retail.as_ref(),library.as_ref(),jit.as_ref()].into_iter().flatten().any(|p|!Path::new(p).is_absolute()) ||
            (enabled&&!requirements.graphics){return Err("invalid retail graphics profile".into());}
        Self::new_profile_retail(requirements,true,std::env::var("WORMHOLE_NATIVE_RAYTRACE").as_deref()==Ok("1"),enabled)
    }
    pub(crate) fn supports(&self,plan:&runtime::Plan)->bool{
        Requirements::for_plan(Some(plan),None).mask() & !self.requirements.mask()==0
    }
    /// The discrete heap policy requires local VRAM plus coherent system
    /// memory with both cached and uncached host access.
    pub(crate) fn supports_discrete_heaps(&self) -> bool {
        let instance = &self.guard.instance;
        let device = unsafe { instance.get_physical_device_properties(self.physical) };
        if device.device_type != vk::PhysicalDeviceType::DISCRETE_GPU {
            return false;
        }
        let memory = unsafe { instance.get_physical_device_memory_properties(self.physical) };
        let mut vram = false;
        let mut upload = false;
        let mut readback = false;
        let host_flags = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        for ty in &memory.memory_types[..memory.memory_type_count as usize] {
            let heap = memory.memory_heaps[ty.heap_index as usize];
            if heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL) {
                vram |= ty.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL);
            } else if ty.property_flags.contains(host_flags) {
                let cached = ty.property_flags.contains(vk::MemoryPropertyFlags::HOST_CACHED);
                upload |= !cached;
                readback |= cached;
            }
        }
        vram && upload && readback
    }

    // Sample the GPU device clock together with a supported Linux monotonic
    // clock. The guest independently brackets this RPC in its own QPC epoch.
    pub(crate) fn clock_calibration(&self)->Result<Option<[u64;3]>>{
        if self.failed||self.errors.load(Ordering::Relaxed)!=0{return Err("context poisoned".into());}
        let Some((loader,domain,bits))=self.calibration.as_ref() else{return Ok(None);};
        let (samples,deviation)=loader.sample(*domain)?;
        if samples.len()!=2||self.errors.load(Ordering::Relaxed)!=0{return Err("invalid calibration sample".into());}
        let mask=u64::MAX>>(64-*bits);
        Ok(Some([samples[0]&mask,samples[1],deviation]))
    }
    pub(crate) fn timeline(&self)->Result<u64>{
        if self.failed{return Err("context poisoned".into());}
        if self.errors.load(Ordering::Relaxed)!=0{return Err("Vulkan validation errors".into());}
        Ok(unsafe{self.device_guard.device.get_semaphore_counter_value(self.semaphore)?})
    }
    pub(crate) fn execute(&mut self,shader_dir:&Path,plan:&runtime::Plan)->Result<runtime::Receipt>{
        if self.failed{return Err("context poisoned".into());}
        if !self.supports(plan){return Err("context feature profile insufficient".into());}
        let result=(||->Result<runtime::Receipt>{
            if let Some(buffers)=self.buffers.as_mut(){buffers.invalidate_timeline().map_err(|e|format!("pending transfer: {e:?}"))?;}
            let expected=Reference.execute(plan)?;
            let mut backend=gpu::Native{instance:&self.guard.instance,device:&self.device_guard.device,
                physical:self.physical,family:self.family,queue:self.queue,semaphore:self.semaphore,
                shader_dir,bda:self.requirements.bda,cache:self.device_guard.cache};
            let actual=backend.execute(plan)?;
            runtime::compare(&expected,&actual)?;
            if self.errors.load(Ordering::Relaxed)!=0{return Err("Vulkan validation errors".into());}
            Ok(actual)
        })();
        if result.is_err(){self.failed=true;}
        result
    }
    pub(crate) fn buffer_op<T>(&mut self,f:impl FnOnce(&mut crate::persistent::Store)->std::result::Result<T,crate::persistent::Error>)->std::result::Result<T,crate::persistent::Error>{
        use crate::persistent::Error;
        if self.failed{return Err(Error::Backend);}
        let result=(||{
            let buffers=self.buffers.as_mut().ok_or(Error::Backend)?;
            buffers.drain()?;
            let result=f(buffers);
            if !matches!(&result,Err(Error::Backend)){buffers.audit_memory_accounting()?;}
            result
        })();

        if matches!(&result,Err(Error::Backend))||self.errors.load(Ordering::Relaxed)!=0{
            self.failed=true;return Err(Error::Backend);
        }
        result
    }
    // Callers of this path may only perform the explicitly tracked host
    // accesses below. General mutations still require buffer_op.
    pub(crate) fn coherent_buffer_op<T>(&mut self,f:impl FnOnce(&mut crate::persistent::Store)->std::result::Result<T,crate::persistent::Error>)->std::result::Result<T,crate::persistent::Error>{
        use crate::persistent::Error;
        if self.failed{return Err(Error::Backend);}
        let result=(||{
            let buffers=self.buffers.as_mut().ok_or(Error::Backend)?;
            let result=f(buffers);
            if !matches!(&result,Err(Error::Backend)){buffers.audit_memory_accounting()?;}
            result
        })();
        if matches!(&result,Err(Error::Backend))||self.errors.load(Ordering::Relaxed)!=0{
            self.failed=true;return Err(Error::Backend);
        }
        result
    }
    pub(crate) fn retire_buffer(&mut self,id:u64)->std::result::Result<(),crate::persistent::Error>{
        use crate::persistent::Error;
        if self.failed{return Err(Error::Backend);}
        let result=(||{
            let buffers=self.buffers.as_mut().ok_or(Error::Backend)?;
            let result=buffers.retire_buffer(id);
            if !matches!(&result,Err(Error::Backend)){buffers.audit_memory_accounting()?;}
            result
        })();
        if matches!(&result,Err(Error::Backend))||self.errors.load(Ordering::Relaxed)!=0{
            self.failed=true;return Err(Error::Backend);
        }
        result
    }
    // Async work retains memory until ticket retirement. Ordinary CPU
    // access, sparse mutation and allocation still use the draining path.
    pub(crate) fn copy_async_op(&mut self,items:&[[u64;5]])->std::result::Result<u64,crate::persistent::Error>{
        use crate::persistent::Error;
        if self.failed{return Err(Error::Backend);}
        let result=self.buffers.as_mut().ok_or(Error::Backend)?.copy_many_async(items);
        if matches!(&result,Err(Error::Backend))||self.errors.load(Ordering::Relaxed)!=0{
            self.failed=true;return Err(Error::Backend);
        }
        result
    }
    pub(crate) fn compute_async_op(&mut self,items:&[[u64;7]])->std::result::Result<u64,crate::persistent::Error>{
        use crate::persistent::Error;
        if self.failed{return Err(Error::Backend);}
        let result=self.buffers.as_mut().ok_or(Error::Backend)?.ordered_compute_async(items);
        if matches!(&result,Err(Error::Backend))||self.errors.load(Ordering::Relaxed)!=0{
            self.failed=true;return Err(Error::Backend);
        }
        result
    }
    // Only independent metadata operations may use this path. An immutable
    // Store borrow does not itself prove GPU independence: callers must
    // not read mapped memory, submit work or inspect in-flight resources.
    // Keep the registry lock and the same context failure semantics.
    pub(crate) fn metadata_op<T>(&mut self,f:impl FnOnce(&crate::persistent::Store)->std::result::Result<T,crate::persistent::Error>)->std::result::Result<T,crate::persistent::Error>{
        use crate::persistent::Error;
        if self.failed{return Err(Error::Backend);}
        let result=(||{
            let buffers=self.buffers.as_ref().ok_or(Error::Backend)?;
            if std::env::var("WORMHOLE_NATIVE_TEST_METADATA_SCHEDULING").as_deref()==Ok("1"){
                println!("V06 METADATA_QUERY pending={}",buffers.has_pending_submission() as u8);
            }
            f(buffers)
        })();
        if matches!(&result,Err(Error::Backend))||self.errors.load(Ordering::Relaxed)!=0{
            self.failed=true;return Err(Error::Backend);
        }
        result
    }
    pub(crate) fn wait_ticket(&mut self,ticket:u64)->std::result::Result<(),crate::persistent::Error>{
        use crate::persistent::Error;
        if self.failed{return Err(Error::Backend);}
        let result=self.buffers.as_mut().ok_or(Error::Backend)?.wait_ticket(ticket);
        if matches!(&result,Err(Error::Backend))||self.errors.load(Ordering::Relaxed)!=0{self.failed=true;return Err(Error::Backend);}
        result
    }
    pub(crate) fn close(self)->Result<()>{
        let Self{buffers,device_guard,guard,_entry,errors,..}=self;
        drop(buffers);drop(device_guard);drop(guard);drop(_entry);
        let count=errors.load(Ordering::Relaxed);
        if count!=0{return Err(format!("{count} Vulkan validation errors").into());}
        Ok(())
    }
}

/// Runs the first bounded native BLAS build on the same persistent allocator
/// and queue used by the provider. Not an Xbox guest execution entry point.
pub fn native_blas_control()->Result<()>{
    let mut context=Context::new_profile(Requirements{bda:true,..Requirements::default()},true,true)?;
    context.buffer_op(|store|store.raytrace_control()).map_err(|e|format!("native BLAS control: {e:?}"))?;
    context.close()?;
    println!("V07 NATIVE BLAS PASS build=1 compacted_size=1 invalid=4 lifetime=1 validation_errors=0");
    Ok(())
}

fn probe_receipt(foundation: Option<(&Path, &[u8])>, recycle:bool, translated:Option<(&Path,u32,bool,u8)>) -> Result<Option<runtime::Receipt>> {
    let plan=foundation.map(|(_,wire)|runtime::decode(wire)).transpose()?;
    let requirements=Requirements::for_plan(plan.as_ref(),translated);
    let mut context=Context::new(requirements,false)?;
    let require_cpu=context.require_cpu;
    let receipt = if let (Some((shader_dir,_)),Some(plan)) = (foundation,plan) {
        Some(context.execute(shader_dir,&plan)?)
    } else { None };
    let recycled=if recycle {
        Some(recycle_gpu::run(&context.guard.instance,&context.device_guard.device,context.physical,context.family,context.queue,context.semaphore)?)
    }else{None};
    if let Some((module,wave,tail,image))=translated {
        gpu::run_translated(&context.guard.instance,&context.device_guard.device,context.physical,context.family,context.queue,context.semaphore,module,wave,tail,image)?;
    }
    context.close()?;
    println!("V01 PASS timeline=0->1 validation_errors=0 required_cpu={require_cpu}");
    if let Some((_,wave,tail,image))=translated{
        if image==2{
            println!("V03 SAMPLER PASS registered=2 fallback=1 checked_bytes=1024 validation_errors=0");
        }else if image==1{
            println!("V03 IMAGE PASS hits=2 collision=1 miss=1 checked_bytes=1024 validation_errors=0");
        }else{
            println!("V03 TRANSLATED PASS wave={wave} abi={} guest_va=256 checked_bytes=1024 validation_errors=0",if tail{"tail"}else{"full"});
        }
    }
    if let Some(r)=recycled{
        println!("V02 RECYCLE PASS gpu_submissions=2 allocations=1 reused_offset={} checked_bytes=512 early_reuse_rejected=1 stale_handle_rejected=1 validation_errors=0 block_bytes={}",r.offset,r.bytes);
    }
    if let Some(r) = &receipt {
        let bytes:usize=r.outputs.iter().map(Vec::len).sum();
        println!("FOUNDATION PASS scope=synthetic readback_bytes={bytes} commands={} logical_bytes={} physical_allocation_bytes={} pipeline_builds={} elapsed_ns={} validation_errors=0",
            r.commands,r.logical_resident_bytes,r.physical_allocation_bytes.ok_or("missing Vulkan accounting")?,
            r.pipeline_builds,r.elapsed_ns);
    }
    Ok(receipt)
}

fn probe(foundation: Option<(&Path, &[u8])>, recycle:bool, translated:Option<(&Path,u32,bool,u8)>) -> Result<()> {
    probe_receipt(foundation,recycle,translated).map(|_| ())
}

/// Execute a single validated fixture batch, returning actual Vulkan readback
/// only after oracle comparison, teardown and validation-layer checks.
pub(crate) fn execute_batch(shader_dir:&Path, wire:&[u8])->Result<runtime::Receipt>{
    probe_receipt(Some((shader_dir,wire)),false,None)?.ok_or_else(||"missing native receipt".into())
}

fn read_command_stream(path:&Path)->Result<Vec<u8>>{
    use std::io::Read;
    let mut bytes=Vec::new();
    std::fs::File::open(path)?.take((wormhole_vulkan::commands::MAX_INPUT+1) as u64).read_to_end(&mut bytes)?;
    Ok(bytes)
}
/// Bounded exact-module qualification. This reports structural read-mask
/// reduction only: no shader output, mapping inference or draw admission.
pub fn graphics_argument_module(stage:&str,path:&Path)->Result<()>{
    use std::io::{Cursor,Read};
    let model=match stage{"vs"=>0,"ps"=>4,_=>return Err("unknown graphics argument stage".into())};
    let mut bytes=Vec::new();
    std::fs::File::open(path)?.take(1024*1024+1).read_to_end(&mut bytes)?;
    if bytes.is_empty()||bytes.len()>1024*1024||bytes.len()%4!=0{return Err("graphics argument module extent".into());}
    let original=ash::util::read_spv(&mut Cursor::new(bytes))?;
    crate::programs::validate_runtime_graphics_spirv(&original)?;
    let before=crate::shader_reflection::graphics_argument_reads(&original,model)?;
    let reduced=crate::programs::prepare_graphics_argument_module(&original,model)?;
    let after=crate::shader_reflection::graphics_argument_reads(&reduced,model)?;
    if after.mask&!before.mask!=0||reduced.len()>262144{return Err("invalid argument reduction".into());}
    println!("V07 GRAPHICS_ARGUMENT_MODULE PASS before={:09x} after={:09x} words_before={} words_after={} conservative_before={} conservative_after={}",
        before.mask,after.mask,original.len(),reduced.len(),u32::from(before.conservative),u32::from(after.conservative));
    Ok(())
}
/// Private exact-package argument preflight. The mapping is host-owned
/// reviewed input, not a guest RPC. No GPU work or execution admission.
pub fn graphics_argument_preflight(package:&Path,mapping:&Path)->Result<()>{
    use std::io::Read;
    let package=crate::programs::load_retail(package)?;
    let mut bytes=Vec::new();
    let auto=mapping==Path::new("-");
    let raw=mapping==Path::new("--raw-metadata");
    if !auto&&!raw{
        std::fs::File::open(mapping)?.take(16+24*72+1).read_to_end(&mut bytes)?;
        if bytes.len()>16+24*72{return Err("graphics argument map extent".into());}
    }
    let v=crate::shader_reflection::graphics_argument_reads(&package.vs,0)?;
    let p=crate::shader_reflection::graphics_argument_reads(&package.ps,4)?;
    println!("V07 GRAPHICS_ARGUMENT_READS vertex={:#011x} fragment={:#011x} conservative_v={} conservative_p={}",
        v.mask,p.mask,u32::from(v.conservative),u32::from(p.conservative));
    let original=[package.root.as_slice(),package.vs_code.as_slice(),package.ps_code.as_slice()];
    let prepared=if raw{package.prepare_graphics_arguments_from_raw_metadata(original)?}
        else if auto{package.prepare_graphics_arguments_from_metadata(original)?}
        else{package.prepare_graphics_arguments(original,&bytes)?};
    let _=prepared.package();
    let lowered=prepared.bindless_modules()?;
    crate::programs::validate_runtime_graphics_spirv(&lowered.vs)?;
    crate::programs::validate_runtime_graphics_spirv(&lowered.ps)?;
    println!("V07 GRAPHICS_ARGUMENT_LOWERED PASS metadata_candidate={} banks={}",u32::from(auto||raw),lowered.banks.len());
    if raw{println!("V07 RAW_GRAPHICS_ARGUMENT_PLAN PASS exact_pair=1 coordinate_space=physical runtime_admitted=0");}
    println!("V07 GRAPHICS_ARGUMENT_PREFLIGHT PASS structural_only=1 semantic_verified=0 runtime_admitted=0");
    Ok(())
}
/// Real-input compiler ABI qualification; no GPU work or admission.
pub fn graphics_pair_preflight(root:&Path,vs:&Path,ps:&Path,vspv:&Path,pspv:&Path)->Result<()>{
    use std::io::{Cursor,Read};
    let read=|path:&Path|->Result<Vec<u8>>{
        let mut bytes=Vec::new();
        std::fs::File::open(path)?.take(1024*1024+1).read_to_end(&mut bytes)?;
        if bytes.is_empty()||bytes.len()>1024*1024{return Err("graphics preflight blob extent".into());}
        Ok(bytes)
    };
    let root=read(root)?;let v=read(vs)?;let p=read(ps)?;
    let signature=crate::containers::root_signature(&root)?;
    let original_v=ash::util::read_spv(&mut Cursor::new(read(vspv)?))?;
    let original_p=ash::util::read_spv(&mut Cursor::new(read(pspv)?))?;
    // Check transformations independently of logical mapping, so a failed
    // pair still provides evidence about compiler/runtime compatibility.
    crate::programs::validate_runtime_graphics_spirv(&original_v)?;
    crate::programs::validate_runtime_graphics_spirv(&original_p)?;
    let lower_v=crate::shader_reflection::lower_split_vertex_arguments(&original_v)?;
    let (lower_p,banks)=crate::shader_reflection::lower_graphics_sampled_banks(&original_p,4)?;
    crate::programs::validate_runtime_graphics_spirv(&lower_v)?;
    crate::programs::validate_runtime_graphics_spirv(&lower_p)?;
    crate::stage_interface::link_raster_program(&lower_v,&lower_p)?;
    println!("V07 GRAPHICS_PAIR_MODULES PASS banks={} transformed=2 linked=1",banks.len());
    // Exercise the same argument reduction on actual translated inputs
    // even when logical root matching later rejects the pair.
    for (model,words) in [(0,&original_v),(4,&original_p)]{
        let reduced=crate::programs::reduce_graphics_argument_initialization(words,model)?;
        let reads=crate::shader_reflection::graphics_argument_reads(&reduced,model)?;
        println!("V07 GRAPHICS_PAIR_ARGUMENTS stage={model} reads={:#x} conservative={}",reads.mask,u32::from(reads.conservative));
    }
    let pair=crate::containers::GraphicsPairBindings::parse(&v,&p,&signature)?;
    let shared=pair.shared_resources()?;
    println!("V07 GRAPHICS_PAIR_PHYSICAL PASS slots={}",shared.resources.len());
    // Separate raw capture feasibility from declared logical resolution.
    // These are FSSM offsets, not evidence that a live heap contains them.
    if let Ok(slots)=pair.raw_capture_slots(&signature){
        let extent=slots.iter().map(|s|s.descriptor+1).max().unwrap_or(0);
        println!("V07 GRAPHICS_RAW_PLAN PASS records={} extent_slots={} runtime_admitted=0",slots.len(),extent);
    }
    match pair.logical_slots(&signature){
        Ok(slots)=>println!("V07 GRAPHICS_PAIR_LOGICAL PASS slots={} volatile={}",slots.len(),slots.iter().filter(|s|s.flags&1!=0).count()),
        Err(why)=>{println!("V07 GRAPHICS_PAIR_LOGICAL REJECT {why}");return Err(why.into());}
    }
    println!("V07 GRAPHICS_PAIR_PREFLIGHT PASS runtime_admitted=0 gpu_execution=0");
    Ok(())
}
/// Common normalized raster request decoder. The original constructor and
/// ordered split draw use exactly the same state and original pair bytes.
pub(crate) struct GraphicsProfileRequest<'a>{
    pub original:[&'a [u8];3],
    pub state:crate::persistent::BindlessPipelineState,
    pub named:Option<crate::vertex_input::NamedSpec>,
}
impl GraphicsProfileRequest<'_>{
    pub(crate) fn resolve(mut self,map:Option<&crate::vertex_input::SemanticMap>,specialization:Option<&[u8]>)
        ->Result<crate::persistent::BindlessPipelineState>{
        self.state.input=match self.named{
            Some(named)=>{
                let spec=named.resolve(map.ok_or("original named input requires exact translator semantic map")?)?;
                Some(if let Some(s)=specialization{spec.specialize(s)?}else{spec})
            },
            None=>{
                if map.is_some(){return Err("unexpected vertex semantic map".into());}
                if let Some(s)=specialization{
                    if s!=[4,0,0,0,0,0,0,0]{return Err("invalid descriptor-free topology specialization".into());}
                }
                None
            },
        };
        Ok(self.state)
    }
}
pub(crate) fn decode_graphics_profile(bytes:&[u8])->Result<GraphicsProfileRequest<'_>>{
    use crate::{graphics_state::{DepthStencil,RasterProfile},gpu::RetailRasterKey,vertex_input::NamedSpec};
    if bytes.len()>3*1024*1024+3492{return Err("graphics profile extent".into());}
    if bytes.len()<159{return Err("truncated graphics profile request".into());}
    let at=|i:usize|u32::from_le_bytes(bytes[i..i+4].try_into().unwrap());
    let profile=RasterProfile::decode(std::array::from_fn(|i|at(4*i)))?;
    let count=at(36) as usize;let spec_size=at(140) as usize;
    if !(1..=8).contains(&count)||(spec_size!=0&&!(108..=3084).contains(&spec_size)){
        return Err("invalid graphics profile count or input extent".into());
    }
    let spec_start=144+36*(count-1);let end=spec_start+spec_size;
    if end>=bytes.len(){return Err("truncated graphics profile payload".into());}
    let [color,depth_stencil,clip,mask,blend,src,dst,op,sa,da,oa]=std::array::from_fn(|i|at(40+4*i));
    if clip>1||blend>1||(blend==0&&[src,dst,op,sa,da,oa]!=[0;6]){
        return Err("invalid normalized raster state".into());
    }
    let key=RetailRasterKey{color,depth_stencil,depth_clip:clip!=0,mask,blend:(blend!=0).then_some([src,dst,op,sa,da,oa])};
    let (_,depth_format)=key.formats()?;
    let dw=std::array::from_fn(|i|at(84+4*i));
    let depth=if depth_stencil==0{
        if dw!=[0;14]{return Err("unexpected depth state".into());}None
    }else{Some(DepthStencil::decode(dw,depth_format)?)};
    let mut extra=Vec::new();
    for row in bytes[144..spec_start].chunks_exact(36){
        let [color,mask,blend,src,dst,op,sa,da,oa]=std::array::from_fn(|i|u32::from_le_bytes(row[4*i..4*i+4].try_into().unwrap()));
        if blend>1||(blend==0&&[src,dst,op,sa,da,oa]!=[0;6]){return Err("invalid normalized auxiliary state".into());}
        let k=RetailRasterKey{color,depth_stencil:0,depth_clip:clip!=0,mask,blend:(blend!=0).then_some([src,dst,op,sa,da,oa])};
        k.formats()?;extra.push(k);
    }
    let parts=crate::programs::request(&bytes[end..])?;
    let named=if spec_size==0{None}else{Some(NamedSpec::decode(&bytes[spec_start..end])?)};
    Ok(GraphicsProfileRequest{original:parts,state:crate::persistent::BindlessPipelineState{
        key,input:None,depth,extra,profile},named})
}
/// Replay an exact guest-normalized opcode 112 request with the independently
/// translated original modules. This creates a real native pipeline only:
/// no descriptor allocation, draw, resource-source inference or admission.
/// Descriptor capacities are deliberately minimal for runtime-sized arrays.
pub fn graphics_pair_pipeline_preflight(request:&Path,vspv:&Path,pspv:&Path,semantics:Option<&Path>)->Result<()>{
    use std::io::{Cursor,Read};
    use crate::{vertex_input::SemanticMap,descriptor::{GraphicsHeapPlan,GraphicsHeapLimits}};
    let read=|path:&Path,limit:usize|->Result<Vec<u8>>{
        let mut bytes=Vec::new();
        std::fs::File::open(path)?.take(limit as u64+1).read_to_end(&mut bytes)?;
        if bytes.is_empty()||bytes.len()>limit{return Err("graphics pipeline preflight blob extent".into());}
        Ok(bytes)
    };
    let bytes=read(request,3*1024*1024+3492)?;
    let request=decode_graphics_profile(&bytes)?;
    let parts=request.original;
    let signature=crate::containers::root_signature(parts[0])?;
    crate::containers::validate_dxbc(parts[1])?;
    crate::containers::validate_dxbc(parts[2])?;
    // This constructor tests physical VkPipeline creation only. A
    // metadata/argument failure does not invalidate this independent
    // driver control, and must never authorize a draw on its own.
    match crate::containers::GraphicsPairBindings::parse(parts[1],parts[2],&signature){
        Ok(pair)=>{
            let physical=pair.shared_resources()?;
            let logical=pair.logical_slots(&signature);
            println!("V07 ORIGINAL_PIPELINE_PHYSICAL slots={} logical_resolved={}",physical.resources.len(),u32::from(logical.is_ok()));
            if let Err(why)=logical{println!("V07 ORIGINAL_PIPELINE_LOGICAL_UNRESOLVED {why}");}
        },
        Err(why)=>println!("V07 ORIGINAL_PIPELINE_METADATA_UNRESOLVED {why}"),
    }
    let original_v=ash::util::read_spv(&mut Cursor::new(read(vspv,1024*1024)?))?;
    let original_p=ash::util::read_spv(&mut Cursor::new(read(pspv,1024*1024)?))?;
    crate::programs::validate_runtime_graphics_spirv(&original_v)?;
    crate::programs::validate_runtime_graphics_spirv(&original_p)?;
    let map=semantics.map(|p|->Result<SemanticMap>{Ok(SemanticMap::decode(&read(p,4+76*32)?)?)}).transpose()?;
    if let Some(map)=&map{crate::stage_interface::validate_semantic_locations(&original_v,map)?;}
    let state=request.resolve(map.as_ref(),None)?;
    let vs=crate::shader_reflection::lower_split_vertex_arguments(&original_v)?;
    let (ps,banks)=crate::shader_reflection::lower_graphics_sampled_banks(&original_p,4)?;
    let context=Context::new_profile_retail(Requirements{graphics:true,bda:true,..Requirements::default()},false,false,true)?;
    let result=(||->Result<()>{
        let limits=unsafe{context.guard.instance.get_physical_device_properties(context.physical)}.limits;
        let sampled=limits.max_descriptor_set_sampled_images.min(limits.max_per_stage_descriptor_sampled_images);
        let samplers=limits.max_descriptor_set_samplers.min(limits.max_per_stage_descriptor_samplers);
        let heap=GraphicsHeapPlan::new(&banks,&[],&[],GraphicsHeapLimits{per_bank:sampled,total_sampled:sampled,samplers})?;
        let raster=crate::gpu::BindlessRetailRaster::new(&context.guard.instance,context.physical,
            &context.device_guard.device,None,&vs,&ps,&heap,state.key,state.input.as_ref(),state.depth,&state.extra,state.profile)?;
        drop(raster);
        Ok(())
    })();
    context.close()?;
    result?;
    println!("V07 ORIGINAL_PIPELINE_CREATE PASS targets={} samples={} banks={} named_input={} draw=0 runtime_admitted=0 validation_errors=0",
        state.extra.len()+1,state.profile.samples(),banks.len(),u32::from(state.input.is_some()));
    Ok(())
}

fn qualify_retail_raster(root:&Path,vs:&Path,ps:&Path)->Result<()> {
    use std::io::{Cursor,Read};
    fn bounded(path:&Path)->Result<Vec<u8>>{
        let mut bytes=Vec::new();
        std::fs::File::open(path)?.take(1024*1024+1).read_to_end(&mut bytes)?;
        if bytes.is_empty() || bytes.len()>1024*1024{return Err("retail module size limit".into());}
        Ok(bytes)
    }
    let root=bounded(root)?;
    let vs=ash::util::read_spv(&mut Cursor::new(bounded(vs)?))?;
    let ps=ash::util::read_spv(&mut Cursor::new(bounded(ps)?))?;
    // Explicit isolated profile, not a feature change for production sessions.
    let context=Context::new_profile_retail(Requirements{graphics:true,..Requirements::default()},false,false,true)?;
    let props=unsafe{context.guard.instance.get_physical_device_properties(context.physical)};
    println!("V07 RETAIL_DEVICE vendor={:04x} device={:04x}",props.vendor_id,props.device_id);
    gpu::qualify_retail_raster(&context.guard.instance,context.physical,&context.device_guard.device,context.family,&root,&vs,&ps)?;
    if context.errors.load(Ordering::Relaxed)!=0{return Err("retail raster Vulkan validation errors".into());}
    println!("V07_RETAIL_PIPELINE_CONTROL=PASS variants=6 validation_errors=0 draw=0 runtime_admitted=0");
    Ok(())
}
fn qualify_input_runtime(root:&Path,vs:&Path,ps:&Path)->Result<()>{
    use std::io::Read;
    use crate::vertex_input::{Spec,DrawRequest};
    let read=|path:&Path|->Result<Vec<u8>>{
        let mut bytes=Vec::new();std::fs::File::open(path)?.take(1024*1024+1).read_to_end(&mut bytes)?;
        if bytes.is_empty()||bytes.len()>1024*1024{return Err("input runtime shader size".into());}Ok(bytes)
    };
    let parts=[read(root)?,read(vs)?,read(ps)?];
    let mut shader=Vec::new();for p in &parts{shader.extend((p.len() as u32).to_le_bytes());}
    for p in &parts{shader.extend(p);}
    let spec_words:[u32;21]=[4,2,3,0,12,0,1,8,1,0,0,0,16,1,0,8,28,2,1,0,16];
    let spec=Spec::decode(&spec_words.into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>())?;
    let mut context=Context::new_profile_retail(Requirements{graphics:true,bda:true,..Requirements::default()},true,false,true)?;
    let store=context.buffers.as_mut().ok_or("missing persistent store")?;
    let result=(||->std::result::Result<(),crate::persistent::Error>{
        use crate::persistent::Error;
        let key=gpu::RetailRasterKey::legacy(28,0);
        let pipeline=store.retail_graphics_create_input(&shader,key,Some(spec.clone()))?;
        let mut different=spec.clone();different.bindings[0].stride=16;
        let other=store.retail_graphics_create_input(&shader,key,Some(different))?;
        let image=store.image_create(8,8,28)?;let readback=store.create(256)?;
        let vertices=store.create(60)?;let instances=store.create(24)?;let indices=store.create(16)?;
        let mut vertex_bytes=vec![0u8;12];
        for (x,y) in [(-1f32,-1f32),(0.,-1.),(-1.,1.),(0.,1.)]{
            vertex_bytes.extend(x.to_le_bytes());vertex_bytes.extend(y.to_le_bytes());vertex_bytes.extend([255,0,0,255]);
        }
        let mut instance_bytes=vec![0u8;8];
        for f in [0f32,0.,1.,0.]{instance_bytes.extend(f.to_le_bytes());}
        let index_bytes=[99u16,99,0,1,2,2,1,3].into_iter().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        store.write(vertices,0,&vertex_bytes)?;store.write(instances,0,&instance_bytes)?;store.write(indices,0,&index_bytes)?;
        let mut wire=Vec::new();
        for n in [image,pipeline]{wire.extend(n.to_le_bytes());}
        for n in [6u32,2,2,0,2,0,57,0]{wire.extend(n.to_le_bytes());}
        for n in [indices,0,16]{wire.extend(n.to_le_bytes());}
        for (slot,resource,offset,bytes) in [(0u32,vertices,12u64,48u64),(1,instances,8,16)]{
            wire.extend(slot.to_le_bytes());wire.extend(0u32.to_le_bytes());
            for n in [resource,offset,bytes]{wire.extend(n.to_le_bytes());}
        }
        let req=DrawRequest::decode(&wire).map_err(|_|Error::Invalid)?;
        let mut truncated=wire.clone();truncated.pop();
        if DrawRequest::decode(&truncated).is_ok(){return Err(Error::Backend);}
        let one=u64::from(1f32.to_bits());let clear=[1,image,0,0,one,one];let read=[2,image,readback,0,32,0];
        store.image_batch(&[clear])?;
        let mut bad=req.clone();bad.vertices[0].bytes=47;
        if store.retail_input_draw(&bad).is_ok(){return Err(Error::Backend);}
        let mut bad=req.clone();bad.pipeline=other;
        if store.retail_input_draw(&bad).is_ok(){return Err(Error::Backend);}
        let mut bad=req.clone();bad.first=0;
        if store.retail_input_draw(&bad).is_ok(){return Err(Error::Backend);}
        if store.image_batch(&[[12,image,pipeline,3,0,0]]).is_ok(){return Err(Error::Backend);}
        store.image_batch(&[read])?;
        if store.read(readback,0,256)?.chunks_exact(4).any(|p|p!=[0,0,255,255]){return Err(Error::Backend);}
        store.retail_input_draw(&req)?;store.image_batch(&[read])?;
        if !store.read(readback,0,256)?.chunks_exact(4).enumerate().all(|(i,p)|p==if i%8<4{[255,0,0,255]}else{[0,255,0,255]}){
            return Err(Error::Backend);
        }
        // Non-indexed path uses the first three vertices; only require
        // a real draw, then the indexed oracle independently checks output.
        let mut non=req.clone();non.index=None;non.first=0;non.count=3;non.instances=1;
        store.retail_input_draw(&non)?;
        store.graphics_destroy(other)?;store.graphics_destroy(pipeline)?;store.image_destroy(image)?;
        for id in [vertices,instances,indices,readback]{store.destroy(id)?;}
        Ok(())
    })();
    result.map_err(|e|format!("input runtime control: {e:?}"))?;
    drop(context.buffers.take());
    if context.errors.load(Ordering::Relaxed)!=0{return Err("input runtime Vulkan validation errors".into());}
    println!("P1 INPUT_RUNTIME PASS indexed=1 nonindexed=1 pixels=64 negatives=5 validation_errors=0");
    Ok(())
}
fn qualify_vertex_input(vs:&Path,ps:&Path)->Result<()>{
    use std::io::{Cursor,Read};
    let read=|path:&Path|->Result<Vec<u32>>{
        let mut bytes=Vec::new();
        std::fs::File::open(path)?.take(1024*1024+1).read_to_end(&mut bytes)?;
        if bytes.is_empty()||bytes.len()>1024*1024{return Err("vertex input module size limit".into());}
        Ok(ash::util::read_spv(&mut Cursor::new(bytes))?)
    };
    let vs=read(vs)?;let ps=read(ps)?;
    let context=Context::new_profile_retail(Requirements{graphics:true,..Requirements::default()},false,false,true)?;
    gpu::qualify_vertex_input(&context.guard.instance,context.physical,&context.device_guard.device,context.family,context.queue,&vs,&ps)?;
    if context.errors.load(Ordering::Relaxed)!=0{return Err("vertex input Vulkan validation errors".into());}
    println!("P1 VERTEX_INPUT_QUALIFICATION=PASS validation_errors=0");
    Ok(())
}
fn qualify_general_raster(root:&Path,vs:&Path,ps:&Path,ps2:&Path)->Result<()> {
    use std::io::{Cursor,Read};
    fn bounded(path:&Path)->Result<Vec<u8>>{
        let mut bytes=Vec::new();
        std::fs::File::open(path)?.take(1024*1024+1).read_to_end(&mut bytes)?;
        if bytes.is_empty()||bytes.len()>1024*1024{return Err("general raster module size limit".into());}
        Ok(bytes)
    }
    let root=bounded(root)?;
    let vs=ash::util::read_spv(&mut Cursor::new(bounded(vs)?))?;
    let ps=ash::util::read_spv(&mut Cursor::new(bounded(ps)?))?;
    let ps2=ash::util::read_spv(&mut Cursor::new(bounded(ps2)?))?;
    let context=Context::new_profile_retail(Requirements{graphics:true,..Requirements::default()},false,false,true)?;
    let props=unsafe{context.guard.instance.get_physical_device_properties(context.physical)};
    println!("V07 GENERAL_RASTER_DEVICE vendor={:04x} device={:04x} type={:?}",props.vendor_id,props.device_id,props.device_type);
    gpu::qualify_general_raster(&context.guard.instance,context.physical,&context.device_guard.device,context.family,context.queue,&root,&vs,&ps,&ps2)?;
    if context.errors.load(Ordering::Relaxed)!=0{return Err("general raster Vulkan validation errors".into());}
    println!("V07_GENERAL_RASTER_QUALIFICATION=PASS validation_errors=0");
    Ok(())
}
/// Exercise the production persistent image-batch decoder, resource lookup,
/// package identity, Vulkan recording and timeline retirement on synthetic data.
fn qualify_multi_root_wire(root:&Path,vs:&Path,ps:&Path)->Result<()> {
    use std::io::Read;
    fn bounded(path:&Path)->Result<Vec<u8>>{
        let mut bytes=Vec::new();
        std::fs::File::open(path)?.take(1024*1024+1).read_to_end(&mut bytes)?;
        if bytes.is_empty()||bytes.len()>1024*1024{return Err("wire control module size limit".into());}
        Ok(bytes)
    }
    let parts=[bounded(root)?,bounded(vs)?,bounded(ps)?];
    let mut request=Vec::new();
    for p in &parts{request.extend_from_slice(&(p.len() as u32).to_le_bytes());}
    for p in &parts{request.extend_from_slice(p);}
    let mut context=Context::new_profile_retail(Requirements{graphics:true,bda:true,..Requirements::default()},true,false,true)?;
    let store=context.buffers.as_mut().ok_or("missing persistent store")?;
    let result=(||->std::result::Result<(),crate::persistent::Error>{
        use crate::persistent::Error;
        let key=gpu::RetailRasterKey::legacy(28,0);
        let pipeline=store.retail_graphics_create(&request,key)?;
        // A second exact request must reuse the admitted family, whether
        // originally loaded or compiled. Its handle is independently owned.
        let second=store.retail_graphics_create(&request,key)?;
        if second==pipeline{return Err(Error::Backend);}
        store.graphics_destroy(second)?;
        println!("G07 GRAPHICS_FAMILY_REUSE_CONTROL PASS");
        let srv=store.create(64)?;let cbv=store.create(256)?;let readback=store.create(256)?;
        let target=store.image_create(8,8,28)?;
        let vertices:[f32;16]=[-1.,-1.,0.,1.,3.,-1.,0.,1.,-1.,3.,0.,1.,1.,0.,0.,1.];
        let tint:[f32;4]=[-1.,1.,0.,0.];
        let bytes=|v:&[f32]|v.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
        store.write(srv,0,&bytes(&vertices))?;store.write(cbv,0,&bytes(&tint))?;
        let one=u64::from(1f32.to_bits());
        let clear=[1,target,0,0,one,one];
        let read=[2,target,readback,0,32,0];
        let a=[11,target,pipeline,0,srv,0];
        let b=[11,target,pipeline,1,cbv,0];
        let draw=[12,target,pipeline,3,0,2];
        store.image_batch(&[clear])?;
        let mut missing=draw;missing[5]=1;
        let mut bad_offset=b;bad_offset[5]=4;
        let mut bad_count=draw;bad_count[5]=3;
        let negatives=[vec![draw],vec![a,missing],vec![a,a,draw],vec![a,b,bad_count],vec![a,bad_offset,draw],vec![a,b]];
        for rows in &negatives{
            if store.image_batch(rows).is_ok(){return Err(Error::Backend);}
        }
        store.image_batch(&[read])?;
        if store.read(readback,0,256)?.chunks_exact(4).any(|p|p!=[0,0,255,255]){
            return Err(Error::Backend);
        }
        store.image_batch(&[a,b,draw,read])?;
        if store.read(readback,0,256)?.chunks_exact(4).any(|p|p!=[0,255,0,255]){
            return Err(Error::Backend);
        }
        // A copy in the same ordered batch changes the next draw's CBV.
        // No host read or implicit submit is allowed between copy and draw.
        let staging=store.create(256)?;
        store.write(staging,0,&bytes(&[-1.,0.,1.,0.]))?;
        let image_row=|r:[u64;6]|[21,r[0],r[1],r[2],r[3],r[4],r[5]];
        let copy=[16,staging,0,cbv,0,16,0];
        let barrier=[60,0,0,0,0,0,0];
        let malformed=[image_row(a),barrier,image_row(b),image_row(draw)];
        if store.ordered_batch(&malformed).is_ok(){return Err(Error::Backend);}
        store.ordered_batch(&[copy,barrier,image_row(a),image_row(b),image_row(draw),image_row(read)])?;
        if store.read(readback,0,256)?.chunks_exact(4).any(|p|p!=[0,0,255,255]){
            return Err(Error::Backend);
        }
        println!("V07 MULTI_ROOT_ORDERED PASS copies=1 draws=1 pixels=64 split_rejected=1");
        store.graphics_destroy(pipeline)?;store.image_destroy(target)?;
        store.destroy(srv)?;store.destroy(cbv)?;store.destroy(readback)?;store.destroy(staging)?;
        Ok(())
    })();
    result.map_err(|e|format!("multi-root wire control: {e:?}"))?;
    drop(context.buffers.take());
    if context.errors.load(Ordering::Relaxed)!=0{return Err("multi-root wire Vulkan validation errors".into());}
    println!("V07 MULTI_ROOT_WIRE PASS draws=1 pixels=64 negatives=6 validation_errors=0");
    Ok(())
}
fn qualify_descriptor_free_wire(root:&Path,vs:&Path,ps:&Path,instanced:bool)->Result<()> {
    use std::io::Read;
    let read=|path:&Path|->Result<Vec<u8>>{
        let mut bytes=Vec::new();
        std::fs::File::open(path)?.take(1024*1024+1).read_to_end(&mut bytes)?;
        if bytes.is_empty()||bytes.len()>1024*1024{return Err("descriptor-free control input size".into());}
        Ok(bytes)
    };
    let parts=[read(root)?,read(vs)?,read(ps)?];
    let mut request=Vec::new();
    for p in &parts{request.extend_from_slice(&(p.len() as u32).to_le_bytes());}
    for p in &parts{request.extend_from_slice(p);}
    let mut context=Context::new_profile_retail(Requirements{graphics:true,bda:true,..Requirements::default()},true,false,true)?;
    let store=context.buffers.as_mut().ok_or("missing persistent store")?;
    let result=(||->std::result::Result<(),crate::persistent::Error>{
        use crate::persistent::Error;
        let pipeline=store.retail_graphics_create(&request,gpu::RetailRasterKey::legacy(28,0))?;
        let image=store.image_create(8,8,28)?;let buf=store.create(256)?;
        let draw=[12,image,pipeline,if instanced{6|(2u64<<32)}else{3},0,0];
        let read=[2,image,buf,0,32,0];
        let one=u64::from(1f32.to_bits());
        let clear=[1,image,0,0,one,one];
        store.image_batch(&[clear])?;
        let mut wrong=draw;wrong[5]=1;
        if store.image_batch(&[wrong]).is_ok()||store.image_batch(&[[11,image,pipeline,0,buf,0],draw]).is_ok(){
            return Err(Error::Backend);
        }
        if instanced{
            let mut over=draw;over[3]=6|(1048576u64<<32);
            let mut zero=draw;zero[3]=2u64<<32;
            let mut overflow=draw;overflow[4]=u64::from(u32::MAX);
            if store.image_batch(&[clear,over]).is_ok()||store.image_batch(&[zero]).is_ok()||
               store.image_batch(&[overflow]).is_ok(){return Err(Error::Backend);}
            store.image_batch(&[read])?;
            if store.read(buf,0,256)?.chunks_exact(4).any(|p|p!=[0,0,255,255]){
                return Err(Error::Backend);
            }
            // One legacy instance draws the left half only; the two-instance
            // packet must draw both halves with distinct InstanceIndex values.
            let mut single=draw;single[3]=6;
            store.image_batch(&[single,read])?;
            let check=|bytes:Vec<u8>,two:bool|bytes.chunks_exact(4).enumerate().all(|(i,p)|
                p==if i%8<4{[255,0,0,255]}else if two{[0,255,0,255]}else{[0,0,255,255]});
            if !check(store.read(buf,0,256)?,false){return Err(Error::Backend);}
            store.image_batch(&[clear,draw,read])?;
            if !check(store.read(buf,0,256)?,true){return Err(Error::Backend);}
            let row=|r:[u64;6]|[21,r[0],r[1],r[2],r[3],r[4],r[5]];
            store.ordered_batch(&[row(clear),[60,0,0,0,0,0,0],row(draw),row(read)])?;
            if !check(store.read(buf,0,256)?,true){return Err(Error::Backend);}
        }else{
            store.image_batch(&[draw,read])?;
            if store.read(buf,0,256)?.chunks_exact(4).any(|p|p!=[255,0,0,255]){
                return Err(Error::Backend);
            }
            // Real normalized indexed rendering with no vertex attributes.
            // Prefix indices are skipped; a negative base maps 1,2,3 to
            // 0,1,2. Check both bounds rejection and actual image output.
            use crate::vertex_input::{DrawRequest,IndexView};
            let indices=store.create(8)?;
            store.write(indices,0,&[99,0,1,0,2,0,3,0])?;
            let mut indexed=DrawRequest{image,pipeline,count:3,instances:1,first:1,
                base_vertex:-1,first_instance:0,index:Some(IndexView{resource:indices,offset:0,bytes:8,dxgi:57}),
                vertices:vec![],roots:vec![]};
            let state=crate::graphics_state::DrawState{viewport:[0.,0.,8.,8.,0.,1.],scissor:[0,0,8,8]};
            store.image_batch(&[clear])?;
            indexed.index.as_mut().ok_or(Error::Invalid)?.bytes=6;
            if store.retail_draw_tables(&indexed,None,&[],Some(state),&[]).is_ok(){return Err(Error::Backend);}
            indexed.index.as_mut().ok_or(Error::Invalid)?.bytes=8;
            indexed.base_vertex=-2;
            if store.retail_draw_tables(&indexed,None,&[],Some(state),&[]).is_ok(){return Err(Error::Backend);}
            store.image_batch(&[read])?;
            if store.read(buf,0,256)?.chunks_exact(4).any(|p|p!=[0,0,255,255]){
                return Err(Error::Backend);
            }
            indexed.base_vertex=-1;
            store.retail_draw_tables(&indexed,None,&[],Some(state),&[])?;
            store.image_batch(&[read])?;
            if store.read(buf,0,256)?.chunks_exact(4).any(|p|p!=[255,0,0,255]){
                return Err(Error::Backend);
            }
            store.destroy(indices)?;
            println!("P1 ZERO_ATTRIBUTE_INDEXED PASS draws=1 pixels=64 negatives=2");
        }
        store.graphics_destroy(pipeline)?;store.image_destroy(image)?;store.destroy(buf)?;
        Ok(())
    })();
    result.map_err(|e|format!("descriptor-free wire control: {e:?}"))?;
    drop(context.buffers.take());
    if context.errors.load(Ordering::Relaxed)!=0{return Err("descriptor-free wire validation errors".into());}
    if instanced{
        println!("P1 INSTANCED_WIRE PASS draws=3 pixels=192 negatives=5 validation_errors=0");
    }else{
        println!("G07 DESCRIPTOR_FREE_WIRE PASS draws=1 pixels=64 negatives=2 validation_errors=0");
    }
    Ok(())
}
// Synthetic, exact JIT request; not a console shader translator test.
fn qualify_integer_wire(root:&Path,vs:&Path,ps:&Path,signed:bool)->Result<()>{
    use std::io::Read;
    let read=|path:&Path|->Result<Vec<u8>>{
        let mut bytes=Vec::new();
        std::fs::File::open(path)?.take(1024*1024+1).read_to_end(&mut bytes)?;
        if bytes.is_empty()||bytes.len()>1024*1024{return Err("integer control input size".into());}
        Ok(bytes)
    };
    let parts=[read(root)?,read(vs)?,read(ps)?];
    let mut request=Vec::new();
    for p in &parts{request.extend_from_slice(&(p.len() as u32).to_le_bytes());}
    for p in &parts{request.extend_from_slice(p);}
    let mut context=Context::new_profile_retail(Requirements{graphics:true,bda:true,..Requirements::default()},true,false,true)?;
    let store=context.buffers.as_mut().ok_or("missing persistent store")?;
    let result=(||->std::result::Result<(),crate::persistent::Error>{
        use crate::persistent::Error;
        let mut draws=0;
        for (format,channels) in if signed{[(43,1u64),(18,2)]}else{[(42,1),(17,2)]}{
            let key=gpu::RetailRasterKey::legacy(format,0);
            let pipeline=store.retail_graphics_create(&request,key)?;
            let image=store.image_create_with_usage(8,8,format,5,None)?;
            let n=64*channels*4;
            let buf=store.create(n)?;
            store.image_batch(&[[12,image,pipeline,3,0,0],[2,image,buf,0,8*channels*4,0]])?;
            let value=if signed{-7i32}else{7};
            if store.read(buf,0,n as usize)?.chunks_exact(4).any(|p|p!=value.to_le_bytes()){
                return Err(Error::Backend);
            }
            let mut blend=key;blend.blend=Some([2,1,1,2,1,1]);
            if store.retail_graphics_create(&request,blend).is_ok()||
               store.retail_graphics_create(&request,gpu::RetailRasterKey::legacy(28,0)).is_ok()||
               store.retail_graphics_create(&request,gpu::RetailRasterKey::legacy(if signed{42}else{43},0)).is_ok(){
                return Err(Error::Backend);
            }
            store.graphics_destroy(pipeline)?;store.image_destroy(image)?;store.destroy(buf)?;
            draws+=1;
        }
        if draws!=2{return Err(Error::Backend);}
        Ok(())
    })();
    result.map_err(|e|format!("integer raster wire control: {e:?}"))?;
    drop(context.buffers.take());
    if context.errors.load(Ordering::Relaxed)!=0{return Err("integer raster wire validation errors".into());}
    println!("P1 INTEGER_RASTER_WIRE PASS signed={} draws=2 pixels=128 negatives=6 validation_errors=0",u32::from(signed));
    Ok(())
}
fn run() -> Result<()> {
    let args:Vec<_>=std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag,root,vs,ps] if flag=="--input-runtime-control"=>qualify_input_runtime(Path::new(root),Path::new(vs),Path::new(ps)),
        [flag,vs,ps] if flag=="--vertex-input-control"=>qualify_vertex_input(Path::new(vs),Path::new(ps)),
        [flag,root,vs,ps,ps2] if flag=="--general-raster-control"=>qualify_general_raster(Path::new(root),Path::new(vs),Path::new(ps),Path::new(ps2)),
        [flag,root,vs,ps] if flag=="--multi-root-wire-control"=>qualify_multi_root_wire(Path::new(root),Path::new(vs),Path::new(ps)),
        [flag,root,vs,ps] if flag=="--descriptor-free-wire-control"=>qualify_descriptor_free_wire(Path::new(root),Path::new(vs),Path::new(ps),false),
        [flag,root,vs,ps] if flag=="--instanced-wire-control"=>qualify_descriptor_free_wire(Path::new(root),Path::new(vs),Path::new(ps),true),
        [flag,root,vs,ps,kind] if flag=="--integer-wire-control"=>{
            let signed=match kind.to_str(){Some("signed")=>true,Some("unsigned")=>false,_=>return Err("invalid integer class".into())};
            qualify_integer_wire(Path::new(root),Path::new(vs),Path::new(ps),signed)
        },
        [flag,root,vs,ps] if flag=="--retail-raster-pipelines"=>qualify_retail_raster(Path::new(root),Path::new(vs),Path::new(ps)),
        []=>probe(None,false,None),
        [flag] if flag=="--recycle"=>probe(None,true,None),
        [flag,module] if flag=="--translated-sampler"=>{
            probe(None,false,Some((Path::new(module),32,false,2)))
        },
        [flag,module] if flag=="--translated-image"=>{
            probe(None,false,Some((Path::new(module),32,false,1)))
        },
        [flag,module,wave,abi] if flag=="--translated-wave"=>{
            let wave=match wave.to_str(){Some("32")=>32,Some("64")=>64,_=>return Err("expected wave 32 or 64".into())};
            let tail=match abi.to_str(){Some("full")=>false,Some("tail")=>true,_=>return Err("expected full or tail ABI".into())};
            probe(None,false,Some((Path::new(module),wave,tail,0)))
        },
        [flag,dir] if flag=="--emit-spirv"=>{
            let dir=Path::new(dir); std::fs::create_dir_all(dir)?;
            for (name,word) in [("add5",0x80008500),("sub1",0x8000c100)] {
                let program=shader::ScalarAdd::decode(&[word,shader::END])?;
                std::fs::write(dir.join(format!("{name}.spv")),shader::bytes(&program.spirv()))?;
            }
            Ok(())
        },
        [flag,path] if flag=="--write-fixture"=>{std::fs::write(path,runtime::fixture())?;Ok(())},
        [flag,dir] if flag=="--foundation"=>probe(Some((Path::new(dir),&runtime::fixture())),false,None),
        [flag,input,output] if flag=="--lower-command-stream"=>{
            let input=read_command_stream(Path::new(input))?;
            let lowered=wormhole_vulkan::commands::lower(&input)?;
            std::fs::write(output,&lowered.wire)?;
            println!("V04 LOWER PASS {}",lowered.stats);
            Ok(())
        },
        [flag,dir,path] if flag=="--command-stream"=>{
            let input=read_command_stream(Path::new(path))?;
            let lowered=wormhole_vulkan::commands::lower(&input)?;
            probe(Some((Path::new(dir),&lowered.wire)),false,None)?;
            println!("V04 COMMAND PASS {}",lowered.stats);
            Ok(())
        },
        [flag,dir,path] if flag=="--heap-bridge"=>{
            use std::io::Read;
            let mut input=Vec::new();
            std::fs::File::open(path)?.take((wormhole_vulkan::heap_bridge::MAX_INPUT+1) as u64).read_to_end(&mut input)?;
            let wire=wormhole_vulkan::heap_bridge::lower(&input)?;
            probe(Some((Path::new(dir),&wire)),false,None)?;
            println!("V02 HEAP BRIDGE PASS scope=reviewed_default_buffer_subset");
            Ok(())
        },
        [flag,dir,path] if flag=="--foundation"=>{
            if std::fs::metadata(path)?.len()>8204 { return Err("wire fixture exceeds size limit".into()); }
            let wire=std::fs::read(path)?;
            probe(Some((Path::new(dir),&wire)),false,None)
        },
        _=>Err("usage: wormhole-vulkan [--multi-root-wire-control ROOT VS PS | --general-raster-control ROOT VS PS PS2 | --retail-raster-pipelines ROOT VS PS | --command-stream SHADER_DIR INPUT | --lower-command-stream INPUT OUTPUT | --translated-sampler MODULE | --translated-image MODULE | --translated-wave MODULE 32|64 full|tail | --recycle | --emit-spirv DIR | --write-fixture FILE | --foundation SHADER_DIR [WIRE_FILE] | --heap-bridge SHADER_DIR INPUT]".into()),
    }
}
pub fn cli_main() {
    if let Err(error) = run() {
        eprintln!("V01 FAIL: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_hardware_selector_syntax() {
        assert_eq!(parse_device_id("10de:28e1").unwrap(),(0x10de,0x28e1));
        assert_eq!(parse_device_id("10DE:28E1").unwrap(),(0x10de,0x28e1));
        for s in ["", "10de", "0x10de:28e1", "10de:28e1:0000", "10de:28e", "zzzz:0001"] {
            assert!(parse_device_id(s).is_err());
        }
    }
    #[test]
    fn rejects_missing_required_capabilities() {
        let supported = RequiredFeatures {
            api_version: vk::API_VERSION_1_3,
            timeline: true,
            synchronization2: true,
            dynamic_rendering: true,
        };
        assert!(supported.supported());
        assert!(!RequiredFeatures { api_version: vk::API_VERSION_1_2, ..supported }.supported());
        assert!(!RequiredFeatures { timeline: false, ..supported }.supported());
        assert!(!RequiredFeatures { synchronization2: false, ..supported }.supported());
        assert!(!RequiredFeatures { dynamic_rendering: false, ..supported }.supported());
    }
}
