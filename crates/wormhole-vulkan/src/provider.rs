// SPDX-License-Identifier: GPL-3.0-only
//! V06A: synchronous, bounded in-process host ABI. This is not Xbox COM.
//! The existing native executor retains ownership of every Vulkan object.
use crate::{commands,host,runtime};
use std::{path::Path,panic::{catch_unwind,AssertUnwindSafe},slice};

const INVALID: i32 = -1;
const SIZE: i32 = -2;
const BACKEND: i32 = -3;
const PANIC: i32 = -4;

/// See fixtures/native-provider-v1.h for pointer, size and lifetime rules.
#[no_mangle]
pub extern "C" fn wh_native_abi_version() -> u32 { 1 }

/// # Safety
/// Caller supplies live, readable inputs and an exclusively writable output
/// region of the specified lengths. Regions must not overlap or be mutated
/// concurrently. Calls must obey the native loader's lifetime requirements.
/// No output bytes are written until all validation and GPU checks succeed.
#[no_mangle]
pub unsafe extern "C" fn wh_native_execute_v1(
    input: *const u8, input_len: usize,
    shader_dir: *const u8, shader_dir_len: usize,
    output: *mut u8, output_len: usize,
) -> i32 {
    if input.is_null() || shader_dir.is_null() || output.is_null()
        || !(12..=commands::MAX_INPUT).contains(&input_len)
        || !(1..=4096).contains(&shader_dir_len)
        || output_len == 0 || output_len > runtime::BUDGET as usize {
        return INVALID;
    }
    let result=catch_unwind(AssertUnwindSafe(|| {
        let input=unsafe { slice::from_raw_parts(input,input_len) };
        let dir=unsafe { slice::from_raw_parts(shader_dir,shader_dir_len) };
        let dir=std::str::from_utf8(dir).map_err(|_|INVALID)?;
        if dir.as_bytes().contains(&0) || !Path::new(dir).is_absolute() { return Err(INVALID); }
        let lowered=commands::lower(input).map_err(|_|INVALID)?;
        let plan=runtime::decode(&lowered.wire).map_err(|_|INVALID)?;
        let expected=plan.reads().iter().try_fold(0usize,|n,s|n.checked_add(s.size as usize)).ok_or(SIZE)?;
        if expected != output_len { return Err(SIZE); }
        let receipt=host::execute_batch(Path::new(dir),&lowered.wire).map_err(|e| {
            eprintln!("V06A native batch failed: {e}");
            BACKEND
        })?;
        // Check the whole receipt before touching caller memory.
        if receipt.outputs.len()!=plan.reads().len()
            || receipt.outputs.iter().zip(plan.reads()).any(|(b,s)|b.len()!=s.size as usize) {
            return Err(BACKEND);
        }
        let out=unsafe { slice::from_raw_parts_mut(output,output_len) };
        let mut offset=0;
        for bytes in receipt.outputs {
            out[offset..offset+bytes.len()].copy_from_slice(&bytes);
            offset+=bytes.len();
        }
        Ok(())
    }));
    match result { Ok(Ok(()))=>0, Ok(Err(code))=>code, Err(_)=>PANIC }
}

