// SPDX-License-Identifier: GPL-3.0-only
//! Trusted, prevalidated local native shader library. Exact guest bytecode and
//! root bytes select the module pair; no shader-name or approximate fallback.
use std::{fs,io::{Read,Cursor},path::Path};
use crate::containers;
const MAX_BLOB:usize=1024*1024;
const MAX_PACKAGE:usize=5*MAX_BLOB+28;
const MAX_LIBRARY:usize=64*1024*1024;
#[derive(Debug)]
pub(crate) struct Package{pub root:Vec<u8>,pub vs_code:Vec<u8>,pub ps_code:Vec<u8>,pub vs:Vec<u32>,pub ps:Vec<u32>}
fn split(data:&[u8],count:usize,limit:usize)->Result<Vec<&[u8]>,String>{
    let header=count.checked_mul(4).ok_or("header overflow")?;
    if data.len()<header{return Err("truncated lengths".into());}
    let mut at=header;let mut parts=Vec::with_capacity(count);
    for field in data[..header].chunks_exact(4){
        let size=u32::from_le_bytes(field.try_into().unwrap()) as usize;
        if size==0||size>limit{return Err("blob size limit".into());}
        let end=at.checked_add(size).ok_or("blob length overflow")?;
        parts.push(data.get(at..end).ok_or("truncated blob")?);at=end;
    }
    if at!=data.len(){return Err("unexpected trailing bytes".into());}
    Ok(parts)
}
pub(crate) fn request(data:&[u8])->Result<Vec<&[u8]>,String>{let p=split(data,3,MAX_BLOB)?;for b in &p{containers::validate_if_container(b)?;}Ok(p)}
fn parse(data:&[u8])->Result<Package,String>{
    if !data.starts_with(b"WHPSO1\0\0"){return Err("invalid package magic".into());}
    let p=split(&data[8..],5,MAX_BLOB)?;
    for blob in &p[..3]{containers::validate_if_container(blob)?;}
    let vs=ash::util::read_spv(&mut Cursor::new(p[3])).map_err(|e|e.to_string())?;
    let ps=ash::util::read_spv(&mut Cursor::new(p[4])).map_err(|e|e.to_string())?;
    Ok(Package{root:p[0].to_vec(),vs_code:p[1].to_vec(),ps_code:p[2].to_vec(),vs,ps})
}
pub(crate) struct Library(Vec<Package>);
impl Library{
    pub(crate) fn load(dir:&Path)->Result<Self,String>{
        let dir=dir.join("pso-library");
        let entries=match fs::read_dir(dir){Ok(x)=>x,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(Self(vec![])),Err(e)=>return Err(e.to_string())};
        let mut packages:Vec<Package>=Vec::new();let mut total=0usize;
        for entry in entries{
            let entry=entry.map_err(|e|e.to_string())?;
            if entry.path().extension().and_then(|v|v.to_str())!=Some("whpso"){continue;}
            if !entry.file_type().map_err(|e|e.to_string())?.is_file()||packages.len()>=128{return Err("invalid shader library entry/count".into());}
            let mut data=Vec::new();
            fs::File::open(entry.path()).map_err(|e|e.to_string())?.take((MAX_PACKAGE+1) as u64).read_to_end(&mut data).map_err(|e|e.to_string())?;
            total=total.checked_add(data.len()).ok_or("library overflow")?;
            if data.len()>MAX_PACKAGE||total>MAX_LIBRARY{return Err("shader library budget".into());}
            let package=parse(&data)?;
            if packages.iter().any(|p|p.root==package.root&&p.vs_code==package.vs_code&&p.ps_code==package.ps_code){return Err("duplicate guest pipeline identity".into());}
            packages.push(package);
        }
        Ok(Self(packages))
    }
    pub(crate) fn lookup(&self,root:&[u8],vs:&[u8],ps:&[u8])->Option<&Package>{
        self.0.iter().find(|p|p.root==root&&p.vs_code==vs&&p.ps_code==ps)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn exact_request_boundaries(){
        let mut packet=Vec::new();
        for n in [2u32,1,3]{packet.extend(n.to_le_bytes());}
        packet.extend(b"abcdef");
        assert_eq!(request(&packet).unwrap(),vec![&b"ab"[..],&b"c"[..],&b"def"[..]]);
        for i in 0..packet.len(){assert!(request(&packet[..i]).is_err());}
        packet.push(0);assert!(request(&packet).is_err());
    }
}

pub(crate) struct ComputePackage{root:Vec<u8>,code:Vec<u8>,pub words:Vec<u32>}
impl ComputePackage{
    pub(crate) fn load(dir:&Path)->Result<Self,String>{
        let path=dir.join("compute.whcso");let meta=fs::symlink_metadata(&path).map_err(|e|e.to_string())?;
        if !meta.file_type().is_file(){return Err("invalid compute package".into());}
        let mut data=Vec::new();fs::File::open(path).map_err(|e|e.to_string())?.take((3*MAX_BLOB+21) as u64).read_to_end(&mut data).map_err(|e|e.to_string())?;
        if !data.starts_with(b"WHCPSO1\0"){return Err("invalid compute package magic".into());}
        let p=split(&data[8..],3,MAX_BLOB)?;
        containers::validate_if_container(p[0])?;containers::validate_if_container(p[1])?;
        Ok(Self{root:p[0].to_vec(),code:p[1].to_vec(),words:ash::util::read_spv(&mut Cursor::new(p[2])).map_err(|e|e.to_string())?})
    }
    pub(crate) fn matches(&self,data:&[u8])->Result<bool,String>{
        let p=split(data,2,MAX_BLOB)?;
        containers::validate_if_container(p[0])?;containers::validate_if_container(p[1])?;
        Ok(self.root==p[0]&&self.code==p[1])
    }
}
