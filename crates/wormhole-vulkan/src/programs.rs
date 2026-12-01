// SPDX-License-Identifier: GPL-3.0-only
//! Trusted, prevalidated local native shader library. Exact guest bytecode and
//! root bytes select the module pair; no shader-name or approximate fallback.
use std::{fs,io::{Read,Cursor},path::Path,collections::HashMap,hash::{BuildHasher,RandomState}};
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
const MAX_COMPUTE_PACKAGE:usize=3*MAX_BLOB+20;
impl ComputePackage{
    fn parse(data:&[u8])->Result<Self,String>{
        if data.len()>MAX_COMPUTE_PACKAGE||!data.starts_with(b"WHCPSO1\0"){return Err("invalid compute package magic/size".into());}
        let p=split(&data[8..],3,MAX_BLOB)?;
        containers::validate_if_container(p[0])?;containers::validate_if_container(p[1])?;
        Ok(Self{root:p[0].to_vec(),code:p[1].to_vec(),words:ash::util::read_spv(&mut Cursor::new(p[2])).map_err(|e|e.to_string())?})
    }
}
/// Trusted prevalidated modules, indexed by a process-local keyed hash.
/// Exact full guest bytes are always compared, including on hash collision.
pub(crate) type ComputeIdentity=(u64,usize);
pub(crate) struct ComputeLibrary{
    hasher:RandomState,entries:HashMap<u64,Vec<ComputePackage>>,
}
impl ComputeLibrary{
    fn key(&self,root:&[u8],code:&[u8])->u64{self.hasher.hash_one((root,code))}
    fn insert(&mut self,package:ComputePackage)->Result<(),String>{
        let key=self.key(&package.root,&package.code);
        let bucket=self.entries.entry(key).or_default();
        if bucket.iter().any(|p|p.root==package.root&&p.code==package.code){return Err("duplicate compute pipeline identity".into());}
        bucket.push(package);Ok(())
    }
    pub(crate) fn load(dir:&Path)->Result<Self,String>{
        let mut files=Vec::new();
        let legacy=dir.join("compute.whcso");
        match fs::symlink_metadata(&legacy){
            Ok(m) if m.file_type().is_file()=>files.push(legacy),
            Ok(_)=>return Err("invalid legacy compute package".into()),
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},
            Err(e)=>return Err(e.to_string()),
        }
        let library=dir.join("compute-library");
        match fs::symlink_metadata(&library){
            Ok(m) if m.file_type().is_dir()=>{
                for entry in fs::read_dir(library).map_err(|e|e.to_string())?{
                    let entry=entry.map_err(|e|e.to_string())?;
                    if entry.path().extension().and_then(|v|v.to_str())!=Some("whcso"){continue;}
                    if files.len()>=1024||!entry.file_type().map_err(|e|e.to_string())?.is_file(){return Err("compute library entry/count".into());}
                    files.push(entry.path());
                }
            },
            Ok(_)=>return Err("invalid compute library directory".into()),
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},
            Err(e)=>return Err(e.to_string()),
        }
        files.sort_unstable();
        let mut result=Self{hasher:RandomState::new(),entries:HashMap::new()};
        let mut total=0usize;
        for path in files{
            let mut data=Vec::new();
            fs::File::open(path).map_err(|e|e.to_string())?.take((MAX_COMPUTE_PACKAGE+1) as u64).read_to_end(&mut data).map_err(|e|e.to_string())?;
            total=total.checked_add(data.len()).filter(|&n|n<=MAX_LIBRARY).ok_or("compute library byte budget")?;
            result.insert(ComputePackage::parse(&data)?)?;
        }
        Ok(result)
    }
    pub(crate) fn lookup(&self,data:&[u8])->Result<Option<(ComputeIdentity,&ComputePackage)>,String>{
        let p=split(data,2,MAX_BLOB)?;
        containers::validate_if_container(p[0])?;containers::validate_if_container(p[1])?;
        let key=self.key(p[0],p[1]);
        Ok(self.entries.get(&key).and_then(|bucket|bucket.iter().enumerate()
            .find(|(_,e)|e.root==p[0]&&e.code==p[1]).map(|(index,e)|((key,index),e))))
    }
}
#[cfg(test)]
mod compute_library_tests{
    use super::*;
    fn packet(root:&[u8],code:&[u8])->Vec<u8>{
        let mut p=Vec::new();p.extend((root.len() as u32).to_le_bytes());p.extend((code.len() as u32).to_le_bytes());p.extend(root);p.extend(code);p
    }
    #[test]fn indexed_exact_identity(){
        let mut l=ComputeLibrary{hasher:RandomState::new(),entries:HashMap::new()};
        for i in 0..1024u32{l.insert(ComputePackage{root:vec![1],code:i.to_le_bytes().to_vec(),words:vec![i]}).unwrap();}
        let mut identities=std::collections::BTreeSet::new();
        for i in 0..1024u32{
            let request=packet(&[1],&i.to_le_bytes());
            let (identity,p)=l.lookup(&request).unwrap().unwrap();
            assert_eq!(p.words,[i]);assert!(identities.insert(identity));
            assert_eq!(l.lookup(&request).unwrap().unwrap().0,identity);
        }
        assert!(l.lookup(&packet(&[2],&3u32.to_le_bytes())).unwrap().is_none());
        assert!(l.lookup(&packet(&[1],&1024u32.to_le_bytes())).unwrap().is_none());
        assert!(l.insert(ComputePackage{root:vec![1],code:3u32.to_le_bytes().to_vec(),words:vec![999]}).is_err());
    }
}
