// SPDX-License-Identifier: GPL-3.0-only
//! Local checked extraction. Never executes shader bytes.
use std::{fs::{File,OpenOptions},io::{Read,Write}};
fn main()->Result<(),Box<dyn std::error::Error>>{
    let mut args=std::env::args_os().skip(1);
    let input=args.next().ok_or("expected INPUT.dxbc OUTPUT.bin")?;
    let output=args.next().ok_or("expected OUTPUT.bin")?;
    if args.next().is_some(){return Err("unexpected argument".into());}
    const MAX:u64=16*1024*1024;
    let mut data=Vec::new();File::open(input)?.take(MAX+1).read_to_end(&mut data)?;
    if data.len() as u64>MAX{return Err("container exceeds local extraction budget".into());}
    let m=wormhole_vulkan::containers::compute_container(&data)?;
    if m.native.code.len()>1024*1024{return Err("code exceeds translation budget".into());}
    let wave=m.waves.map(|(a,b)|format!("[{a},{b}]")).unwrap_or_else(||"null".into());
    let config=m.native.config.map(|x|format!("{x:?}")).unwrap_or_else(||"null".into());
    OpenOptions::new().write(true).create_new(true).open(output)?.write_all(m.native.code)?;
    println!("{{\"threads\":{:?},\"waves\":{},\"config\":{}}}",m.threads,wave,config);
    Ok(())
}
