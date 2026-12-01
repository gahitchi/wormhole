// SPDX-License-Identifier: GPL-3.0-only
//! Checked DXBC directory and native compute metadata. No ISA execution.
//! Preserve the full bytes as registry identity, including unknown parts.
const MAX_PARTS:usize=4096;
fn word(data:&[u8],at:usize)->Result<usize,String>{
    let bytes=data.get(at..at.checked_add(4).ok_or("offset overflow")?).ok_or("truncated field")?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
}
fn end(start:usize,size:usize,limit:usize)->Result<usize,String>{
    start.checked_add(size).filter(|&n|n<=limit).ok_or("extent out of range".into())
}
fn disjoint(spans:&mut [(usize,usize)])->Result<(),String>{
    spans.sort_unstable();
    if spans.windows(2).any(|p|p[0].1>p[1].0){return Err("overlapping sections".into());}
    Ok(())
}
#[derive(Clone,Copy,Debug)]
struct Part<'a>{tag:[u8;4],body:&'a [u8]}
fn parts(data:&[u8])->Result<Vec<Part<'_>>,String>{
    if data.len()<32||!data.starts_with(b"DXBC")||word(data,20)?!=1||word(data,24)?!=data.len(){return Err("invalid DXBC envelope".into());}
    let count=word(data,28)?;
    if count==0||count>MAX_PARTS{return Err("DXBC part count".into());}
    let floor=end(32,count*4,data.len())?;
    let mut spans=Vec::with_capacity(count);
    let mut native=false;
    let mut root=false;
    let mut result=Vec::with_capacity(count);
    for i in 0..count{
        let at=word(data,32+4*i)?;
        if at<floor{return Err("DXBC part overlaps directory".into());}
        let body=end(at,8,data.len())?;
        let limit=end(body,word(data,at+4)?,data.len())?;
        spans.push((at,limit));
        result.push(Part{tag:data[at..at+4].try_into().unwrap(),body:&data[body..limit]});
        if &data[at..at+4]==b"RTS0"{
            if root{return Err("duplicate root signature part".into());}
            root=true;crate::rootsig::parse(&data[body..limit])?;
        }
        if &data[at..at+4]==b"FSPX"||(&data[at..at+4]==b"ACCC"&&data[body..limit].starts_with(b"FSPX")){
            if native{return Err("duplicate native program part".into());}
            native=true;validate_fspx(&data[body..limit])?;
        }
    }
    disjoint(&mut spans)?;
    Ok(result)
}
pub(crate) fn validate_dxbc(data:&[u8])->Result<(),String>{parts(data).map(|_|())}
pub(crate) fn root_signature(data:&[u8])->Result<crate::rootsig::Signature,String>{
    let p=parts(data)?;crate::rootsig::parse(single(&p,*b"RTS0")?)
}
#[derive(Debug)]
pub struct Fspx<'a>{pub code:&'a [u8],pub config:Option<[u32;7]>}
fn validate_fspx(data:&[u8])->Result<(),String>{parse_fspx(data).map(|_|())}
pub fn parse_fspx(data:&[u8])->Result<Fspx<'_>,String>{
    if data.len()<16||!data.starts_with(b"FSPX")||word(data,4)?!=1||word(data,12)?!=data.len(){return Err("invalid FSPX envelope".into());}
    let count=word(data,8)?;
    if count==0||count>MAX_PARTS{return Err("FSPX section count".into());}
    let floor=end(16,count*16,data.len())?;
    let mut spans=Vec::with_capacity(count);
    let mut code=None;let mut config=None;
    for i in 0..count{
        let at=16+i*16;let kind=word(data,at)?;let start=word(data,at+4)?;let len=word(data,at+8)?;
        let limit=end(start,len,data.len())?;
        if len!=0{if start<floor{return Err("FSPX section overlaps directory".into());}spans.push((start,limit));}
        match kind{
            0=>{
                if config.is_some()||len<28{return Err("invalid FSPX configuration".into());}
                let mut words=[0;7];
                for (i,w) in words.iter_mut().enumerate(){*w=word(data,start+4*i)? as u32;}
                config=Some(words);
            },
            6=>{if code.is_some()||len==0||len%4!=0{return Err("invalid FSPX code".into());}code=Some(&data[start..limit]);},
            _=>{}
        }
    }
    disjoint(&mut spans)?;
    Ok(Fspx{code:code.ok_or("missing FSPX code")?,config})
}
#[derive(Debug)]
pub struct Compute<'a>{
    pub native:Fspx<'a>,pub threads:[u32;3],pub waves:Option<(u32,u32)>,
}
/// Dispatch-state fields cross-checked against upstream FSPX format notes.
/// Preserve the complete raw register words; no guessed descriptor mapping.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct ComputeState{pub threads:[u32;3],pub wave:u32,pub rsrc1:u32,pub rsrc2:u32}
impl ComputeState{
    pub fn from_config(w:[u32;7])->Result<Self,String>{
        let threads=[w[3]&0xffff,w[3]>>16,w[4]&0xffff];
        if threads.iter().try_fold(1u32,|a,&n|a.checked_mul(n)).filter(|&n|n>0&&n<=1024).is_none(){return Err("invalid FSPX state workgroup".into());}
        Ok(Self{threads,wave:if w[4]&(1<<20)!=0{32}else{64},rsrc1:w[5],rsrc2:w[6]})
    }
}
fn single<'a>(parts:&[Part<'a>],tag:[u8;4])->Result<&'a [u8],String>{
    let mut it=parts.iter().filter(|p|p.tag==tag);
    let body=it.next().ok_or("missing required shader part")?.body;
    if it.next().is_some(){return Err("duplicate shader part".into());}
    Ok(body)
}
/// Only a single FSPX compute program with explicit PSV0 thread metadata.
/// Unknown native variants or missing stage metadata are not guessed.
pub fn compute_container(data:&[u8])->Result<Compute<'_>,String>{
    // Slot 67 supplies the native state and code directly, without PSV0.
    if data.starts_with(b"FSPX"){
        let native=parse_fspx(data)?;
        let state=ComputeState::from_config(native.config.ok_or("bare FSPX missing dispatch state")?)?;
        return Ok(Compute{native,threads:state.threads,waves:Some((state.wave,state.wave))});
    }
    let parts=parts(data)?;
    let psv=single(&parts,*b"PSV0")?;
    let size=word(psv,0)?;
    let runtime=&psv[4..end(4,size,psv.len())?];
    if runtime.len()<48||runtime[24]!=5{return Err("missing PSV0 compute runtime metadata".into());}
    let threads=[word(runtime,36)? as u32,word(runtime,40)? as u32,word(runtime,44)? as u32];
    let group=threads.iter().try_fold(1u32,|a,&b|a.checked_mul(b)).ok_or("thread count overflow")?;
    if group==0||group>1024{return Err("invalid compute workgroup".into());}
    let min=word(runtime,16)? as u32;let max=word(runtime,20)? as u32;
    if min>max{return Err("invalid PSV0 wave bounds".into());}
    let waves=if min==0&&(max==0||max==u32::MAX){None}else{Some((min,max))};
    // Real native DXBC uses ACCC; retain FSPX only as the legacy fixture tag.
    let mut native=parts.iter().filter(|p|p.tag==*b"ACCC"||p.tag==*b"FSPX");
    let part=native.next().ok_or("missing FSPX native part")?;
    if native.next().is_some(){return Err("ambiguous native compute part".into());}
    let native=parse_fspx(part.body)?;
    if part.tag==*b"ACCC"&&native.config.is_none(){return Err("ACCC dispatch state missing".into());}
    if let Some(config)=native.config{
        let state=ComputeState::from_config(config)?;
        if state.threads!=threads||waves.is_some_and(|(lo,hi)|state.wave<lo||state.wave>hi){
            return Err("FSPX dispatch state conflicts with PSV0".into());
        }
    }
    Ok(Compute{native,threads,waves})
}
/// XDAT must be a single native compute DXIL program container. Wave
/// selection is only accepted when independently explicit in PSV0.
pub(crate) fn xdat_compute_profile(data:&[u8])->Result<(),String>{
    let p=parts(data)?;
    if p.iter().any(|x|x.tag==*b"ACCC"||x.tag==*b"FSPX"){return Err("ambiguous native container".into());}
    let dxil=single(&p,*b"DXIL")?;
    if word(dxil,0)?>>16!=5||dxil.get(8..12)!=Some(b"DXIL")||dxil.get(24..28)!=Some(b"XDAT"){
        return Err("not an XDAT compute program".into());
    }
    let psv=single(&p,*b"PSV0")?;
    let runtime=&psv[4..end(4,word(psv,0)?,psv.len())?];
    if runtime.len()<48||runtime[24]!=5||[word(runtime,36)?,word(runtime,40)?,word(runtime,44)?]!=[64,1,1]||
        word(runtime,16)?!=64||word(runtime,20)?!=64{return Err("XDAT runtime ABI requires explicit wave64 and 64x1x1".into());}
    Ok(())
}
pub(crate) fn validate_if_container(data:&[u8])->Result<(),String>{
    if data.starts_with(b"DXBC"){validate_dxbc(data)}else{Ok(())}
}
#[cfg(test)]
mod tests{
    use super::*;
    fn bytes(words:&[u32])->Vec<u8>{words.iter().flat_map(|x|x.to_le_bytes()).collect()}
    #[test]fn checked_dxbc(){
        let d=bytes(&[0x43425844,0,0,0,0,1,52,2,40,44,0x41414141,4,0]);
        assert!(validate_dxbc(&d).is_err()); // second part overlaps first
        let d=bytes(&[0x43425844,0,0,0,0,1,48,1,36,0x41414141,4,7]);
        assert!(validate_dxbc(&d).is_ok());
        for i in 0..d.len(){assert!(validate_dxbc(&d[..i]).is_err());}
        let mut bad=d.clone();bad[32]=0;assert!(validate_dxbc(&bad).is_err());
    }
    #[test]fn compute_metadata(){
        let code=bytes(&[0xbf810000]);
        let fspx=bytes(&[0x58505346,1,1,36,6,32,4,0,0xbf810000]);
        let mut psv=vec![0u8;52];psv[..4].copy_from_slice(&48u32.to_le_bytes());
        psv[20..24].copy_from_slice(&64u32.to_le_bytes());psv[24..28].copy_from_slice(&64u32.to_le_bytes());
        psv[28]=5;psv[40..44].copy_from_slice(&64u32.to_le_bytes());psv[44]=1;psv[48]=1;
        let size=40+8+fspx.len()+8+psv.len();
        let mut d=bytes(&[0x43425844,0,0,0,0,1,size as u32,2,40,(48+fspx.len()) as u32]);
        d.extend(b"FSPX");d.extend((fspx.len() as u32).to_le_bytes());d.extend(&fspx);
        d.extend(b"PSV0");d.extend((psv.len() as u32).to_le_bytes());let at=d.len();d.extend(&psv);
        let m=compute_container(&d).unwrap();
        assert_eq!(m.native.code,code.as_slice());assert_eq!(m.threads,[64,1,1]);assert_eq!(m.waves,Some((64,64)));
        for i in 0..d.len(){assert!(compute_container(&d[..i]).is_err());}
        d[at+28]=0;assert!(compute_container(&d).is_err());d[at+28]=5;
        d[at+40..at+44].copy_from_slice(&u32::MAX.to_le_bytes());assert!(compute_container(&d).is_err());
    }
    #[test]fn accc_configured_container(){
        let state=[0,0,0,0x00010040,1,0x402c0000,4];
        let fspx=bytes(&[0x58505346,1,2,80,0,48,28,0,6,76,4,0,0,0,0,0x00010040,1,0x402c0000,4,0xbf810000]);
        let mut psv=vec![0u8;52];psv[..4].copy_from_slice(&48u32.to_le_bytes());psv[28]=5;psv[40]=64;psv[44]=1;psv[48]=1;
        let size=40+8+fspx.len()+8+psv.len();
        let mut d=bytes(&[0x43425844,0,0,0,0,1,size as u32,2,40,(48+fspx.len()) as u32]);
        d.extend(b"ACCC");d.extend((fspx.len() as u32).to_le_bytes());d.extend(&fspx);
        d.extend(b"PSV0");d.extend((psv.len() as u32).to_le_bytes());let at=d.len();d.extend(&psv);
        let bare=compute_container(&fspx).unwrap();assert_eq!(bare.threads,[64,1,1]);assert_eq!(bare.waves,Some((64,64)));
        let c=compute_container(&d).unwrap();
        assert_eq!(c.native.config,Some(state));assert_eq!(c.waves,None);
        assert_eq!(ComputeState::from_config(state).unwrap(),ComputeState{threads:[64,1,1],wave:64,rsrc1:0x402c0000,rsrc2:4});
        // Unconstrained PSV0 can use state wave, but contradictory declared
        // wave or dimensions cannot be silently ignored.
        d[at+20..at+24].copy_from_slice(&32u32.to_le_bytes());d[at+24..at+28].copy_from_slice(&32u32.to_le_bytes());
        assert!(compute_container(&d).is_err());
        d[at+20..at+28].fill(0);d[at+40]=32;assert!(compute_container(&d).is_err());
        d[at+40]=64;assert!(compute_container(&d).is_ok());
    }
    #[test]fn checked_fspx(){
        let d=bytes(&[0x58505346,1,1,36,6,32,4,0,0xbf810000]);
        assert!(validate_fspx(&d).is_ok());
        let mut bad=d.clone();bad[20]=16;assert!(validate_fspx(&bad).is_err());
        let mut bad=d.clone();bad[24]=3;assert!(validate_fspx(&bad).is_err());
    }
}
