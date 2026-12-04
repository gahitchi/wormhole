// SPDX-License-Identifier: GPL-3.0-only
//! Optional driver pipeline cache. Host-local, bounded, and keyed by the
//! exact Vulkan cache identity. It is an acceleration hint, never a shader
//! admission mechanism.
use ash::vk;
use std::{fs,io::{Read,Write},path::PathBuf,sync::atomic::{AtomicU64,Ordering}};
const MAX_BYTES:usize=32*1024*1024;
static SERIAL:AtomicU64=AtomicU64::new(0);

pub(crate) struct DiskCache{
    path:PathBuf,vendor:u32,device:u32,uuid:[u8;16],
}
impl DiskCache{
    pub(crate) fn configured(props:&vk::PhysicalDeviceProperties)->Option<Self>{
        let dir=PathBuf::from(std::env::var_os("WORMHOLE_NATIVE_PIPELINE_CACHE_DIR")?);
        if !dir.is_absolute()||!fs::symlink_metadata(&dir).is_ok_and(|m|m.file_type().is_dir()){
            eprintln!("CORE PIPELINE_CACHE_DISABLED invalid directory");return None;
        }
        let uuid:String=props.pipeline_cache_uuid.iter().map(|b|format!("{b:02x}")).collect();
        let name=format!("vk-{:08x}-{:08x}-{:08x}-{}.cache",props.vendor_id,props.device_id,props.driver_version,uuid);
        Some(Self{path:dir.join(name),vendor:props.vendor_id,device:props.device_id,uuid:props.pipeline_cache_uuid})
    }
    fn valid(&self,bytes:&[u8])->bool{
        if !(32..=MAX_BYTES).contains(&bytes.len()){return false;}
        let word=|at:usize|u32::from_ne_bytes(bytes[at..at+4].try_into().unwrap());
        // Vulkan VkPipelineCacheHeaderVersionOne, fixed 32-byte prefix.
        word(0)==32&&word(4)==1&&word(8)==self.vendor&&word(12)==self.device&&bytes[16..32]==self.uuid
    }
    pub(crate) fn load(&self)->Vec<u8>{
        let result=(||->Option<Vec<u8>>{
            let metadata=fs::symlink_metadata(&self.path).ok()?;
            if !metadata.file_type().is_file()||metadata.len()>MAX_BYTES as u64{return None;}
            let mut bytes=Vec::new();
            fs::File::open(&self.path).ok()?.take((MAX_BYTES+1) as u64).read_to_end(&mut bytes).ok()?;
            self.valid(&bytes).then_some(bytes)
        })();
        if let Some(bytes)=result{
            println!("CORE PIPELINE_CACHE_HIT bytes={}",bytes.len());bytes
        }else{println!("CORE PIPELINE_CACHE_MISS");Vec::new()}
    }
    pub(crate) fn save(&self,bytes:&[u8]){
        if !self.valid(bytes){eprintln!("CORE PIPELINE_CACHE_SAVE_REJECT");return;}
        let serial=SERIAL.fetch_add(1,Ordering::Relaxed);
        let temp=self.path.with_extension(format!("tmp-{}-{serial}",std::process::id()));
        let mut options=fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)] {use std::os::unix::fs::OpenOptionsExt;options.mode(0o600);}
        let mut file=match options.open(&temp){
            Ok(f)=>f,Err(e)=>{eprintln!("CORE PIPELINE_CACHE_TEMP {e}");return;}
        };
        let result=(||->std::io::Result<()>{
            file.write_all(bytes)?;file.sync_all()?;drop(file);fs::rename(&temp,&self.path)?;
            Ok(())
        })();
        if let Err(e)=result{let _=fs::remove_file(&temp);eprintln!("CORE PIPELINE_CACHE_SAVE {e}");}
        else{println!("CORE PIPELINE_CACHE_SAVED bytes={}",bytes.len());}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn identity_and_atomic_roundtrip(){
        let dir=std::env::temp_dir().join(format!("wormhole-cache-test-{}-{}",std::process::id(),SERIAL.fetch_add(1,Ordering::Relaxed)));
        fs::create_dir(&dir).unwrap();
        let cache=DiskCache{path:dir.join("test.cache"),vendor:0x10de,device:0x28e1,uuid:[7;16]};
        let mut bytes:Vec<u8>=[32u32,1,0x10de,0x28e1].into_iter().flat_map(u32::to_ne_bytes).collect();
        bytes.extend([7;16]);bytes.extend([9;16]);
        assert!(cache.load().is_empty());cache.save(&bytes);assert_eq!(cache.load(),bytes);
        for at in [0,4,8,12,16,31]{let mut wrong=bytes.clone();wrong[at]^=1;assert!(!cache.valid(&wrong));cache.save(&wrong);assert_eq!(cache.load(),bytes);}
        for n in 0..32{assert!(!cache.valid(&bytes[..n]));}
        fs::write(&cache.path,[0;32]).unwrap();assert!(cache.load().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
}
