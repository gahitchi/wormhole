// SPDX-License-Identifier: GPL-3.0-only
//! Exact guest bytecode and root identities select validated modules.
//! Opt-in local compute compilation supports a reviewed root-data ABI;
//! no shader-name or approximate fallback.
use std::{fs,io::{Read,Cursor},path::Path,collections::HashMap,hash::{BuildHasher,RandomState}};
use crate::containers;
const MAX_BLOB:usize=1024*1024;
const MAX_PACKAGE:usize=5*MAX_BLOB+32+4+76*32;
const MAX_LIBRARY:usize=64*1024*1024;
#[derive(Clone,Debug)]
pub(crate) struct Package{pub root:Vec<u8>,pub vs_code:Vec<u8>,pub ps_code:Vec<u8>,pub vs:Vec<u32>,pub ps:Vec<u32>,pub semantics:crate::vertex_input::SemanticMap}
impl Package{
    pub(crate) fn retained_bytes(&self)->usize{
        self.root.capacity()+self.vs_code.capacity()+self.ps_code.capacity()+
            4*(self.vs.capacity()+self.ps.capacity())+self.semantics.retained_bytes()
    }
}
/// Preparation-only product binding a structurally corroborated plan to
/// the exact immutable original/translated pair. The borrow prevents module
/// replacement while the plan is in use. No retail draw authorization.
pub(crate) struct PreparedGraphicsArguments<'a>{
    package:&'a Package,
    signature:crate::rootsig::Signature,
    plan:crate::rootsig::GraphicsArgumentPlan,
    raw_identity:Option<[u8;32]>,
    vs:Vec<u32>,ps:Vec<u32>,
}
impl<'a> PreparedGraphicsArguments<'a>{
    pub(crate) fn package(&self)->&'a Package{self.package}
    pub(crate) fn signature(&self)->&crate::rootsig::Signature{&self.signature}
    pub(crate) fn plan(&self)->&crate::rootsig::GraphicsArgumentPlan{&self.plan}
    pub(crate) fn raw_identity(&self)->Option<[u8;32]>{self.raw_identity}
    pub(crate) fn argument_modules(&self)->(&[u32],&[u32]){(&self.vs,&self.ps)}
    /// Always lower the same immutable modules whose argument coverage
    /// was checked. The native pipeline constructor independently validates
    /// the transformed modules before driver use.
    pub(crate) fn bindless_modules(&self)->Result<PreparedBindlessModules,String>{
        let vs=crate::shader_reflection::lower_split_vertex_arguments(&self.vs)?;
        let (ps,banks)=crate::shader_reflection::lower_graphics_sampled_banks(&self.ps,4)?;
        crate::stage_interface::link_raster_program(&vs,&ps)?;
        Ok(PreparedBindlessModules{vs,ps,banks})
    }
}
pub(crate) struct PreparedBindlessModules{
    pub vs:Vec<u32>,pub ps:Vec<u32>,pub banks:Vec<crate::shader_reflection::SampledBank>,
}
impl Package{
    /// Mapping must be supplied by independently reviewed host-side
    /// qualification, never by the guest. The caller must still establish
    /// original SGPR semantics and pointer provenance; successful structural
    /// checks alone are not authorization to create a retail pipeline.
    pub(crate) fn prepare_graphics_arguments(&self,original:[&[u8];3],mapping:&[u8])
        ->Result<PreparedGraphicsArguments<'_>,String>{
        self.prepare_graphics_arguments_impl(original,Some(mapping),false)
    }
    pub(crate) fn prepare_graphics_arguments_from_metadata(&self,original:[&[u8];3])
        ->Result<PreparedGraphicsArguments<'_>,String>{
        self.prepare_graphics_arguments_impl(original,None,false)
    }
    pub(crate) fn prepare_graphics_arguments_from_raw_metadata(&self,original:[&[u8];3])
        ->Result<PreparedGraphicsArguments<'_>,String>{
        self.prepare_graphics_arguments_impl(original,None,true)
    }
    fn prepare_graphics_arguments_impl(&self,original:[&[u8];3],mapping:Option<&[u8]>,raw:bool)
        ->Result<PreparedGraphicsArguments<'_>,String>{
        if self.root!=original[0]||self.vs_code!=original[1]||self.ps_code!=original[2]{
            return Err("graphics argument package identity mismatch".into());
        }
        let signature=containers::root_signature(&self.root)?;
        let pair=containers::GraphicsPairBindings::parse(&self.vs_code,&self.ps_code,&signature)?;
        validate_runtime_graphics_spirv(&self.vs)?;
        validate_runtime_graphics_spirv(&self.ps)?;
        crate::stage_interface::link_raster_program(&self.vs,&self.ps)?;
        let vs=prepare_graphics_argument_module(&self.vs,0)?;
        let ps=prepare_graphics_argument_module(&self.ps,4)?;
        crate::stage_interface::link_raster_program(&vs,&ps)?;
        let plan=if let Some(mapping)=mapping{
            crate::rootsig::GraphicsArgumentPlan::decode_reflected(&signature,&vs,&ps,mapping)?
        }else{
            let v=crate::shader_reflection::graphics_argument_reads(&vs,0)?;
            let p=crate::shader_reflection::graphics_argument_reads(&ps,4)?;
            if v.conservative||p.conservative{return Err("metadata argument candidate requires exact read masks".into());}
            if raw{crate::rootsig::GraphicsArgumentPlan::from_raw_pair_metadata(&signature,&pair,v.mask,p.mask)?}
            else{crate::rootsig::GraphicsArgumentPlan::from_pair_metadata(&signature,&pair,v.mask,p.mask)?}
        };
        if !raw{plan.validate_pair_sources(&signature,&pair)?;}
        Ok(PreparedGraphicsArguments{package:self,signature,plan,raw_identity:raw.then(||graphics_pair_identity(original)),vs,ps})
    }
}
/// Digest the exact length-delimited original root, VS and PS, not
/// caller-provided hashes or a shader name. Both capture and preparation
/// independently compute this provenance token from their actual bytes.
pub(crate) fn graphics_pair_identity(original:[&[u8];3])->[u8;32]{
    use sha2::{Digest,Sha256};
    let mut hash=Sha256::new();
    hash.update(b"WH-RAW-GRAPHICS-PAIR-v1");
    for part in original{hash.update((part.len() as u64).to_le_bytes());hash.update(part);}
    hash.finalize().into()
}
/// Apply only an independently bounded local-memory dead initialization
/// proof to validated input. The exact reduced modules are retained for
/// both argument coverage and native lowering; never reduce just the mask.
pub(crate) fn reduce_graphics_argument_initialization(words:&[u32],model:u32)->Result<Vec<u32>,String>{
    let before=crate::shader_reflection::graphics_argument_reads(words,model)?;
    let (reduced,removed)=crate::argument_liveness::remove_dead_initialization(words)?;
    if removed!=0{
        validate_runtime_graphics_spirv(&reduced)?;
        let after=crate::shader_reflection::graphics_argument_reads(&reduced,model)?;
        if after.mask&!before.mask!=0{return Err("argument reduction introduced reads".into());}
        println!("V07 GRAPHICS_ARGUMENT_REDUCTION stage={model} removed={removed} before={:#x} after={:#x}",before.mask,after.mask);
    }
    Ok(reduced)
}
/// Host-only opt-in for the standard normalization profile qualified on
/// the private corpus. No guest-selected flags or executable. The exact
/// candidate is retained for argument coverage and subsequent lowering.
pub(crate) fn prepare_graphics_argument_module(words:&[u32],model:u32)->Result<Vec<u32>,String>{
    if std::env::var("WORMHOLE_NATIVE_GRAPHICS_ARGUMENT_NORMALIZE").ok().as_deref()!=Some("1"){
        return reduce_graphics_argument_initialization(words,model);
    }
    use std::process::Command;
    validate_runtime_graphics_spirv(words)?;
    let before=crate::shader_reflection::graphics_argument_reads(words,model)?;
    let mut command=Command::new("timeout");
    command.args(["--kill-after=5s","60s","spirv-opt","--target-env=vulkan1.3","-O","-o","-","-"]);
    let input:Vec<u8>=words.iter().flat_map(|w|w.to_le_bytes()).collect();
    let output={
        let _permit=crate::compiler_scheduler::acquire()?;
        crate::compiler_scheduler::bounded_process(command,&input,MAX_BLOB)?
    };
    if output.len()<20||output.len()%4!=0{return Err("normalized graphics module extent".into());}
    let candidate=ash::util::read_spv(&mut Cursor::new(output)).map_err(|e|e.to_string())?;
    validate_runtime_graphics_spirv(&candidate)?;
    crate::shader_reflection::validate_graphics_normalization(words,&candidate,model)?;
    crate::stage_interface::validate_normalized_interface(words,&candidate,model)?;
    let reduced=reduce_graphics_argument_initialization(&candidate,model)?;
    let after=crate::shader_reflection::graphics_argument_reads(&reduced,model)?;
    if after.mask&!before.mask!=0{return Err("normalized graphics argument mask expanded".into());}
    println!("V07 GRAPHICS_ARGUMENT_NORMALIZED stage={model} before={:#x} after={:#x} original_words={} normalized_words={}",
        before.mask,after.mask,words.len(),reduced.len());
    Ok(reduced)
}
fn split<const N:usize>(data:&[u8],limit:usize)->Result<[&[u8];N],String>{
    let header=N.checked_mul(4).ok_or("header overflow")?;
    if data.len()<header{return Err("truncated lengths".into());}
    let mut at=header;let mut parts=[&data[..0];N];
    for (part,field) in parts.iter_mut().zip(data[..header].chunks_exact(4)){
        let size=u32::from_le_bytes(field.try_into().unwrap()) as usize;
        if size==0||size>limit{return Err("blob size limit".into());}
        let end=at.checked_add(size).ok_or("blob length overflow")?;
        *part=data.get(at..end).ok_or("truncated blob")?;at=end;
    }
    if at!=data.len(){return Err("unexpected trailing bytes".into());}
    Ok(parts)
}
pub(crate) fn request(data:&[u8])->Result<[&[u8];3],String>{let p=split::<3>(data,MAX_BLOB)?;for b in &p{containers::validate_if_container(b)?;}Ok(p)}
fn parse(data:&[u8])->Result<Package,String>{
    let (p,semantics)=if data.starts_with(b"WHPSO1\0\0"){
        (split::<5>(&data[8..],MAX_BLOB)?,crate::vertex_input::SemanticMap::default())
    }else if data.starts_with(b"WHPSO2\0\0"){
        let parts=split::<6>(&data[8..],MAX_BLOB)?;
        ([parts[0],parts[1],parts[2],parts[3],parts[4]],crate::vertex_input::SemanticMap::decode(parts[5])?)
    }else{return Err("invalid package magic".into());};
    for blob in &p[..3]{containers::validate_if_container(blob)?;}
    let vs=ash::util::read_spv(&mut Cursor::new(p[3])).map_err(|e|e.to_string())?;
    let ps=ash::util::read_spv(&mut Cursor::new(p[4])).map_err(|e|e.to_string())?;
    if data.starts_with(b"WHPSO2\0\0"){crate::stage_interface::validate_semantic_locations(&vs,&semantics)?;}
    Ok(Package{root:p[0].to_vec(),vs_code:p[1].to_vec(),ps_code:p[2].to_vec(),vs,ps,semantics})
}
/// Admit only an exact response to a validated request. A compiler cannot
/// substitute a different root or stage identity. Driver-specific admission
/// (descriptor plan, stage linkage and features) still happens at creation.
fn runtime_graphics_response(data:&[u8],parts:[&[u8];3])->Result<Package,String>{
    if data.len()>MAX_PACKAGE{return Err("runtime graphics package budget".into());}
    let package=parse(data)?;
    if package.root!=parts[0]||package.vs_code!=parts[1]||package.ps_code!=parts[2]{
        return Err("runtime graphics identity mismatch".into());
    }
    Ok(package)
}
/// Host-configured local compiler protocol: stdin is the exact three-blob
/// graphics request, stdout is one WHPSO1 or WHPSO2 package. No guest-controlled path,
/// shell interpolation, unbounded stdout or implicit shader substitutions.
pub(crate) fn compile_runtime_graphics(data:&[u8])->Result<Option<Package>,String>{
    compile_runtime_graphics_impl(data,false)
}
/// Separate trusted route for split candidates. The ordinary pipeline
/// constructor never receives a split package as an executable substitute.
pub(crate) fn compile_runtime_split_graphics(parts:[&[u8];3])->Result<Option<Package>,String>{
    let mut data=Vec::new();
    for p in &parts{
        if p.is_empty()||p.len()>MAX_BLOB{return Err("split request extent".into());}
        data.extend((p.len() as u32).to_le_bytes());
    }
    for p in parts{data.extend_from_slice(p);}
    compile_runtime_graphics_impl(&data,true)
}
fn compile_runtime_graphics_impl(data:&[u8],split:bool)->Result<Option<Package>,String>{
    let key=if split{"WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT"}else{"WORMHOLE_NATIVE_GRAPHICS_JIT_SCRIPT"};
    let Some(script)=std::env::var_os(key)else{return Ok(None);};
    let parts=request(data)?;
    // Runtime compilation is opt-in. The configured script is a trusted host
    // component, not a guest-provided executable or a pretranslated fallback.
    let script=std::path::PathBuf::from(script);
    if !script.is_absolute()||!script.is_file(){return Err("graphics compiler path must be absolute and available".into());}
    let _permit=crate::compiler_scheduler::acquire()?;
    let output=invoke_graphics_compiler(&script,data,split)?;
    let package=runtime_graphics_response(&output,parts)?;
    crate::stage_interface::link_raster_program(&package.vs,&package.ps)?;
    validate_runtime_graphics_spirv(&package.vs)?;
    validate_runtime_graphics_spirv(&package.ps)?;
    Ok(Some(package))
}
pub(crate) fn validate_runtime_graphics_spirv(words:&[u32])->Result<(),String>{
    use std::{io::Write,process::{Command,Stdio}};
    // The local translator is not the final authority on its generated
    // modules. Validate both modules independently before driver admission.
    let mut child=Command::new("timeout")
        .args(["--kill-after=5s","30s","spirv-val","--target-env","vulkan1.3","-"])
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::inherit())
        .spawn().map_err(|e|format!("runtime SPIR-V validator spawn: {e}"))?;
    let result=(||->Result<(),String>{
        let mut input=child.stdin.take().ok_or("SPIR-V validator stdin")?;
        let bytes:Vec<u8>=words.iter().flat_map(|w|w.to_le_bytes()).collect();
        input.write_all(&bytes).map_err(|e|e.to_string())?;
        drop(input);
        let status=child.wait().map_err(|e|e.to_string())?;
        if !status.success(){return Err(format!("runtime SPIR-V validation failed: {status}"));}
        Ok(())
    })();
    if result.is_err(){drop(child.stdin.take());let _=child.wait();}
    result
}
fn invoke_graphics_compiler(script:&Path,data:&[u8],split:bool)->Result<Vec<u8>,String>{
    let mut command=std::process::Command::new("timeout");
    command.args(["--kill-after=5s","180s","python3","-I","-B"]).arg(script);
    if split{command.arg("--split");}
    crate::compiler_scheduler::bounded_process(command,data,MAX_PACKAGE)
}
// Single local retail pair. The launcher pins all five byte sequences;
// the runtime compares the original root and shader bytes, not hash prefixes.
pub(crate) fn load_retail(path:&Path)->Result<Package,String>{
    if !path.is_absolute() || !fs::symlink_metadata(path).map_err(|e|e.to_string())?.file_type().is_file(){return Err("invalid retail package path".into());}
    let mut data=Vec::new();
    fs::File::open(path).map_err(|e|e.to_string())?.take((MAX_PACKAGE+1) as u64).read_to_end(&mut data).map_err(|e|e.to_string())?;
    if data.len()>MAX_PACKAGE{return Err("retail package budget".into());}
    parse(&data)
}
/// The original explicit package remains authoritative for its exact three
/// blobs, even when a wider candidate library is configured. No approximate
/// match and no fallback on malformed baseline input.
pub(crate) fn configured_retail_baseline(parts:[&[u8];3])->Result<Option<Package>,String>{
    let Some(path)=std::env::var_os("WORMHOLE_NATIVE_RETAIL_PSO") else{return Ok(None);};
    let package=load_retail(Path::new(&path))?;
    Ok(if package.root==parts[0]&&package.vs_code==parts[1]&&package.ps_code==parts[2]{Some(package)}else{None})
}
pub(crate) struct Library{
    packages:Vec<Package>,
    index:HashMap<u64,Vec<usize>>,
    hasher:RandomState,
}
impl Library{
    fn new()->Self{Self{packages:Vec::new(),index:HashMap::new(),hasher:RandomState::new()}}
    fn key(&self,root:&[u8],vs:&[u8],ps:&[u8])->u64{self.hasher.hash_one((root,vs,ps))}
    fn find(&self,key:u64,root:&[u8],vs:&[u8],ps:&[u8])->Option<(usize,&Package)>{
        self.index.get(&key)?.iter().find_map(|&i|{
            let p=&self.packages[i];
            (p.root==root&&p.vs_code==vs&&p.ps_code==ps).then_some((i,p))
        })
    }
    fn insert(&mut self,package:Package)->Result<(),String>{
        let key=self.key(&package.root,&package.vs_code,&package.ps_code);
        self.insert_keyed(key,package)
    }
    fn insert_keyed(&mut self,key:u64,package:Package)->Result<(),String>{
        if self.find(key,&package.root,&package.vs_code,&package.ps_code).is_some(){
            return Err("duplicate guest pipeline identity".into());
        }
        if self.packages.len()>=128{return Err("invalid shader library entry/count".into());}
        for blob in [&package.root,&package.vs_code,&package.ps_code]{containers::validate_if_container(blob)?;}
        let index=self.packages.len();
        self.packages.push(package);
        self.index.entry(key).or_default().push(index);
        Ok(())
    }
    pub(crate) fn load(dir:&Path)->Result<Self,String>{
        let dir=dir.join("pso-library");
        let entries=match fs::read_dir(dir){Ok(x)=>x,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(Self::new()),Err(e)=>return Err(e.to_string())};
        let mut result=Self::new();let mut total=0usize;
        for entry in entries{
            let entry=entry.map_err(|e|e.to_string())?;
            if entry.path().extension().and_then(|v|v.to_str())!=Some("whpso"){continue;}
            if !entry.file_type().map_err(|e|e.to_string())?.is_file()||result.packages.len()>=128{return Err("invalid shader library entry/count".into());}
            let mut data=Vec::new();
            fs::File::open(entry.path()).map_err(|e|e.to_string())?.take((MAX_PACKAGE+1) as u64).read_to_end(&mut data).map_err(|e|e.to_string())?;
            total=total.checked_add(data.len()).ok_or("library overflow")?;
            if data.len()>MAX_PACKAGE||total>MAX_LIBRARY{return Err("shader library budget".into());}
            result.insert(parse(&data)?)?;
        }
        Ok(result)
    }
    // The immutable library index is a session-local exact identity.
    // Hash-only matches cannot select a native graphics pipeline.
    #[cfg(test)]
    fn lookup(&self,root:&[u8],vs:&[u8],ps:&[u8])->Option<(usize,&Package)>{
        self.find(self.key(root,vs,ps),root,vs,ps)
    }
    pub(crate) fn resolve_parts(&self,root:&[u8],vs:&[u8],ps:&[u8])->Option<(usize,&Package)>{
        self.find(self.key(root,vs,ps),root,vs,ps)
    }
    pub(crate) fn resolve(&self,data:&[u8])->Result<Option<(usize,&Package)>,String>{
        let [root,vs,ps]=split::<3>(data,MAX_BLOB)?;
        let hit=self.find(self.key(root,vs,ps),root,vs,ps);
        // Only exact immutable validated entries skip structural parsing.
        // Malformed misses still report invalid input rather than absence.
        if hit.is_none(){for blob in [root,vs,ps]{containers::validate_if_container(blob)?;}}
        Ok(hit)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn raw_graphics_identity_is_length_delimited(){
        let a=graphics_pair_identity([b"ab",b"c",b"d"]);
        assert_eq!(a,graphics_pair_identity([b"ab",b"c",b"d"]));
        assert_ne!(a,graphics_pair_identity([b"a",b"bc",b"d"]));
        assert_ne!(a,graphics_pair_identity([b"ab",b"d",b"c"]));
        assert_ne!(a,graphics_pair_identity([b"ab",b"c",b"e"]));
    }
    #[test]fn graphics_identity_exact_all_three_parts(){
        let make=|root:u8,vs:u8,ps:u8|Package{root:vec![root],vs_code:vec![vs],ps_code:vec![ps],vs:vec![],ps:vec![],semantics:Default::default()};
        let mut lib=Library::new();
        for p in [make(1,2,3),make(1,2,4),make(1,5,3),make(6,2,3)]{lib.insert(p).unwrap();}
        for (i,(r,v,p)) in [(1,2,3),(1,2,4),(1,5,3),(6,2,3)].into_iter().enumerate(){
            assert_eq!(lib.lookup(&[r],&[v],&[p]).map(|(index,_)|index),Some(i));
        }
        assert!(lib.lookup(&[1],&[5],&[4]).is_none());
        assert!(lib.lookup(&[1,0],&[2],&[3]).is_none());
    }
    #[test]fn graphics_index_exact_collision_and_limit(){
        let make=|i:u8|Package{root:vec![1],vs_code:vec![2],ps_code:vec![i],vs:vec![],ps:vec![],semantics:Default::default()};
        let mut lib=Library::new();
        // Force a collision independent of randomized hash behavior.
        for i in 0..128u8{lib.insert_keyed(42,make(i)).unwrap();}
        for i in 0..128u8{assert_eq!(lib.find(42,&[1],&[2],&[i]).unwrap().0,i as usize);}
        assert!(lib.find(42,&[9],&[2],&[1]).is_none());
        assert!(lib.find(42,&[1],&[2],&[255]).is_none());
        assert!(lib.insert_keyed(42,make(4)).is_err());
        assert!(lib.insert_keyed(42,make(255)).is_err());
        assert_eq!(lib.packages.len(),128);
    }
    #[test]fn graphics_resolution_validates_entries_and_misses(){
        let mut lib=Library::new();
        let dxbc:Vec<u8>=[0x43425844u32,0,0,0,0,1,48,1,36,0x41414141,4,7]
            .into_iter().flat_map(u32::to_le_bytes).collect();
        let make=|r:&[u8],v:&[u8],p:&[u8]|Package{root:r.to_vec(),vs_code:v.to_vec(),ps_code:p.to_vec(),vs:vec![],ps:vec![],semantics:Default::default()};
        let packet=|parts:[&[u8];3]|{
            let mut data=Vec::new();
            for p in parts{data.extend((p.len() as u32).to_le_bytes());}
            for p in parts{data.extend(p);}
            data
        };
        for parts in [[&b"DXBC"[..],&[2],&[3]],[&[1],&b"DXBC"[..],&[3]],[&[1],&[2],&b"DXBC"[..]]]{
            assert!(lib.insert(make(parts[0],parts[1],parts[2])).is_err());
            assert!(lib.resolve(&packet(parts)).is_err());
        }
        assert!(lib.packages.is_empty());
        lib.insert(make(&dxbc,&dxbc,&dxbc)).unwrap();
        let data=packet([&dxbc,&dxbc,&dxbc]);
        for _ in 0..4096{assert_eq!(lib.resolve(&data).unwrap().unwrap().0,0);}
        assert!(lib.resolve(&packet([&dxbc,&dxbc,&[1]])).unwrap().is_none());
        let mut trailing=data;trailing.push(0);
        assert!(lib.resolve(&trailing).is_err());
    }
    #[test]fn runtime_graphics_response_exact_and_bounded(){
        let module:Vec<u8>=[0x07230203u32,0x00010300,0,1,0].into_iter().flat_map(u32::to_le_bytes).collect();
        let make=|parts:[&[u8];3]|{
            let blobs=[parts[0],parts[1],parts[2],module.as_slice(),module.as_slice()];
            let mut out=b"WHPSO1\0\0".to_vec();
            for b in blobs{out.extend((b.len() as u32).to_le_bytes());}
            for b in blobs{out.extend(b);}
            out
        };
        let request=[&b"root"[..],&b"vertex"[..],&b"fragment"[..]];
        let valid=make(request);
        assert!(runtime_graphics_response(&valid,request).is_ok());
        for i in 0..valid.len(){assert!(runtime_graphics_response(&valid[..i],request).is_err());}
        for i in 0..3{
            let mut wrong=request;wrong[i]=b"other";
            assert!(runtime_graphics_response(&make(wrong),request).is_err());
        }
        let mut trailing=valid.clone();trailing.push(0);
        assert!(runtime_graphics_response(&trailing,request).is_err());
        assert!(runtime_graphics_response(&vec![0;MAX_PACKAGE+1],request).is_err());
    }
    #[test]fn exact_request_boundaries(){
        let mut packet=Vec::new();
        for n in [2u32,1,3]{packet.extend(n.to_le_bytes());}
        packet.extend(b"abcdef");
        assert_eq!(request(&packet).unwrap(),[&b"ab"[..],&b"c"[..],&b"def"[..]]);
        for i in 0..packet.len(){assert!(request(&packet[..i]).is_err());}
        packet.push(0);assert!(request(&packet).is_err());
    }
}

