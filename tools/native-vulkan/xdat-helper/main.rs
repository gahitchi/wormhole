// SPDX-License-Identifier: GPL-3.0-only
//! Isolated adapter to the exact pinned Apache-2.0 TuxBox DXBC decoder.
//! All variants are exported, never choose an ambiguous executable silently.
use std::{fs::{self,File},io::Read,path::PathBuf};
use tuxbox_dxbc::{Dxbc,fssm,xdat};
const MAX_INPUT:u64=16*1024*1024;
const MAX_OUTPUT:usize=64*1024*1024;
const ABSENT:u64=0xdead_beef_dead_beef;
fn u32_at(b:&[u8],i:usize)->Result<u32,String>{
    Ok(u32::from_le_bytes(b.get(i..i.checked_add(4).ok_or("offset overflow")?).ok_or("truncated word")?.try_into().unwrap()))
}
fn u64_at(b:&[u8],i:usize)->Result<u64,String>{
    Ok(u64::from_le_bytes(b.get(i..i.checked_add(8).ok_or("offset overflow")?).ok_or("truncated word")?.try_into().unwrap()))
}
fn range(b:&[u8],start:u64,size:u64)->Result<&[u8],String>{
    let s=usize::try_from(start).map_err(|_|"offset overflow")?;
    let n=usize::try_from(size).map_err(|_|"size overflow")?;
    b.get(s..s.checked_add(n).ok_or("extent overflow")?).ok_or("extent outside image".into())
}
fn inspect_record(b:&[u8])->Result<(u64,usize,Option<[u32;3]>),String>{
    if !b.starts_with(b"FSSM\x01\x01\0\0")||u64_at(b,8)?!=b.len().checked_sub(16).ok_or("short FSSM")? as u64{return Err("invalid FSSM envelope".into());}
    let image=&b[16..];let layout=u64_at(image,0)?;
    let descriptor_len=match layout{5=>104,6=>112,_=>return Err("unknown FSSM layout".into())};
    let mut slot=None;
    for i in 0..12{
        let at=u64_at(image,8+i*8)?;
        if at==ABSENT{continue;}
        if at<104||slot.replace((i,at)).is_some(){return Err("ambiguous or header-overlapping FSSM stage".into());}
    }
    let (index,at)=slot.ok_or("no FSSM stage")?;
    let desc=range(image,at,descriptor_len)?;
    let code=u64_at(desc,0)?;let size=u64_at(desc,8)?;
    if code<at.checked_add(descriptor_len).and_then(|n|n.checked_add(16)).ok_or("descriptor overflow")?||size==0||size%4!=0{return Err("invalid FSSM code region".into());}
    range(image,code-16,size.checked_add(16).ok_or("code overflow")?)?;
    // Layout-6 slot-11 captures show XYZ at code-20, not code-12.
    // Read the three words independently of the upstream preamble view.
    // A shifted record is accepted only with matching explicit PSV0.
    let candidate=if layout==6&&index==11&&code>=20{
        let prefix=range(image,code-20,12)?;
        let dims=[u32_at(prefix,0)?,u32_at(prefix,4)?,u32_at(prefix,8)?];
        Some(dims)
    }else{None};
    Ok((layout,index,candidate))
}
fn valid_threads(t:[u32;3])->bool{
    t.iter().all(|&n|n>0)&&t.into_iter().try_fold(1u32,|a,n|a.checked_mul(n)).is_some_and(|n|n<=1024)
}
/// Prefer independent agreement with explicit PSV0. Keep support for the
/// previously qualified legacy preamble form, and never invent dimensions.
fn choose_threads(legacy:Option<[u32;3]>,shifted:Option<[u32;3]>,psv:Option<[u32;3]>)->(Option<[u32;3]>,&'static str){
    match psv{
        Some(t) if valid_threads(t)&&shifted==Some(t)=>(Some(t),"code_minus_20_psv0"),
        Some(t) if valid_threads(t)&&legacy==Some(t)=>(Some(t),"legacy_preamble_psv0"),
        Some(_)=>(None,"unresolved"),
        None=>(None,"unresolved"),
    }
}
fn main()->Result<(),Box<dyn std::error::Error>>{
    let mut args=std::env::args_os().skip(1);
    let input=PathBuf::from(args.next().ok_or("INPUT.dxbc OUTPUT_DIRECTORY required")?);
    let out=PathBuf::from(args.next().ok_or("OUTPUT_DIRECTORY required")?);
    // Diagnostic extraction is explicit and never selected by the runtime JIT.
    // Structural bounds and native code/data separation remain mandatory.
    let diagnostic=match args.next(){None=>false,Some(v) if v=="--diagnose-metadata"=>true,_=>return Err("unknown option".into())};
    if args.next().is_some()||out.exists(){return Err("unexpected arguments or existing output".into());}
    let mut bytes=Vec::new();File::open(input)?.take(MAX_INPUT+1).read_to_end(&mut bytes)?;
    if bytes.len() as u64>MAX_INPUT||u32_at(&bytes,20)?!=1||u32_at(&bytes,24)? as usize!=bytes.len()||u32_at(&bytes,28)?>4096{return Err("DXBC envelope or budget".into());}
    let dxbc=Dxbc::parse(&bytes)?;
    let mut chunks=dxbc.chunks.iter().filter(|c|&c.fourcc==b"DXIL");
    let chunk=chunks.next().ok_or("missing DXIL part")?;
    if chunks.next().is_some(){return Err("duplicate DXIL part".into());}
    let dxil=range(&bytes,chunk.offset as u64,chunk.size as u64)?;
    if dxil.get(8..12)!=Some(b"DXIL")||dxil.get(24..28)!=Some(b"XDAT")||
       (u32_at(dxil,4)? as usize).checked_mul(4)!=Some(dxil.len()){return Err("invalid native DXIL envelope".into());}
    let stage=u32_at(dxil,0)?>>16;
    let programs=xdat::programs(&dxil[24..])?;
    if programs.len()>128{return Err("variant count budget".into());}
    let mut results=Vec::with_capacity(programs.len());let mut used=0usize;
    let mut issues:Vec<&str>=Vec::new();
    for b in &programs{
        let (layout,slot,shifted)=inspect_record(b)?;
        let p=fssm::decode(b)?;
        used=used.checked_add(p.isa.len()).and_then(|n|n.checked_add(p.isa_data.len())).ok_or("decoded size overflow")?;
        if used>MAX_OUTPUT||p.isa.is_empty()||!p.isa_data.starts_with(&p.isa){return Err("decoded code budget or identity".into());}
        let threads=if stage==5&&layout==6&&slot==11{
            let [_,x,y,z]=p.preamble;
            valid_threads([x,y,z]).then_some([x,y,z])
        }else{None};
        let lds=fssm::compute_lds_bytes(b);
        results.push((p,layout,slot,threads,lds,shifted));
    }
    // Compare explicit PSV0 launch metadata against each decoded compute
    // variant. Do not select one based on shader name or directory order.
    let mut psv=dxbc.chunks.iter().filter(|c|&c.fourcc==b"PSV0");
    let mut psv_threads=None;
    if let Some(c)=psv.next(){
        if psv.next().is_some(){return Err("duplicate PSV0 part".into());}
        let body=range(&bytes,c.offset as u64,c.size as u64)?;
        if stage==5{
            psv_threads=tuxbox_dxbc::compute_threads(body);
            if psv_threads.is_none_or(|t|!valid_threads(t)){
                psv_threads=None;
                if !diagnostic{return Err("invalid compute PSV0".into());}
                issues.push("invalid_compute_psv0");
            }
        }
    }
    // Resolve the original metadata for every variant before publishing any
    // bytes. Shifted-only records without corroborating PSV0 are rejected.
    let mut resolved=Vec::with_capacity(results.len());
    for (_,layout,slot,legacy,_,shifted) in &results{
        let selected=if stage==5&&*layout==6&&*slot==11{
            choose_threads(*legacy,*shifted,psv_threads)
        }else{(None,"not_compute_layout6")};
        if stage==5&&selected.0.is_none(){
            if !diagnostic{return Err("unresolved compute launch dimensions".into());}
            issues.push("compute_fssm_threads_unverified");
        }
        resolved.push(selected);
    }
    if diagnostic&&stage==5&&psv_threads.is_none(){issues.push("compute_psv0_threads_unverified");}
    // All parsing happens before output publication.
    fs::create_dir(&out)?;
    issues.sort_unstable();issues.dedup();
    let t=psv_threads.map(|t|format!("{t:?}")).unwrap_or_else(||"null".into());
    let issues_json=issues.iter().map(|s|format!("\"{s}\"")).collect::<Vec<_>>().join(",");
    let mut manifest=format!("{{\"stage\":{stage},\"diagnostic_only\":{diagnostic},\"psv_threads\":{t},\"metadata_issues\":[{issues_json}],\"variants\":[");
    for (i,(p,layout,slot,legacy,lds,shifted)) in results.iter().enumerate(){
        let (threads,thread_source)=resolved[i];
        fs::write(out.join(format!("{i}.isa.bin")),&p.isa)?;
        fs::write(out.join(format!("{i}.data.bin")),&p.isa_data)?;
        let t=threads.map(|t|format!("{t:?}")).unwrap_or_else(||"null".into());
        let l=lds.map(|n|n.to_string()).unwrap_or_else(||"null".into());
        let legacy_json=legacy.map(|d|format!("{d:?}")).unwrap_or_else(||"null".into());
        let shifted=*shifted;
        let shifted_json=shifted.map(|d|format!("{d:?}")).unwrap_or_else(||"null".into());
        let shifted_match=shifted.is_some()&&shifted==psv_threads;
        if i!=0{manifest.push(',');}
        manifest.push_str(&format!("{{\"index\":{i},\"layout\":{layout},\"slot\":{slot},\"preamble\":{:?},\"threads\":{t},\"thread_source\":\"{thread_source}\",\"legacy_dimensions\":{legacy_json},\"lds_bytes\":{l},\"shifted_dimensions\":{shifted_json},\"shifted_matches_psv\":{shifted_match},\"isa_bytes\":{},\"data_bytes\":{}}}",p.preamble,p.isa.len(),p.isa_data.len()));
    }
    manifest.push_str("]}\n");fs::write(out.join("manifest.json"),manifest)?;
    println!("V06 XDAT EXTRACT PASS variants={}",results.len());
    Ok(())
}
