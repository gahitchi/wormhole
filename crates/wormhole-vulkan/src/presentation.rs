// SPDX-License-Identifier: GPL-3.0-only
//! Opt-in, fixed-extent native Xlib WSI presentation. No Windows graphics API.
use ash::{vk,Device,Instance,Entry};
use std::ffi::{c_void,c_char,c_int,c_uint,c_ulong};
type Result<T>=std::result::Result<T,Box<dyn std::error::Error>>;
type Display=*mut c_void;
struct Window{
    _lib:libloading::Library,display:usize,id:c_ulong,
    destroy:unsafe extern "C" fn(Display,c_ulong)->c_int,
    close:unsafe extern "C" fn(Display)->c_int,
}
impl Window{
    fn new(width:u32,height:u32)->Result<Self>{unsafe{
        let lib=libloading::Library::new("libX11.so.6")?;
        let init=*lib.get::<unsafe extern "C" fn()->c_int>(b"XInitThreads\0")?;
        let open=*lib.get::<unsafe extern "C" fn(*const c_char)->Display>(b"XOpenDisplay\0")?;
        let root=*lib.get::<unsafe extern "C" fn(Display)->c_ulong>(b"XDefaultRootWindow\0")?;
        let create=*lib.get::<unsafe extern "C" fn(Display,c_ulong,c_int,c_int,c_uint,c_uint,c_uint,c_ulong,c_ulong)->c_ulong>(b"XCreateSimpleWindow\0")?;
        let map=*lib.get::<unsafe extern "C" fn(Display,c_ulong)->c_int>(b"XMapWindow\0")?;
        let sync=*lib.get::<unsafe extern "C" fn(Display,c_int)->c_int>(b"XSync\0")?;
        let destroy=*lib.get::<unsafe extern "C" fn(Display,c_ulong)->c_int>(b"XDestroyWindow\0")?;
        let close=*lib.get::<unsafe extern "C" fn(Display)->c_int>(b"XCloseDisplay\0")?;
        if init()==0{return Err("Xlib thread initialization failed".into());}
        let display=open(std::ptr::null());
        if display.is_null(){return Err("X display unavailable".into());}
        let id=create(display,root(display),0,0,width,height,0,0,0);
        if id==0{close(display);return Err("X window creation failed".into());}
        let window=Self{_lib:lib,display:display as usize,id,destroy,close};
        map(display,id);sync(display,0);
        Ok(window)
    }}
}
impl Drop for Window{fn drop(&mut self){unsafe{(self.destroy)(self.display as Display,self.id);(self.close)(self.display as Display);}}}
#[derive(Clone)]
pub(crate) struct Loaders{
    surface:ash::khr::surface::Instance,xlib:ash::khr::xlib_surface::Instance,chain:ash::khr::swapchain::Device,
}
impl Loaders{pub(crate) fn new(entry:&Entry,instance:&Instance,device:&Device)->Self{Self{
    surface:ash::khr::surface::Instance::new(entry,instance),xlib:ash::khr::xlib_surface::Instance::new(entry,instance),
    chain:ash::khr::swapchain::Device::new(instance,device)}}}