pub(crate) struct ComputePackage{root:Vec<u8>,code:Vec<u8>,pub words:Vec<u32>,pub inline:Option<crate::rootsig::InlineComputeLayout>}
const MAX_COMPUTE_PACKAGE:usize=3*MAX_BLOB+20;
impl ComputePackage{
    fn parse(data:&[u8])->Result<Self,String>{
        if data.len()>MAX_COMPUTE_PACKAGE||!data.starts_with(b"WHCPSO1\0"){return Err("invalid compute package magic/size".into());}
        let p=split::<3>(&data[8..],MAX_BLOB)?;
        containers::validate_if_container(p[0])?;containers::validate_if_container(p[1])?;
        Ok(Self{root:p[0].to_vec(),code:p[1].to_vec(),words:ash::util::read_spv(&mut Cursor::new(p[2])).map_err(|e|e.to_string())?,inline:None})
    }
}
/// Trusted prevalidated modules, indexed by a process-local keyed hash.
/// Exact full guest bytes are always compared, including on hash collision.
pub(crate) type ComputeIdentity=(u64,usize);
pub(crate) struct ComputeLibrary{
    hasher:RandomState,entries:HashMap<u64,Vec<ComputePackage>>,count:usize,bytes:usize,
}
impl ComputeLibrary{
    fn key(&self,root:&[u8],code:&[u8])->u64{self.hasher.hash_one((root,code))}
    fn insert(&mut self,package:ComputePackage)->Result<(),String>{
        let key=self.key(&package.root,&package.code);
        self.insert_keyed(key,package).map(|_|())
    }
    fn insert_keyed(&mut self,key:u64,package:ComputePackage)->Result<usize,String>{
        if self.find(key,&package.root,&package.code).is_some(){return Err("duplicate compute pipeline identity".into());}
        // All published entries are validated and immutable. This invariant
        // allows exact hits to avoid allocating and sorting DXBC part lists.
        containers::validate_if_container(&package.root)?;
        containers::validate_if_container(&package.code)?;
        let size=package.root.len().checked_add(package.code.len()).and_then(|n|n.checked_add(package.words.len().checked_mul(4)?)).ok_or("compute package overflow")?;
        let bytes=self.admit_bytes(size)?;
        // Never create a hash bucket for a rejected package. Repeated distinct
        // misses at the library limit must not grow metadata indefinitely.
        let bucket=self.entries.entry(key).or_default();
        let index=bucket.len();bucket.push(package);self.bytes=bytes;self.count+=1;Ok(index)
    }
    fn admit_bytes(&self,size:usize)->Result<usize,String>{
        if self.count>=1024{return Err("compute library count budget".into());}
        self.bytes.checked_add(size).filter(|&n|n<=MAX_LIBRARY).ok_or_else(||"compute library byte budget".into())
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
        let mut result=Self{hasher:RandomState::new(),entries:HashMap::new(),count:0,bytes:0};
        let mut total=0usize;
        for path in files{
            let mut data=Vec::new();
            fs::File::open(path).map_err(|e|e.to_string())?.take((MAX_COMPUTE_PACKAGE+1) as u64).read_to_end(&mut data).map_err(|e|e.to_string())?;
            total=total.checked_add(data.len()).filter(|&n|n<=MAX_LIBRARY).ok_or("compute library byte budget")?;
            result.insert(ComputePackage::parse(&data)?)?;
        }
        Ok(result)
    }
    #[cfg(test)]
    fn validated_request(data:&[u8])->Result<[&[u8];2],String>{
        let p=split::<2>(data,MAX_BLOB)?;
        containers::validate_if_container(p[0])?;containers::validate_if_container(p[1])?;
        Ok(p)
    }
    fn find(&self,key:u64,root:&[u8],code:&[u8])->Option<usize>{
        self.entries.get(&key)?.iter().position(|e|e.root==root&&e.code==code)
    }
    pub(crate) fn resolve(&mut self,data:&[u8],software:bool)->Result<Option<(ComputeIdentity,&ComputePackage)>,String>{
        let [root,code]=split::<2>(data,MAX_BLOB)?;
        let key=self.key(root,code);
        let index=match self.find(key,root,code){
            Some(index)=>index,
            None=>{
                // Misses still validate both containers before invoking the
                // compiler or returning an unsupported shader result.
                containers::validate_if_container(root)?;
                containers::validate_if_container(code)?;
                if std::env::var_os("WORMHOLE_NATIVE_COMPUTE_JIT_SCRIPT").is_none(){return Ok(None);}
                // The compiled module needs at least a five-word SPIR-V
                // header in addition to the exact root and guest code.
                let minimum=root.len().checked_add(code.len()).and_then(|n|n.checked_add(20)).ok_or("compute package overflow")?;
                self.admit_bytes(minimum)?;
                let package=compile_runtime_compute(root,code,software)?;
                // Compiler returns owned copies of the validated identity.
                // Keep full-byte equality even if that implementation changes.
                if package.root!=root||package.code!=code{return Err("compiled identity mismatch".into());}
                let index=self.insert_keyed(key,package)?;
                println!("V06 COMPUTE_JIT_COMPILE packages={}",self.count);
                index
            }
        };
        let package=self.entries.get(&key).and_then(|b|b.get(index)).ok_or("compute index missing")?;
        Ok(Some(((key,index),package)))
    }
    #[cfg(test)]
    pub(crate) fn lookup(&self,data:&[u8])->Result<Option<(ComputeIdentity,&ComputePackage)>,String>{
        let [root,code]=Self::validated_request(data)?;
        let key=self.key(root,code);
        Ok(self.find(key,root,code).map(|index|((key,index),&self.entries[&key][index])))
    }
}
// The existing pipeline layout represents exactly one root UAV and its
// two SGPR address words. Do not silently drop any additional user data.
fn runtime_compute_code<'a>(root:&[u8],code:&'a [u8])->Result<(&'a [u8],bool,Option<crate::rootsig::InlineComputeLayout>),String>{
    use crate::rootsig::Binding;
    let r=containers::root_signature(root)?;
    let inline=if std::env::var("WORMHOLE_NATIVE_INLINE_ROOTS").as_deref()==Ok("1"){
        Some(crate::rootsig::inline_compute_layout_profile(&r,std::env::var("WORMHOLE_NATIVE_BUFFER_TABLES").as_deref()==Ok("1"))?)
    }else{
        if r.version!=1||r.flags!=0||!r.static_samplers.is_empty()||r.parameters.len()!=1||
            r.parameters[0].visibility!=0||r.parameters[0].binding!=(Binding::Address{kind:4,register:0,space:0,flags:0}){
            return Err("unsupported runtime compute root ABI".into());
        }
        None
    };
    if containers::xdat_compute_profile(code).is_ok(){
        if inline.is_some(){return Err("XDAT inline user-data metadata unresolved".into());}
        return Ok((code,true,None));
    }
    let c=containers::compute_container(code)?;
    if c.threads!=[64,1,1]{return Err("unsupported runtime compute workgroup".into());}
    if let Some(config)=c.native.config{
        let state=containers::ComputeState::from_config(config)?;
        // Only the already-supported two-user-SGPR address ABI: no scratch,
        // group ID SGPRs, LDS allocation or additional work-item ID VGPRs.
        // Match the documented floating-point mode; scheduling and register
        // allocation hints do not become guest root data.
        let allowed_rsrc1=0x0000_003f|0x000f_f000|(1<<21)|(7<<29);
        if state.wave!=64||state.rsrc2!=inline.as_ref().map_or(4,|p|p.user_sgprs*2)||config[2]!=0||config[4]!=1||
            state.rsrc1&!allowed_rsrc1!=0||state.rsrc1&0x002f_f000!=0x002c_0000{
            return Err("unsupported FSPX dispatch register profile".into());
        }
    }else if inline.is_some()||c.waves!=Some((64,64)){
        return Err("missing unambiguous wave metadata".into());
    }
    if c.native.code.len()>MAX_BLOB{return Err("runtime code limit".into());}
    Ok((c.native.code,false,inline))
}
fn compile_runtime_compute(root:&[u8],code:&[u8],software:bool)->Result<ComputePackage,String>{
    use std::{process::Command,path::PathBuf};
    let (raw,xdat,inline)=runtime_compute_code(root,code)?;
    let script=PathBuf::from(std::env::var_os("WORMHOLE_NATIVE_COMPUTE_JIT_SCRIPT").ok_or("runtime compiler not configured")?);
    let source=PathBuf::from(std::env::var_os("WORMHOLE_NATIVE_COMPUTE_JIT_SOURCE").ok_or("runtime compiler source not configured")?);
    if !script.is_absolute()||!script.is_file()||!source.is_absolute()||!source.is_dir(){
        return Err("runtime compiler paths must be absolute and available".into());
    }
    // The pinned Python compiler has its own 240-second deadline. Keep
    // a slightly larger host watchdog and an independent output bound.
    let mut command=Command::new("timeout");
    command.args(["--kill-after=5s","255s","python3","-I","-B"]).arg(script).arg("--source").arg(source);
    if software{command.arg("--software-integer");}
    if let Some(p)=&inline{
        let mut kinds=vec![b'-';p.user_sgprs as usize];
        for &(kind,start,count) in &p.parameters{
            let at=start as usize;
            if kind==0{kinds[at]=b't';}else if kind==1{kinds[at..at+count as usize].fill(b'c');}else{kinds[at]=b'l';kinds[at+1]=b'h';}
        }
        let kinds=String::from_utf8(kinds).map_err(|e|e.to_string())?;
        command.arg("--user-sgprs").arg(p.user_sgprs.to_string()).arg(format!("--root-kinds={kinds}"));
    }
    if xdat{
        let helper=PathBuf::from(std::env::var_os("WORMHOLE_NATIVE_XDAT_HELPER").ok_or("runtime XDAT decoder not configured")?);
        if !helper.is_absolute()||!helper.is_file(){return Err("XDAT decoder path must be absolute".into());}
        command.arg("--xdat-helper").arg(helper);
    }
    let _permit=crate::compiler_scheduler::acquire()?;
    let output=crate::compiler_scheduler::bounded_process(command,raw,MAX_BLOB)?;
    if output.len()<20{return Err("runtime translation rejected".into());}
    let words=ash::util::read_spv(&mut Cursor::new(output)).map_err(|e|e.to_string())?;
    Ok(ComputePackage{root:root.to_vec(),code:code.to_vec(),words,inline})
}
#[cfg(test)]
mod compute_library_tests{
    use super::*;
    fn packet(root:&[u8],code:&[u8])->Vec<u8>{
        let mut p=Vec::new();p.extend((root.len() as u32).to_le_bytes());p.extend((code.len() as u32).to_le_bytes());p.extend(root);p.extend(code);p
    }
    #[test]fn rejected_insertions_do_not_grow_index(){
        let mut l=ComputeLibrary{hasher:RandomState::new(),entries:HashMap::new(),count:0,bytes:MAX_LIBRARY-25};
        let make=|code:u32|ComputePackage{root:vec![1],code:code.to_le_bytes().to_vec(),words:vec![0;5],inline:None};
        assert_eq!(l.insert_keyed(42,make(0)).unwrap(),0);
        assert_eq!(l.bytes,MAX_LIBRARY);
        for key in 100..10000{assert!(l.insert_keyed(key,make(key as u32)).is_err());}
        assert_eq!(l.entries.len(),1);assert_eq!(l.count,1);assert_eq!(l.bytes,MAX_LIBRARY);
        assert!(l.admit_bytes(1).is_err());
        assert_eq!(l.find(42,&[1],&0u32.to_le_bytes()),Some(0));
        l.bytes=0;l.count=1024;
        for key in 100..10000{assert!(l.insert_keyed(key,make(key as u32)).is_err());}
        assert_eq!(l.entries.len(),1);
    }
    #[test]fn exact_compute_hit_requires_validated_immutable_entry(){
        let mut l=ComputeLibrary{hasher:RandomState::new(),entries:HashMap::new(),count:0,bytes:0};
        let malformed=b"DXBC";
        assert!(l.insert(ComputePackage{root:malformed.to_vec(),code:vec![2],words:vec![1],inline:None}).is_err());
        assert!(l.insert(ComputePackage{root:vec![1],code:malformed.to_vec(),words:vec![1],inline:None}).is_err());
        assert_eq!(l.count,0);
        assert!(l.resolve(&packet(malformed,&[2]),false).is_err());
        assert!(l.resolve(&packet(&[1],malformed),false).is_err());
        // Valid bounded DXBC with one opaque 4-byte part.
        let dxbc:Vec<u8>=[0x43425844u32,0,0,0,0,1,48,1,36,0x41414141,4,7]
            .into_iter().flat_map(u32::to_le_bytes).collect();
        l.insert(ComputePackage{root:dxbc.clone(),code:dxbc.clone(),words:vec![1],inline:None}).unwrap();
        let data=packet(&dxbc,&dxbc);
        for _ in 0..4096{
            let (_,p)=l.resolve(&data,false).unwrap().unwrap();
            assert_eq!(p.words,[1]);
        }
        let mut trailing=data.clone();trailing.push(0);
        assert!(l.resolve(&trailing,false).is_err());
        assert_eq!(l.count,1);
    }
    #[test]fn indexed_exact_identity(){
        let mut l=ComputeLibrary{hasher:RandomState::new(),entries:HashMap::new(),count:0,bytes:0};
        for i in 0..1024u32{l.insert(ComputePackage{root:vec![1],code:i.to_le_bytes().to_vec(),words:vec![i],inline:None}).unwrap();}
        let mut identities=std::collections::BTreeSet::new();
        for i in 0..1024u32{
            let request=packet(&[1],&i.to_le_bytes());
            let (identity,p)=l.lookup(&request).unwrap().unwrap();
            assert_eq!(p.words,[i]);assert!(identities.insert(identity));
            assert_eq!(l.lookup(&request).unwrap().unwrap().0,identity);
        }
        for i in [0u32,511,1023]{
            let data=packet(&[1],&i.to_le_bytes());
            let identity=l.lookup(&data).unwrap().unwrap().0;
            let (resolved,p)=l.resolve(&data,false).unwrap().unwrap();
            assert_eq!(resolved,identity);assert_eq!(p.words,[i]);
        }
        assert_eq!(l.count,1024);
        assert!(l.lookup(&packet(&[2],&3u32.to_le_bytes())).unwrap().is_none());
        assert!(l.lookup(&packet(&[1],&1024u32.to_le_bytes())).unwrap().is_none());
        assert!(l.insert(ComputePackage{root:vec![1],code:3u32.to_le_bytes().to_vec(),words:vec![999],inline:None}).is_err());
    }
}