// V06B: opaque, never-reused IDs. Serialize entry into Vulkan and ensure
// close cannot race a submission. This is a bounded experimental registry.
use std::{collections::BTreeMap,sync::{Mutex,OnceLock}};
struct Session{context:host::Context,shader_dir:std::path::PathBuf,failed:bool}
struct Sessions{next:u64,live:BTreeMap<u64,Session>}
fn sessions()->&'static Mutex<Sessions>{
    static LIVE:OnceLock<Mutex<Sessions>>=OnceLock::new();
    LIVE.get_or_init(||Mutex::new(Sessions{next:1,live:BTreeMap::new()}))
}
fn status(f:impl FnOnce()->std::result::Result<(),i32>)->i32{
    match catch_unwind(AssertUnwindSafe(f)){Ok(Ok(()))=>0,Ok(Err(e))=>e,Err(_)=>PANIC}
}
const UNSUPPORTED:i32=-5;
/// # Safety
/// Caller supplies live, disjoint input/output storage as for V1.
#[no_mangle]
pub unsafe extern "C" fn wh_native_open_v2(dir:*const u8,len:usize,features:u32,out:*mut u64)->i32{
    if dir.is_null() || out.is_null() || !(1..=4096).contains(&len) || features&!63!=0{return INVALID;}
    status(||{
        let path=std::str::from_utf8(unsafe{slice::from_raw_parts(dir,len)}).map_err(|_|INVALID)?;
        if path.as_bytes().contains(&0)||!Path::new(path).is_absolute(){return Err(INVALID);}
        let mut registry=sessions().lock().map_err(|_|PANIC)?;
        if registry.live.len()>=8{return Err(SIZE);}
        let id=registry.next;let next=id.checked_add(1).ok_or(SIZE)?;
        let context=host::Context::session(features).map_err(|e|{eprintln!("V06B open: {e}");BACKEND})?;
        registry.live.insert(id,Session{context,shader_dir:path.into(),failed:false});registry.next=next;
        unsafe{out.write_unaligned(id)};Ok(())
    })
}
/// # Safety
/// Caller supplies live, disjoint input/output storage as for V1.
#[no_mangle]
pub unsafe extern "C" fn wh_native_submit_v2(id:u64,input:*const u8,len:usize,output:*mut u8,n:usize)->i32{
    if input.is_null()||output.is_null()||!(12..=commands::MAX_INPUT).contains(&len)||n==0||n>runtime::BUDGET as usize{return INVALID;}
    status(||{
        let stream=unsafe{slice::from_raw_parts(input,len)};
        let lowered=commands::lower(stream).map_err(|_|INVALID)?;
        let plan=runtime::decode(&lowered.wire).map_err(|_|INVALID)?;
        if plan.reads().iter().try_fold(0usize,|x,s|x.checked_add(s.size as usize)).ok_or(SIZE)?!=n{return Err(SIZE);}
        let mut registry=sessions().lock().map_err(|_|PANIC)?;
        let session=registry.live.get_mut(&id).ok_or(INVALID)?;
        if session.failed{return Err(BACKEND);}
        if !session.context.supports(&plan){return Err(UNSUPPORTED);}
        let receipt=match session.context.execute(&session.shader_dir,&plan){Ok(r)=>r,Err(e)=>{session.failed=true;eprintln!("V06B submit: {e}");return Err(BACKEND);}};
        if receipt.outputs.len()!=plan.reads().len()||receipt.outputs.iter().zip(plan.reads()).any(|(b,s)|b.len()!=s.size as usize){return Err(BACKEND);}
        let out=unsafe{slice::from_raw_parts_mut(output,n)};
        let mut offset=0;
        for bytes in receipt.outputs{out[offset..offset+bytes.len()].copy_from_slice(&bytes);offset+=bytes.len();}
        Ok(())
    })
}
/// # Safety
/// out is a writable u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_timeline_v2(id:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{
        let registry=sessions().lock().map_err(|_|PANIC)?;
        let session=registry.live.get(&id).ok_or(INVALID)?;
        if session.failed{return Err(BACKEND);}
        let value=session.context.timeline().map_err(|_|BACKEND)?;
        unsafe{out.write_unaligned(value)};Ok(())
    })
}
#[no_mangle]
pub extern "C" fn wh_native_close_v2(id:u64)->i32{
    status(||{
        let mut registry=sessions().lock().map_err(|_|PANIC)?;
        let session=registry.live.remove(&id).ok_or(INVALID)?;
        session.context.close().map_err(|_|BACKEND)
    })
}
#[no_mangle]
pub extern "C" fn wh_native_session_abi_version()->u32{2}

