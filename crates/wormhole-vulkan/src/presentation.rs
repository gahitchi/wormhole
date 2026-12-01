// SPDX-License-Identifier: GPL-3.0-only
//! Native Xlib WSI: fixed baseline and opt-in dynamic swapchain generations.
use ash::{vk,Device,Instance,Entry};
use std::ffi::{c_void,c_char,c_int,c_uint,c_ulong};
type Result<T>=std::result::Result<T,Box<dyn std::error::Error>>;
type Display=*mut c_void;
struct Window{
    _lib:libloading::Library,display:usize,id:c_ulong,
    destroy:unsafe extern "C" fn(Display,c_ulong)->c_int,
    close:unsafe extern "C" fn(Display)->c_int,
    unmap:unsafe extern "C" fn(Display,c_ulong)->c_int,
    resize:unsafe extern "C" fn(Display,c_ulong,c_uint,c_uint)->c_int,
    sync:unsafe extern "C" fn(Display,c_int)->c_int,
    geometry:unsafe extern "C" fn(Display,c_ulong,*mut c_ulong,*mut c_int,*mut c_int,*mut c_uint,*mut c_uint,*mut c_uint,*mut c_uint)->c_int,
    check_event:unsafe extern "C" fn(Display,c_ulong,c_int,*mut XEvent)->c_int,
    wm_protocols:c_ulong,wm_delete:c_ulong,
}
// Xlib's XEvent union has 24 native longs; use only ClientMessage.
#[repr(C)]
#[derive(Clone,Copy)]
struct ClientMessage{
    kind:c_int,serial:c_ulong,send_event:c_int,display:Display,window:c_ulong,
    message_type:c_ulong,format:c_int,data:[std::ffi::c_long;5],
}
#[repr(C)]
union XEvent{padding:[std::ffi::c_long;24],client:ClientMessage}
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
        let unmap=*lib.get::<unsafe extern "C" fn(Display,c_ulong)->c_int>(b"XUnmapWindow\0")?;
        let resize=*lib.get::<unsafe extern "C" fn(Display,c_ulong,c_uint,c_uint)->c_int>(b"XResizeWindow\0")?;
        let geometry=*lib.get::<unsafe extern "C" fn(Display,c_ulong,*mut c_ulong,*mut c_int,*mut c_int,*mut c_uint,*mut c_uint,*mut c_uint,*mut c_uint)->c_int>(b"XGetGeometry\0")?;
        let check_event=*lib.get::<unsafe extern "C" fn(Display,c_ulong,c_int,*mut XEvent)->c_int>(b"XCheckTypedWindowEvent\0")?;
        let atom=*lib.get::<unsafe extern "C" fn(Display,*const c_char,c_int)->c_ulong>(b"XInternAtom\0")?;
        let set_protocol=*lib.get::<unsafe extern "C" fn(Display,c_ulong,*mut c_ulong,c_int)->c_int>(b"XSetWMProtocols\0")?;
        let set_name=*lib.get::<unsafe extern "C" fn(Display,c_ulong,*const c_char)->c_int>(b"XStoreName\0")?;
        if init()==0{return Err("Xlib thread initialization failed".into());}
        let display=open(std::ptr::null());
        if display.is_null(){return Err("X display unavailable".into());}
        let id=create(display,root(display),0,0,width,height,0,0,0);
        if id==0{close(display);return Err("X window creation failed".into());}
        let wm_protocols=atom(display,c"WM_PROTOCOLS".as_ptr(),0);
        let wm_delete=atom(display,c"WM_DELETE_WINDOW".as_ptr(),0);
        let window=Self{_lib:lib,display:display as usize,id,destroy,close,unmap,resize,sync,geometry,check_event,wm_protocols,wm_delete};
        let mut protocol=wm_delete;
        if wm_protocols==0||wm_delete==0||set_protocol(display,id,&mut protocol,1)==0{return Err("X11 WM protocol setup failed".into());}
        set_name(display,id,c"Wormhole Native Vulkan".as_ptr());
        map(display,id);sync(display,0);
        Ok(window)
    }}
    fn hide(&self){unsafe{(self.unmap)(self.display as Display,self.id);(self.sync)(self.display as Display,0);}}
    fn resize(&self,width:u32,height:u32){unsafe{
        (self.resize)(self.display as Display,self.id,width,height);
        (self.sync)(self.display as Display,0);
    }}
    fn extent(&self)->Result<vk::Extent2D>{unsafe{
        let(mut root,mut x,mut y,mut w,mut h,mut border,mut depth)=(0,0,0,0,0,0,0);
        if (self.geometry)(self.display as Display,self.id,&mut root,&mut x,&mut y,&mut w,&mut h,&mut border,&mut depth)==0||w==0||h==0{return Err("X11 window has no drawable extent".into());}
        Ok(vk::Extent2D{width:w,height:h})
    }}
    fn close_requested(&self)->bool{unsafe{
        let mut event=XEvent{padding:[0;24]};
        while (self.check_event)(self.display as Display,self.id,33,&mut event)!=0{
            let m=event.client;
            if m.kind==33&&m.window==self.id&&m.message_type==self.wm_protocols&&m.format==32&&m.data[0] as c_ulong==self.wm_delete{return true;}
        }
        false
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
    instance:Instance,physical:vk::PhysicalDevice,family:u32,source_extent:vk::Extent2D,dynamic:bool,dirty:bool,closed:bool,generation:u64,
}
impl Presenter{
    pub(crate) fn new(loaders:Loaders,instance:&Instance,device:&Device,physical:vk::PhysicalDevice,family:u32,width:u32,height:u32)->Result<Self>{
        let window=Window::new(width,height)?;
        let surface=unsafe{loaders.xlib.create_xlib_surface(&vk::XlibSurfaceCreateInfoKHR::default().dpy(window.display as *mut vk::Display).window(window.id),None)?};
        let extent=vk::Extent2D{width,height};
        let dynamic=std::env::var("WORMHOLE_NATIVE_DYNAMIC_PRESENT").as_deref()==Ok("1");
        let mut p=Self{loaders,device:device.clone(),_window:window,surface,chain:vk::SwapchainKHR::null(),fence:vk::Fence::null(),acquired:vk::Semaphore::null(),finished:vec![],images:vec![],seen:vec![],width,height,frames:0,instance:instance.clone(),physical,family,source_extent:extent,dynamic,dirty:false,closed:false,generation:0};
        let initial=if dynamic{p.drawable_extent()?}else{extent};
        p.create_chain(initial)?;
        if dynamic{println!("MVP WSI WINDOW id={}",p._window.id);}
        Ok(p)
    }
    fn create_chain(&mut self,extent:vk::Extent2D)->Result<()>{
        let p=self;
        let (surface,physical,family)=(p.surface,p.physical,p.family);
        let (width,height)=(extent.width,extent.height);
        let device=&p.device;let instance=&p.instance;
        unsafe{
            if !p.loaders.surface.get_physical_device_surface_support(physical,family,surface)?{return Err("selected graphics queue cannot present".into());}
            let caps=p.loaders.surface.get_physical_device_surface_capabilities(physical,surface)?;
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
        p.width=width;p.height=height;p.dirty=false;
        p.generation=p.generation.checked_add(1).ok_or("swapchain generation overflow")?;
        println!("V06S SWAPCHAIN images={} extent={}x{}",p.images.len(),width,height);
        if p.dynamic{println!("MVP WSI GENERATION id={} extent={}x{}",p.generation,width,height);}
        Ok(())
    }
    fn destroy_chain(&mut self){unsafe{
        for semaphore in self.finished.drain(..){self.device.destroy_semaphore(semaphore,None);}
        if self.acquired!=vk::Semaphore::null(){self.device.destroy_semaphore(self.acquired,None);self.acquired=vk::Semaphore::null();}
        if self.fence!=vk::Fence::null(){self.device.destroy_fence(self.fence,None);self.fence=vk::Fence::null();}
        if self.chain!=vk::SwapchainKHR::null(){self.loaders.chain.destroy_swapchain(self.chain,None);self.chain=vk::SwapchainKHR::null();}
        self.images.clear();self.seen.clear();
    }}
    fn rebuild(&mut self,extent:vk::Extent2D)->Result<()>{
        // Deliberate coarse barrier for MVP lifetime correctness.
        unsafe{self.device.device_wait_idle()?;}
        self.destroy_chain();
        self.create_chain(extent)
    }
    fn drawable_extent(&self)->Result<vk::Extent2D>{
        let caps=unsafe{self.loaders.surface.get_physical_device_surface_capabilities(self.physical,self.surface)?};
        let extent=if caps.current_extent.width!=u32::MAX{caps.current_extent}else{self._window.extent()?};
        if extent.width==0||extent.height==0{return Err("zero drawable extent".into());}
        Ok(extent)
    }
    pub(crate) fn dynamic(&self)->bool{self.dynamic}
    pub(crate) fn prepare(&mut self,width:u32,height:u32)->Result<bool>{
        if !self.dynamic{return Ok(true);}
        if self.closed{return Ok(false);}
        if self._window.close_requested(){
            unsafe{self.device.device_wait_idle()?;}
            self.destroy_chain();self._window.hide();self.closed=true;
            println!("MVP WSI CLOSE frame={} generation={}",self.frames,self.generation);
            return Ok(false);
        }
        let source=vk::Extent2D{width,height};
        if source!=self.source_extent{
            self._window.resize(width,height);self.source_extent=source;
        }
        let extent=self.drawable_extent()?;
        if self.dirty||extent.width!=self.width||extent.height!=self.height{self.rebuild(extent)?;}
        Ok(true)
    }
    pub(crate) fn acquire(&mut self)->Result<(u32,vk::Image,vk::ImageLayout,vk::Semaphore,vk::Semaphore)>{
        unsafe{
            self.device.reset_fences(&[self.fence])?;
            let (index,suboptimal)=match self.loaders.chain.acquire_next_image(self.chain,30_000_000_000,self.acquired,self.fence){
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) if self.dynamic=>{
                    let extent=self.drawable_extent()?;self.rebuild(extent)?;
                    self.loaders.chain.acquire_next_image(self.chain,30_000_000_000,self.acquired,self.fence)?
                },other=>other?,
            };
            self.device.wait_for_fences(&[self.fence],true,30_000_000_000)?;
            if suboptimal{if !self.dynamic{return Err("swapchain suboptimal; resize unsupported".into());}self.dirty=true;}
            let i=index as usize;let image=*self.images.get(i).ok_or("invalid swapchain index")?;
            Ok((index,image,if self.seen[i]{vk::ImageLayout::PRESENT_SRC_KHR}else{vk::ImageLayout::UNDEFINED},self.acquired,self.finished[i]))
        }
    }
    pub(crate) fn present(&mut self,queue:vk::Queue,index:u32,token:u64)->Result<bool>{
        unsafe{
            let chains=[self.chain];let indices=[index];let waits=[self.finished[index as usize]];
            let presented=self.loaders.chain.queue_present(queue,&vk::PresentInfoKHR::default().swapchains(&chains).image_indices(&indices).wait_semaphores(&waits));
            self.device.queue_wait_idle(queue)?;
            let suboptimal=match presented{
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) if self.dynamic=>{self.dirty=true;return Ok(false);},
                other=>other?,
            };
            if suboptimal{if !self.dynamic{return Err("swapchain suboptimal; resize unsupported".into());}self.dirty=true;}
        }
        self.seen[index as usize]=true;self.frames=self.frames.checked_add(1).ok_or("frame count overflow")?;
        println!("V06S PRESENT PASS frame={} token={token}",self.frames);
        Ok(true)
    }
}
impl Drop for Presenter{fn drop(&mut self){unsafe{
    let _=self.device.device_wait_idle();
    self.destroy_chain();
    self.loaders.surface.destroy_surface(self.surface,None);
}}}