pub(crate) struct Presenter{
    loaders:Loaders,device:Device,_window:Window,surface:vk::SurfaceKHR,chain:vk::SwapchainKHR,
    fence:vk::Fence,acquired:vk::Semaphore,finished:Vec<vk::Semaphore>,images:Vec<vk::Image>,seen:Vec<bool>,pub(crate) width:u32,pub(crate) height:u32,frames:u64,
}
impl Presenter{
    pub(crate) fn new(loaders:Loaders,instance:&Instance,device:&Device,physical:vk::PhysicalDevice,family:u32,width:u32,height:u32)->Result<Self>{
        let window=Window::new(width,height)?;
        let surface=unsafe{loaders.xlib.create_xlib_surface(&vk::XlibSurfaceCreateInfoKHR::default().dpy(window.display as *mut vk::Display).window(window.id),None)?};
        let mut p=Self{loaders,device:device.clone(),_window:window,surface,chain:vk::SwapchainKHR::null(),fence:vk::Fence::null(),acquired:vk::Semaphore::null(),finished:vec![],images:vec![],seen:vec![],width,height,frames:0};
        unsafe{
            if !p.loaders.surface.get_physical_device_surface_support(physical,family,surface)?{return Err("selected graphics queue cannot present".into());}
            let caps=p.loaders.surface.get_physical_device_surface_capabilities(physical,surface)?;
            let extent=vk::Extent2D{width,height};
            if (caps.current_extent.width!=u32::MAX&&caps.current_extent!=extent)||
                width<caps.min_image_extent.width||height<caps.min_image_extent.height||width>caps.max_image_extent.width||height>caps.max_image_extent.height||
                !caps.supported_usage_flags.contains(vk::ImageUsageFlags::TRANSFER_DST){return Err("unsupported fixed WSI extent/usage".into());}
            let formats=p.loaders.surface.get_physical_device_surface_formats(physical,surface)?;
            let format=formats.into_iter().find(|f|matches!(f.format,vk::Format::R8G8B8A8_UNORM|vk::Format::B8G8R8A8_UNORM)&&f.color_space==vk::ColorSpaceKHR::SRGB_NONLINEAR).ok_or("no compatible UNORM WSI format")?;
            let src=instance.get_physical_device_format_properties(physical,vk::Format::R8G8B8A8_UNORM).optimal_tiling_features;
            let dst=instance.get_physical_device_format_properties(physical,format.format).optimal_tiling_features;
            if !src.contains(vk::FormatFeatureFlags::BLIT_SRC)||!dst.contains(vk::FormatFeatureFlags::BLIT_DST){return Err("WSI blit unsupported".into());}
            let alpha=[vk::CompositeAlphaFlagsKHR::OPAQUE,vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,vk::CompositeAlphaFlagsKHR::INHERIT]
                .into_iter().find(|x|caps.supported_composite_alpha.contains(*x)).ok_or("no composite alpha")?;
            let count=caps.min_image_count.max(2);
            if caps.max_image_count!=0&&count>caps.max_image_count{return Err("no double-buffered swapchain".into());}
            p.chain=p.loaders.chain.create_swapchain(&vk::SwapchainCreateInfoKHR::default().surface(surface).min_image_count(count)
                .image_format(format.format).image_color_space(format.color_space).image_extent(extent).image_array_layers(1)
                .image_usage(vk::ImageUsageFlags::TRANSFER_DST).image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                .pre_transform(caps.current_transform).composite_alpha(alpha).present_mode(vk::PresentModeKHR::FIFO).clipped(true),None)?;
            p.images=p.loaders.chain.get_swapchain_images(p.chain)?;
            p.seen=vec![false;p.images.len()];
            p.fence=device.create_fence(&vk::FenceCreateInfo::default(),None)?;
            p.acquired=device.create_semaphore(&vk::SemaphoreCreateInfo::default(),None)?;
            for _ in &p.images{p.finished.push(device.create_semaphore(&vk::SemaphoreCreateInfo::default(),None)?);}
        }
        println!("V06S SWAPCHAIN images={} extent={}x{}",p.images.len(),width,height);
        Ok(p)
    }
    pub(crate) fn acquire(&mut self)->Result<(u32,vk::Image,vk::ImageLayout,vk::Semaphore,vk::Semaphore)>{
        unsafe{
            self.device.reset_fences(&[self.fence])?;
            let (index,suboptimal)=self.loaders.chain.acquire_next_image(self.chain,30_000_000_000,self.acquired,self.fence)?;
            self.device.wait_for_fences(&[self.fence],true,30_000_000_000)?;
            if suboptimal{return Err("swapchain suboptimal; resize unsupported".into());}
            let i=index as usize;let image=*self.images.get(i).ok_or("invalid swapchain index")?;
            Ok((index,image,if self.seen[i]{vk::ImageLayout::PRESENT_SRC_KHR}else{vk::ImageLayout::UNDEFINED},self.acquired,self.finished[i]))
        }
    }
    pub(crate) fn present(&mut self,queue:vk::Queue,index:u32,token:u64)->Result<()>{
        unsafe{
            let chains=[self.chain];let indices=[index];let waits=[self.finished[index as usize]];
            let suboptimal=self.loaders.chain.queue_present(queue,&vk::PresentInfoKHR::default().swapchains(&chains).image_indices(&indices).wait_semaphores(&waits))?;
            self.device.queue_wait_idle(queue)?;
            if suboptimal{return Err("swapchain suboptimal; resize unsupported".into());}
        }
        self.seen[index as usize]=true;self.frames=self.frames.checked_add(1).ok_or("frame count overflow")?;
        println!("V06S PRESENT PASS frame={} token={token}",self.frames);
        Ok(())
    }
}
impl Drop for Presenter{fn drop(&mut self){unsafe{
    let _=self.device.device_wait_idle();
    for &semaphore in &self.finished{self.device.destroy_semaphore(semaphore,None);}
    if self.acquired!=vk::Semaphore::null(){self.device.destroy_semaphore(self.acquired,None);}
    if self.fence!=vk::Fence::null(){self.device.destroy_fence(self.fence,None);}
    if self.chain!=vk::SwapchainKHR::null(){self.loaders.chain.destroy_swapchain(self.chain,None);}
    self.loaders.surface.destroy_surface(self.surface,None);
}}}
