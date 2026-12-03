// SPDX-License-Identifier: GPL-3.0-only
//! V06E: single authenticated loopback peer, bounded little-endian frames.
//! All GPU work is performed by the native Linux provider, not Wine D3D12.
use std::{io::{self,Read,Write},net::{TcpListener,TcpStream},fs::{File,OpenOptions},
    os::unix::fs::{OpenOptionsExt,FileExt},path::Path,time::{Duration,Instant}};
use wormhole_vulkan::provider as p;
const MAX:usize=16*1024*1024;
const SCRATCH_RETAIN:usize=1024*1024;
const INVALID:i32=-1;
const SIZE:i32=-2;
const BACKEND:i32=-3;
type Reply=std::result::Result<Vec<u8>,i32>;

struct Session{ id:Option<u64> }
impl Drop for Session{fn drop(&mut self){if let Some(id)=self.id.take(){let _=p::wh_native_close_v2(id);}}}
fn u64_at(b:&[u8],i:usize)->u64{u64::from_le_bytes(b[i..i+8].try_into().unwrap())}
fn u32_at(b:&[u8],i:usize)->u32{u32::from_le_bytes(b[i..i+4].try_into().unwrap())}
fn result(code:i32,data:Vec<u8>)->Reply{if code==0{Ok(data)}else{Err(code)}}
// Preserve existing bytes and length on reservation failure. Do not rely on
// infallible Vec growth while handling bounded but potentially large frames.
fn try_resize(buffer:&mut Vec<u8>,n:usize)->std::result::Result<(),i32>{
    if n>buffer.len(){
        // Amortize growth for recurring small requests. Large transfers
        // retain exact reservation to avoid overshooting the memory cap.
        if n<=SCRATCH_RETAIN{
            buffer.try_reserve(n-buffer.len()).map_err(|_|SIZE)?;
        }else{
            buffer.try_reserve_exact(n-buffer.len()).map_err(|_|SIZE)?;
        }
    }
    buffer.resize(n,0);Ok(())
}
fn zeroed(n:usize)->Reply{
    let mut buffer=Vec::new();try_resize(&mut buffer,n)?;Ok(buffer)
}
fn dispatch(s:&mut Session,dir:&[u8],arena:&File,op:u32,b:&[u8],scratch:&mut Vec<u8>)->Reply{
    if op==1{
        if s.id.is_some()||b.len()!=4{return Err(INVALID);}
        let mut id=0;
        let code=unsafe{p::wh_native_open_v2(dir.as_ptr(),dir.len(),u32_at(b,0),&mut id)};
        if code==0{s.id=Some(id);}
        return result(code,vec![]);
    }
    let id=s.id.ok_or(INVALID)?;
    match op{
        2 if b.is_empty()=>{s.id=None;result(p::wh_native_close_v2(id),vec![])},
        3 if (16..=4+wormhole_vulkan::commands::MAX_INPUT).contains(&b.len())=>{
            let n=u32_at(b,0) as usize;if n==0||n>MAX{return Err(INVALID);}
            let mut out=zeroed(n)?;
            let code=unsafe{p::wh_native_submit_v2(id,b[4..].as_ptr(),b.len()-4,out.as_mut_ptr(),n)};
            result(code,out)
        },
        4 if b.is_empty()=>{let mut t=0;let code=unsafe{p::wh_native_timeline_v2(id,&mut t)};result(code,t.to_le_bytes().to_vec())},
        10 if b.len()==8=>{let mut buf=0;let code=unsafe{p::wh_native_buffer_create_v2(id,u64_at(b,0),&mut buf)};result(code,buf.to_le_bytes().to_vec())},
        11 if (17..=16+MAX).contains(&b.len())=>result(unsafe{p::wh_native_buffer_write_v2(id,u64_at(b,0),u64_at(b,8),b[16..].as_ptr(),b.len()-16)},vec![]),
        12 if b.len()==20=>{
            let n=u32_at(b,16) as usize;
            p::native_buffer_read_owned(id,u64_at(b,0),u64_at(b,8),n)
        },
        13 if b.len()==28=>result(p::wh_native_buffer_fill_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),u32_at(b,24)),vec![]),
        14 if b.len()==40=>result(p::wh_native_buffer_copy_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),u64_at(b,24),u64_at(b,32)),vec![]),
        15 if b.len()==8=>result(p::wh_native_buffer_destroy_v2(id,u64_at(b,0)),vec![]),
        16 if !b.is_empty()&&b.len()%40==0&&b.len()<=4096*40=>
            result(unsafe{p::wh_native_buffer_copy_many_v2(id,b.as_ptr(),b.len())},vec![]),
        20 if b.len()==8=>{let mut image=0;let code=unsafe{p::wh_native_image_create_v2(id,u32_at(b,0),u32_at(b,4),&mut image)};result(code,image.to_le_bytes().to_vec())},
        20 if b.len()==12=>{let mut image=0;let code=unsafe{p::wh_native_image_create_format_v2(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),&mut image)};result(code,image.to_le_bytes().to_vec())},
        21 if !b.is_empty()&&b.len()%48==0&&b.len()<=256*48=>result(unsafe{p::wh_native_image_batch_v2(id,b.as_ptr(),b.len())},vec![]),
        22 if b.len()==8=>result(p::wh_native_image_destroy_v2(id,u64_at(b,0)),vec![]),
        23 if (15..=3*1024*1024+12).contains(&b.len())=>{let mut pipeline=0;let code=unsafe{p::wh_native_graphics_create_v2(id,b.as_ptr(),b.len(),&mut pipeline)};result(code,pipeline.to_le_bytes().to_vec())},
        39 if (19..=3*1024*1024+16).contains(&b.len())=>{let mut pipeline=0;let code=unsafe{p::wh_native_graphics_create_format_v2(id,b[4..].as_ptr(),b.len()-4,u32_at(b,0),&mut pipeline)};result(code,pipeline.to_le_bytes().to_vec())},
        24 if b.len()==8=>result(p::wh_native_graphics_destroy_v2(id,u64_at(b,0)),vec![]),
        25 if b.len()==8=>{let mut h=0;let code=unsafe{p::wh_native_heap_create_v2(id,u64_at(b,0),&mut h)};result(code,h.to_le_bytes().to_vec())},
        26 if b.len()==8=>result(p::wh_native_heap_destroy_v2(id,u64_at(b,0)),vec![]),
        27 if b.len()==24=>{let mut v=0;let code=unsafe{p::wh_native_placed_create_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),&mut v)};result(code,v.to_le_bytes().to_vec())},
        28 if b.len()==8=>result(p::wh_native_placed_destroy_v2(id,u64_at(b,0)),vec![]),
        29 if b.len()==8=>{let mut v=0;let code=unsafe{p::wh_native_committed_create_v2(id,u64_at(b,0),&mut v)};result(code,v.to_le_bytes().to_vec())},
        32 if !b.is_empty()&&b.len()%40==0&&b.len()<=4096*40=>{
            let mut ticket=0;let code=unsafe{p::wh_native_buffer_copy_async_v2(id,b.as_ptr(),b.len(),&mut ticket)};
            result(code,ticket.to_le_bytes().to_vec())
        },
        33 if b.len()==8=>result(p::wh_native_wait_ticket_v2(id,u64_at(b,0)),vec![]),
        34 if b.len()==16=>result(p::wh_native_present_v2(id,u64_at(b,0),u64_at(b,8)),vec![]),
        35 if (10..=2*1024*1024+8).contains(&b.len())=>{let mut pso=0;let code=unsafe{p::wh_native_compute_create_v2(id,b.as_ptr(),b.len(),&mut pso)};result(code,pso.to_le_bytes().to_vec())},
        36 if b.len()==24=>result(p::wh_native_compute_dispatch_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16)),vec![]),
        37 if b.len()==8=>result(p::wh_native_compute_destroy_v2(id,u64_at(b,0)),vec![]),
        45 if b.len()==8=>{let mut h=0;let code=unsafe{p::wh_native_sparse_create_v2(id,u64_at(b,0),&mut h)};result(code,h.to_le_bytes().to_vec())},
        46 if b.len()==20=>result(p::wh_native_sparse_set_v2(id,u64_at(b,0),u64_at(b,8),u32_at(b,16)),vec![]),
        47 if b.len()==8=>result(p::wh_native_sparse_destroy_v2(id,u64_at(b,0)),vec![]),
        48 if b.len()==16=>{let mut h=0;let code=unsafe{p::wh_native_tile_pool_create_v2(id,u64_at(b,0),u64_at(b,8),&mut h)};result(code,h.to_le_bytes().to_vec())},
        49 if b.len()==32=>result(p::wh_native_sparse_map_tile_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),u64_at(b,24)),vec![]),
        50 if b.len()==8=>result(p::wh_native_tile_pool_destroy_v2(id,u64_at(b,0)),vec![]),
        51 if b.len()==40=>result(p::wh_native_sparse_tile_batch_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),u64_at(b,24),u64_at(b,32)),vec![]),
        52 if b.len()>4&&b.len()<=516&&(b.len()-4)%8==0=>result(unsafe{p::wh_native_buffer_residency_v2(id,u32_at(b,0),b[4..].as_ptr(),b.len()-4)},vec![]),
        53 if b.len()==12=>{let mut out=[0u64;2];let code=unsafe{p::wh_native_image_requirements_v2(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),out.as_mut_ptr())};result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())},
        54 if b.len()==8=>{let mut h=0;let code=unsafe{p::wh_native_image_heap_create_v2(id,u64_at(b,0),&mut h)};result(code,h.to_le_bytes().to_vec())},
        55 if b.len()==8=>result(p::wh_native_image_heap_destroy_v2(id,u64_at(b,0)),vec![]),
        56 if b.len()==28=>{let mut h=0;let code=unsafe{p::wh_native_image_placed_create_v2(id,u64_at(b,0),u64_at(b,8),u32_at(b,16),u32_at(b,20),u32_at(b,24),&mut h)};result(code,h.to_le_bytes().to_vec())},
        57 if b.len()==24=>{let mut h=0;let code=unsafe{p::wh_native_tile_view_create_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),&mut h)};result(code,h.to_le_bytes().to_vec())},
        58 if b.len()>8&&b.len()<=8+64*32&&(b.len()-8)%32==0=>result(unsafe{p::wh_native_sparse_regions_v2(id,u64_at(b,0),b[8..].as_ptr(),b.len()-8)},vec![]),
        44 if b.len()==24=>{let mut table=0;let code=unsafe{p::wh_native_table_snapshot_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),&mut table)};result(code,table.to_le_bytes().to_vec())},
        41 if !b.is_empty()&&b.len()<=1024*1024=>{let mut layout=vec![0u8;128];let code=unsafe{p::wh_native_inline_layout_v2(id,b.as_ptr(),b.len(),layout.as_mut_ptr())};result(code,layout)},
        40 if !b.is_empty()&&b.len()%56==0&&b.len()<=6464*56=>result(unsafe{p::wh_native_ordered_batch_v2(id,b.as_ptr(),b.len())},vec![]),
        38 if !b.is_empty()&&b.len()%24==0&&b.len()<=64*24=>result(unsafe{p::wh_native_compute_batch_v2(id,b.as_ptr(),b.len())},vec![]),
        // Arena access is serialized by the authenticated request/reply
        // stream. No addresses from the PE process enter Vulkan.
        30|31 if b.len()==20=>{
            let buffer=u64_at(b,0);let offset=u64_at(b,8);let n=u32_at(b,16) as usize;
            if n==0||n>MAX{return Err(INVALID);}
            // Keep a private staging copy: rejected readbacks must not
            // modify shared guest memory, and uploads must not borrow a
            // concurrently writable mapping as an immutable Rust slice.
            if op==30{
                try_resize(scratch,n)?;
                let data=&mut scratch[..];
                arena.read_exact_at(data,0).map_err(|_|BACKEND)?;
                let code=unsafe{p::wh_native_buffer_write_v2(id,buffer,offset,data.as_ptr(),n)};
                if code!=0{return Err(code);}
            }else{
                // Reuse the provider's validated, owned snapshot rather
                // than allocating and copying into a second staging buffer.
                let data=p::native_buffer_read_owned(id,buffer,offset,n)?;
                arena.write_all_at(&data,0).map_err(|_|BACKEND)?;
            }
            println!("V06M ARENA {} bytes={n}",if op==30{"UPLOAD"}else{"READBACK"});
            Ok(vec![])
        },
        _=>Err(INVALID)
    }
}
fn reply(stream:&mut impl Write,r:Reply)->io::Result<()>{
    let (status,data)=match r{Ok(data)=>(0,data),Err(code)=>(code,vec![])};
    // Most control replies are empty, a handle, or a small metadata record.
    // Send their entire frame in one write_all; keep bulk data copy-free.
    let mut frame=[0u8;264];
    frame[..4].copy_from_slice(&status.to_le_bytes());
    frame[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
    if data.len()<=256{
        frame[8..8+data.len()].copy_from_slice(&data);
        stream.write_all(&frame[..8+data.len()])
    }else{
        stream.write_all(&frame[..8])?;
        stream.write_all(&data)
    }
}
fn trim_scratch(buffer:&mut Vec<u8>){
    if buffer.capacity()>SCRATCH_RETAIN{*buffer=Vec::new();}
}
#[cfg(test)]
mod transport_tests{
    use super::*;
    #[derive(Default)]
    struct ShortWriter{bytes:Vec<u8>,calls:usize}
    impl Write for ShortWriter{
        fn write(&mut self,bytes:&[u8])->io::Result<usize>{
            self.calls+=1;
            let n=bytes.len().min(7);
            self.bytes.extend_from_slice(&bytes[..n]);Ok(n)
        }
        fn flush(&mut self)->io::Result<()>{Ok(())}
    }
    #[test]fn exact_frames_with_short_writes(){
        for n in [0,8,128,256,257,4096]{
            let payload:Vec<u8>=(0..n).map(|i|(i%251) as u8).collect();
            let mut writer=ShortWriter::default();
            reply(&mut writer,Ok(payload.clone())).unwrap();
            assert_eq!(&writer.bytes[..4],&0i32.to_le_bytes());
            assert_eq!(&writer.bytes[4..8],&(n as u32).to_le_bytes());
            assert_eq!(&writer.bytes[8..],payload);
        }
        let mut writer=ShortWriter::default();
        reply(&mut writer,Err(INVALID)).unwrap();
        assert_eq!(writer.bytes,[255,255,255,255,0,0,0,0]);
    }
    #[test]fn fallible_resize_preserves_state_on_failure(){
        let mut buffer=vec![7,8,9];
        assert_eq!(try_resize(&mut buffer,usize::MAX),Err(SIZE));
        assert_eq!(buffer,[7,8,9]);
        try_resize(&mut buffer,5).unwrap();
        assert_eq!(buffer,[7,8,9,0,0]);
        try_resize(&mut buffer,2).unwrap();
        assert_eq!(buffer,[7,8]);
        assert_eq!(zeroed(4).unwrap(),[0,0,0,0]);
    }
    #[test]fn incremental_small_requests_reuse_capacity(){
        let mut buffer=Vec::new();let mut changes=0;let mut previous=0;
        for n in 1..=4096{
            try_resize(&mut buffer,n).unwrap();
            assert_eq!(buffer.len(),n);
            if buffer.capacity()!=previous{changes+=1;previous=buffer.capacity();}
        }
        assert!(changes<=32);
        assert!(buffer.capacity()<=SCRATCH_RETAIN);
    }
    #[test]fn owned_readback_rejects_bad_size_or_session(){
        assert_eq!(p::native_buffer_read_owned(0,0,0,0),Err(INVALID));
        assert_eq!(p::native_buffer_read_owned(0,0,0,MAX+1),Err(INVALID));
        assert_eq!(p::native_buffer_read_owned(0,0,0,8),Err(INVALID));
        let mut output=[0x5a;8];
        assert_eq!(unsafe{p::wh_native_buffer_read_v2(0,0,0,output.as_mut_ptr(),8)},INVALID);
        assert_eq!(output,[0x5a;8]);
    }
    #[test]fn scratch_retention_bound(){
        let mut buffer=vec![7;4096];let cap=buffer.capacity();
        trim_scratch(&mut buffer);assert_eq!(buffer.capacity(),cap);
        buffer.resize(SCRATCH_RETAIN+1,9);
        trim_scratch(&mut buffer);assert_eq!(buffer.capacity(),0);
    }
}
fn serve(mut stream:TcpStream,token:[u8;32],dir:&[u8],arena:&File)->io::Result<()>{
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    stream.set_nodelay(true)?;
    let mut hello=[0;36];stream.read_exact(&mut hello)?;
    let mut diff=0u8;for (a,b) in hello[4..].iter().zip(token){diff|=*a^b;}
    if &hello[..4]!=b"WHR2"||diff!=0{reply(&mut stream,Err(INVALID))?;return Err(io::Error::other("authentication rejected"));}
    reply(&mut stream,Ok(vec![]))?;
    let mut session=Session{id:None};
    let mut requests=0u64;
    let diagnostics=std::env::var("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS").as_deref()==Ok("1");
    let mut first_rejection=false;
    let runtime=std::env::var_os("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB").is_some();
    let mut body=Vec::new();let mut scratch=Vec::new();
    loop{
        let mut head=[0;8];
        // In runtime mode a quiet guest may be compiling shaders or loading assets.
        // Bound partially delivered frames, not the idle time between requests.
        if runtime{stream.set_read_timeout(None)?;}
        match stream.read(&mut head[..1])?{0=>break,1=>{},_=>unreachable!()}
        if runtime{stream.set_read_timeout(Some(Duration::from_secs(30)))?;}
        stream.read_exact(&mut head[1..])?;
        let op=u32_at(&head,0);let n=u32_at(&head,4) as usize;
        if n>MAX+16||(!runtime&&requests>=4096){reply(&mut stream,Err(INVALID))?;return Err(io::Error::other("frame limit"));}
        if try_resize(&mut body,n).is_err(){
            // The body is still unread; terminate rather than misinterpret it
            // as another request after reporting resource exhaustion.
            reply(&mut stream,Err(SIZE))?;
            return Err(io::Error::other("request allocation failed"));
        }
        stream.read_exact(&mut body)?;
        let r=dispatch(&mut session,dir,arena,op,&body,&mut scratch);
        trim_scratch(&mut body);trim_scratch(&mut scratch);
        let fatal=matches!(&r,Err(BACKEND|-4));
        // Record only control metadata, not request payloads or credentials.
        // A nonfatal rejection can be an intentional probe, not the blocker.
        if diagnostics {
            if let Err(code)=&r{
                if !first_rejection{
                    eprintln!("MVP RPC FIRST REJECTION request={} opcode={op} status={code}",requests+1);
                    first_rejection=true;
                }
                if fatal{eprintln!("MVP RPC FATAL request={} opcode={op} status={code}",requests+1);}
            }
        }
        reply(&mut stream,r)?;
        requests=requests.checked_add(1).ok_or_else(||io::Error::other("request counter overflow"))?;
        if fatal{return Err(io::Error::other("provider failure"));}
    }
    if session.id.is_some(){return Err(io::Error::other("peer disconnected with live session"));}
    println!("V06E HOST PASS requests={requests}");
    Ok(())
}
struct ArenaCleanup(std::path::PathBuf);
impl Drop for ArenaCleanup{fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
fn run()->std::result::Result<(),Box<dyn std::error::Error>>{
    let args:Vec<_>=std::env::args_os().skip(1).collect();
    if args.len()!=2{return Err("usage: native-host READY_FILE ABSOLUTE_SHADER_DIR".into());}
    let path=Path::new(&args[1]);let dir=path.to_str().ok_or("shader directory must be UTF-8")?;
    if !path.is_absolute()||!path.is_dir(){return Err("invalid shader directory".into());}
    let mut token=[0;32];File::open("/dev/urandom")?.read_exact(&mut token)?;
    let listener=TcpListener::bind(("127.0.0.1",0))?;
    listener.set_nonblocking(true)?;
    let port=listener.local_addr()?.port();
    let hex:String=token.iter().map(|b|format!("{b:02x}")).collect();
    let arena_path=Path::new(&args[0]).with_extension("arena");
    let arena=OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&arena_path)?;
    arena.set_len(MAX as u64)?;
    let _arena_cleanup=ArenaCleanup(arena_path);
    let mut ready=OpenOptions::new().write(true).create_new(true).mode(0o600).open(&args[0])?;
    writeln!(ready,"{port} {hex}")?;ready.sync_all()?;drop(ready);
    let start=Instant::now();
    loop{
        match listener.accept(){
            Ok((stream,_))=>{stream.set_nonblocking(false)?;serve(stream,token,dir.as_bytes(),&arena)?;break;},
            Err(e) if e.kind()==io::ErrorKind::WouldBlock&&start.elapsed()<Duration::from_secs(60)=>std::thread::sleep(Duration::from_millis(20)),
            Err(e)=>return Err(e.into())
        }
    }
    Ok(())
}
fn main(){if let Err(e)=run(){eprintln!("V06E HOST FAIL: {e}");std::process::exit(1);}}