// V06C persistent resource ABI. Resource IDs are scoped to a live session.
fn buffer_call<T>(id:u64,f:impl FnOnce(&mut crate::persistent::Store)->std::result::Result<T,crate::persistent::Error>)->std::result::Result<T,i32>{
    use crate::persistent::Error;
    let mut registry=sessions().lock().map_err(|_|PANIC)?;
    let session=registry.live.get_mut(&id).ok_or(INVALID)?;
    if session.failed{return Err(BACKEND);}
    match session.context.buffer_op(f){
        Ok(value)=>Ok(value),Err(Error::Invalid)=>Err(INVALID),Err(Error::Limit)=>Err(SIZE),
        Err(Error::Backend)=>{session.failed=true;Err(BACKEND)}
    }
}
// Only root-layout reflection and independent image requirements are
// admitted here. All resource access and destruction retain buffer_call.
fn metadata_call<T>(id:u64,f:impl FnOnce(&crate::persistent::Store)->std::result::Result<T,crate::persistent::Error>)->std::result::Result<T,i32>{
    use crate::persistent::Error;
    let mut registry=sessions().lock().map_err(|_|PANIC)?;
    let session=registry.live.get_mut(&id).ok_or(INVALID)?;
    if session.failed{return Err(BACKEND);}
    match session.context.metadata_op(f){
        Ok(value)=>Ok(value),Err(Error::Invalid)=>Err(INVALID),Err(Error::Limit)=>Err(SIZE),
        Err(Error::Backend)=>{session.failed=true;Err(BACKEND)}
    }
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_buffer_create_v2(id:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let buffer=buffer_call(id,|s|s.create(size))?;unsafe{out.write_unaligned(buffer)};Ok(())})
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_buffer_write_v2(id:u64,buffer:u64,offset:u64,data:*const u8,n:usize)->i32{
    if data.is_null()||n==0||n>crate::persistent::MAX_BYTES as usize{return INVALID;}
    status(||buffer_call(id,|s|s.write(buffer,offset,unsafe{slice::from_raw_parts(data,n)})))
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_buffer_read_v2(id:u64,buffer:u64,offset:u64,out:*mut u8,n:usize)->i32{
    if out.is_null()||n==0||n>crate::persistent::MAX_BYTES as usize{return INVALID;}
    status(||{let data=buffer_call(id,|s|s.read(buffer,offset,n))?;
        unsafe{slice::from_raw_parts_mut(out,n)}.copy_from_slice(&data);Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_buffer_fill_v2(id:u64,buffer:u64,offset:u64,size:u64,value:u32)->i32{
    status(||buffer_call(id,|s|s.fill(buffer,offset,size,value)))
}
#[no_mangle]
pub extern "C" fn wh_native_buffer_copy_v2(id:u64,src:u64,so:u64,dst:u64,doff:u64,size:u64)->i32{
    status(||buffer_call(id,|s|s.copy(src,so,dst,doff,size)))
}
#[no_mangle]
pub extern "C" fn wh_native_buffer_destroy_v2(id:u64,buffer:u64)->i32{
    status(||buffer_call(id,|s|s.destroy(buffer)))
}

/// # Safety
/// input is a readable, immutable region for the duration of this call.
/// Each little-endian record is src ID, src offset, dst ID, dst offset, bytes.
#[no_mangle]
pub unsafe extern "C" fn wh_native_buffer_copy_many_v2(id:u64,input:*const u8,len:usize)->i32{
    if input.is_null()||len==0||len%40!=0||len>4096*40{return INVALID;}
    status(||{
        let bytes=unsafe{slice::from_raw_parts(input,len)};
        let items:Vec<[u64;5]>=bytes.chunks_exact(40).map(|record|
            std::array::from_fn(|i|u64::from_le_bytes(record[i*8..i*8+8].try_into().unwrap()))).collect();
        buffer_call(id,|s|s.copy_many(&items))
    })
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_image_create_v2(id:u64,width:u32,height:u32,out:*mut u64)->i32{
    unsafe{wh_native_image_create_format_v2(id,width,height,28,out)}
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_create_format_v2(id:u64,width:u32,height:u32,dxgi:u32,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let image=buffer_call(id,|s|s.image_create(width,height,dxgi))?;unsafe{out.write_unaligned(image)};Ok(())})
}
/// # Safety
/// out points to a writable u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_create_usage_v2(id:u64,width:u32,height:u32,dxgi:u32,flags:u32,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let image=buffer_call(id,|s|s.image_create_with_usage(width,height,dxgi,flags,None))?;unsafe{out.write_unaligned(image)};Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_image_destroy_v2(id:u64,image:u64)->i32{
    status(||buffer_call(id,|s|s.image_destroy(image)))
}
/// # Safety
/// input is a valid readable byte region containing 48-byte little-endian records.
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_batch_v2(id:u64,input:*const u8,len:usize)->i32{
    if input.is_null()||len==0||len%48!=0||len>256*48{return INVALID;}
    status(||{
        let items:Vec<[u64;6]>=unsafe{slice::from_raw_parts(input,len)}.chunks_exact(48).map(|record|
            std::array::from_fn(|i|u64::from_le_bytes(record[i*8..i*8+8].try_into().unwrap()))).collect();
        buffer_call(id,|s|s.image_batch(&items))
    })
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_graphics_create_v2(id:u64,input:*const u8,len:usize,out:*mut u64)->i32{
    unsafe{wh_native_graphics_create_format_v2(id,input,len,28,out)}
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_graphics_create_format_v2(id:u64,input:*const u8,len:usize,dxgi:u32,out:*mut u64)->i32{
    if input.is_null()||out.is_null()||!(15..=3*1024*1024+12).contains(&len){return INVALID;}
    status(||{
        let data=unsafe{slice::from_raw_parts(input,len)};
        let mut registry=sessions().lock().map_err(|_|PANIC)?;
        let session=registry.live.get_mut(&id).ok_or(INVALID)?;
        let handle=session.context.buffer_op(|s|s.graphics_create(&session.shader_dir,data,dxgi))
            .map_err(|e|match e{crate::persistent::Error::Invalid=>INVALID,crate::persistent::Error::Limit=>SIZE,crate::persistent::Error::Backend=>BACKEND})?;
        unsafe{out.write_unaligned(handle)};Ok(())
    })
}
#[no_mangle]
pub extern "C" fn wh_native_graphics_destroy_v2(id:u64,pipeline:u64)->i32{
    status(||buffer_call(id,|s|s.graphics_destroy(pipeline)))
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_heap_create_v2(id:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.heap_create(size))?;unsafe{out.write_unaligned(h)};Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_heap_destroy_v2(id:u64,heap:u64)->i32{
    status(||buffer_call(id,|s|s.heap_destroy(heap)))
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_placed_create_v2(id:u64,heap:u64,offset:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let r=buffer_call(id,|s|s.placed_create(heap,offset,size))?;unsafe{out.write_unaligned(r)};Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_placed_destroy_v2(id:u64,resource:u64)->i32{
    status(||buffer_call(id,|s|s.placed_destroy(resource)))
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_committed_create_v2(id:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let r=buffer_call(id,|s|s.committed_create(size))?;unsafe{out.write_unaligned(r)};Ok(())})
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_buffer_copy_async_v2(id:u64,input:*const u8,len:usize,out:*mut u64)->i32{
    if input.is_null()||out.is_null()||len==0||len%40!=0||len>4096*40{return INVALID;}
    status(||{
        let items:Vec<[u64;5]>=unsafe{slice::from_raw_parts(input,len)}.chunks_exact(40).map(|record|
            std::array::from_fn(|i|u64::from_le_bytes(record[i*8..i*8+8].try_into().unwrap()))).collect();
        // Do not route async copies through the full-drain buffer_call.
        use crate::persistent::Error;
        let mut registry=sessions().lock().map_err(|_|PANIC)?;
        let session=registry.live.get_mut(&id).ok_or(INVALID)?;
        if session.failed{return Err(BACKEND);}
        let ticket=match session.context.copy_async_op(&items){
            Ok(ticket)=>ticket,Err(Error::Invalid)=>return Err(INVALID),
            Err(Error::Limit)=>return Err(SIZE),
            Err(Error::Backend)=>{session.failed=true;return Err(BACKEND);}
        };
        unsafe{out.write_unaligned(ticket)};Ok(())
    })
}
#[no_mangle]
pub extern "C" fn wh_native_wait_ticket_v2(id:u64,ticket:u64)->i32{
    status(||{
        let mut registry=sessions().lock().map_err(|_|PANIC)?;
        let session=registry.live.get_mut(&id).ok_or(INVALID)?;
        session.context.wait_ticket(ticket).map_err(|e|match e{
            crate::persistent::Error::Invalid=>INVALID,crate::persistent::Error::Limit=>SIZE,crate::persistent::Error::Backend=>BACKEND})
    })
}

#[no_mangle]
pub extern "C" fn wh_native_present_v2(id:u64,image:u64,token:u64)->i32{
    status(||buffer_call(id,|s|s.present(image,token)))
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_compute_create_v2(id:u64,input:*const u8,len:usize,out:*mut u64)->i32{
    if input.is_null()||out.is_null()||!(10..=2*1024*1024+8).contains(&len){return INVALID;}
    status(||{
        let data=unsafe{slice::from_raw_parts(input,len)};
        let mut registry=sessions().lock().map_err(|_|PANIC)?;
        let session=registry.live.get_mut(&id).ok_or(INVALID)?;
        let handle=session.context.buffer_op(|s|s.compute_create(&session.shader_dir,data)).map_err(|e|match e{
            crate::persistent::Error::Invalid=>INVALID,crate::persistent::Error::Limit=>SIZE,crate::persistent::Error::Backend=>BACKEND})?;
        unsafe{out.write_unaligned(handle)};Ok(())
    })
}
#[no_mangle]
pub extern "C" fn wh_native_compute_destroy_v2(id:u64,pipeline:u64)->i32{
    status(||buffer_call(id,|s|s.compute_destroy(pipeline)))
}
#[no_mangle]
pub extern "C" fn wh_native_compute_dispatch_v2(id:u64,pipeline:u64,buffer:u64,offset:u64)->i32{
    status(||buffer_call(id,|s|s.compute_dispatch(pipeline,buffer,offset)))
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_compute_batch_v2(id:u64,input:*const u8,len:usize)->i32{
    if input.is_null()||len==0||len%24!=0||len>64*24{return INVALID;}
    status(||{
        let input=unsafe{slice::from_raw_parts(input,len)};
        let items:Vec<[u64;3]>=input.chunks_exact(24).map(|p|{
            std::array::from_fn(|i|u64::from_le_bytes(p[i*8..i*8+8].try_into().unwrap()))
        }).collect();
        buffer_call(id,|s|s.compute_batch(&items))
    })
}

/// # Safety
/// input points to immutable little-endian 56-byte tagged records for len bytes.
#[no_mangle]
pub unsafe extern "C" fn wh_native_ordered_batch_v2(id:u64,input:*const u8,len:usize)->i32{
    if input.is_null()||len==0||len%56!=0||len>6464*56{return INVALID;}
    status(||{
        let input=unsafe{slice::from_raw_parts(input,len)};
        let items:Vec<[u64;7]>=input.chunks_exact(56).map(|p|std::array::from_fn(|i|u64::from_le_bytes(p[i*8..i*8+8].try_into().unwrap()))).collect();
        buffer_call(id,|s|s.ordered_batch(&items))
    })
}

/// # Safety
/// input points to immutable little-endian 56-byte tagged records and out
/// points to a writable u64. No output is published on failure.
#[no_mangle]
pub unsafe extern "C" fn wh_native_ordered_compute_async_v2(id:u64,input:*const u8,len:usize,out:*mut u64)->i32{
    if input.is_null()||out.is_null()||len==0||len%56!=0||len>6464*56{return INVALID;}
    status(||{
        use crate::persistent::Error;
        let items:Vec<[u64;7]>=unsafe{slice::from_raw_parts(input,len)}.chunks_exact(56)
            .map(|p|std::array::from_fn(|i|u64::from_le_bytes(p[i*8..i*8+8].try_into().unwrap()))).collect();
        let mut registry=sessions().lock().map_err(|_|PANIC)?;
        let session=registry.live.get_mut(&id).ok_or(INVALID)?;
        if session.failed{return Err(BACKEND);}
        let ticket=match session.context.compute_async_op(&items){
            Ok(ticket)=>ticket,Err(Error::Invalid)=>return Err(INVALID),
            Err(Error::Limit)=>return Err(SIZE),
            Err(Error::Backend)=>{session.failed=true;return Err(BACKEND);}
        };
        unsafe{out.write_unaligned(ticket)};Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_inline_layout_v2(id:u64,input:*const u8,len:usize,out:*mut u8)->i32{
    if input.is_null()||out.is_null()||len==0||len>1024*1024{return INVALID;}
    status(||{
        let input=unsafe{slice::from_raw_parts(input,len)};
        let layout=metadata_call(id,|s|s.inline_layout(input))?;
        for (i,v) in layout.iter().enumerate(){unsafe{std::ptr::copy_nonoverlapping(v.to_le_bytes().as_ptr(),out.add(i*4),4);}}
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_table_snapshot_v2(id:u64,backing:u64,offset:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let table=buffer_call(id,|s|s.table_snapshot(backing,offset,size))?;unsafe{out.write_unaligned(table)};Ok(())})
}

// Explicit host-side reserved-buffer profile. No Xbox slot mapping yet.
#[no_mangle]
pub unsafe extern "C" fn wh_native_sparse_create_v2(id:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.sparse_create(size))?;unsafe{out.write_unaligned(h)};Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_sparse_set_v2(id:u64,buffer:u64,offset:u64,resident:u32)->i32{
    if resident>1{return INVALID;}
    status(||buffer_call(id,|s|s.sparse_set(buffer,offset,resident==1)))
}
#[no_mangle]
pub extern "C" fn wh_native_sparse_destroy_v2(id:u64,buffer:u64)->i32{
    status(||buffer_call(id,|s|s.sparse_destroy(buffer)))
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_tile_pool_create_v2(id:u64,compatible:u64,bytes:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.tile_pool_create(compatible,bytes))?;unsafe{out.write_unaligned(h)};Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_sparse_map_tile_v2(id:u64,buffer:u64,offset:u64,pool:u64,index:u64)->i32{
    status(||buffer_call(id,|s|s.sparse_map_tile(buffer,offset,pool,index)))
}
#[no_mangle]
pub extern "C" fn wh_native_tile_pool_destroy_v2(id:u64,pool:u64)->i32{
    status(||buffer_call(id,|s|s.tile_pool_destroy(pool)))
}

#[no_mangle]
pub extern "C" fn wh_native_sparse_tile_batch_v2(id:u64,buffer:u64,offset:u64,pool:u64,index:u64,count:u64)->i32{
    status(||buffer_call(id,|s|s.sparse_tile_batch(buffer,offset,pool,index,count)))
}

#[no_mangle]
pub unsafe extern "C" fn wh_native_buffer_residency_v2(id:u64,make:u32,input:*const u8,len:usize)->i32{
    if make>1||input.is_null()||len==0||len%8!=0||len>64*8{return INVALID;}
    status(||{let ids:Vec<u64>=unsafe{slice::from_raw_parts(input,len)}.chunks_exact(8).map(|p|u64::from_le_bytes(p.try_into().unwrap())).collect();
        buffer_call(id,|s|s.buffer_residency(&ids,make==1))})
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_requirements_v2(id:u64,width:u32,height:u32,format:u32,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let (size,alignment)=metadata_call(id,|s|s.image_requirements(width,height,format))?;
        unsafe{out.write_unaligned(size);out.add(1).write_unaligned(alignment);}Ok(())})
}
/// # Safety
/// out points to two writable u64s.
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_requirements_usage_v2(id:u64,width:u32,height:u32,format:u32,flags:u32,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let (size,alignment)=metadata_call(id,|s|s.image_requirements_with_usage(width,height,format,Some(flags)))?;
        unsafe{out.write_unaligned(size);out.add(1).write_unaligned(alignment);}Ok(())})
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_heap_create_v2(id:u64,bytes:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.image_heap_create(bytes))?;unsafe{out.write_unaligned(h)};Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_image_heap_destroy_v2(id:u64,heap:u64)->i32{
    status(||buffer_call(id,|s|s.image_heap_destroy(heap)))
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_placed_create_v2(id:u64,heap:u64,offset:u64,width:u32,height:u32,format:u32,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.image_placed_create(heap,offset,width,height,format))?;unsafe{out.write_unaligned(h)};Ok(())})
}

/// # Safety
/// out points to a writable u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_placed_usage_v2(id:u64,heap:u64,offset:u64,width:u32,height:u32,format:u32,flags:u32,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.image_create_with_usage(width,height,format,flags,Some((heap,offset))))?;unsafe{out.write_unaligned(h)};Ok(())})
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_tile_view_create_v2(id:u64,pool:u64,offset:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.tile_view_create(pool,offset,size))?;unsafe{out.write_unaligned(h)};Ok(())})
}
#[no_mangle]
pub unsafe extern "C" fn wh_native_sparse_regions_v2(id:u64,buffer:u64,input:*const u8,len:usize)->i32{
    if input.is_null()||len==0||len%32!=0||len>64*32{return INVALID;}
    status(||{
        let regions:Vec<[u64;4]>=unsafe{slice::from_raw_parts(input,len)}.chunks_exact(32).map(|p|std::array::from_fn(|i|u64::from_le_bytes(p[i*8..i*8+8].try_into().unwrap()))).collect();
        buffer_call(id,|s|s.sparse_tile_regions(buffer,&regions))
    })
}
