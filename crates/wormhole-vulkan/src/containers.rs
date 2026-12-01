// SPDX-License-Identifier: GPL-3.0-only
//! Strict bounded directory validation; not a semantic shader decoder.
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
pub(crate) fn validate_dxbc(data:&[u8])->Result<(),String>{
    if data.len()<32||!data.starts_with(b"DXBC")||word(data,20)?!=1||word(data,24)?!=data.len(){return Err("invalid DXBC envelope".into());}
    let count=word(data,28)?;
    if count==0||count>MAX_PARTS{return Err("DXBC part count".into());}
    let floor=end(32,count*4,data.len())?;
    let mut spans=Vec::with_capacity(count);
    let mut native=false;
    let mut root=false;
    for i in 0..count{
        let at=word(data,32+4*i)?;
        if at<floor{return Err("DXBC part overlaps directory".into());}
        let body=end(at,8,data.len())?;
        let limit=end(body,word(data,at+4)?,data.len())?;
        spans.push((at,limit));
        if &data[at..at+4]==b"RTS0"{
            if root{return Err("duplicate root signature part".into());}
            root=true;crate::rootsig::parse(&data[body..limit])?;
        }
        if &data[at..at+4]==b"FSPX"{
            if native{return Err("duplicate native program part".into());}
            native=true;validate_fspx(&data[body..limit])?;
        }
    }
    disjoint(&mut spans)
}
fn validate_fspx(data:&[u8])->Result<(),String>{
    if data.len()<16||!data.starts_with(b"FSPX")||word(data,4)?!=1||word(data,12)?!=data.len(){return Err("invalid FSPX envelope".into());}
    let count=word(data,8)?;
    if count==0||count>MAX_PARTS{return Err("FSPX section count".into());}
    let floor=end(16,count*16,data.len())?;
    let mut spans=Vec::with_capacity(count);
    let (mut code,mut config)=(false,false);
    for i in 0..count{
        let at=16+i*16;let kind=word(data,at)?;let start=word(data,at+4)?;let len=word(data,at+8)?;
        let limit=end(start,len,data.len())?;
        if len!=0{if start<floor{return Err("FSPX section overlaps directory".into());}spans.push((start,limit));}
        match kind{
            0=>{if config||len<28{return Err("invalid FSPX configuration".into());}config=true;},
            6=>{if code||len==0||len%4!=0{return Err("invalid FSPX code".into());}code=true;},
            _=>{}
        }
    }
    if !code{return Err("missing FSPX code".into());}
    disjoint(&mut spans)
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
    #[test]fn checked_fspx(){
        let d=bytes(&[0x58505346,1,1,36,6,32,4,0,0xbf810000]);
        assert!(validate_fspx(&d).is_ok());
        let mut bad=d.clone();bad[20]=16;assert!(validate_fspx(&bad).is_err());
        let mut bad=d.clone();bad[24]=3;assert!(validate_fspx(&bad).is_err());
    }
}
