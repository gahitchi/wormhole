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

// Opaque never-reused IDs; the registry only protects membership.
// Independent sessions own separate Vulkan devices and execution locks.
// A cloned slot is not authority to execute after close has taken its value.
use std::{collections::BTreeMap,sync::{Arc,Mutex,OnceLock}};
struct Session{context:host::Context,shader_dir:std::path::PathBuf,failed:bool}
type SessionSlot=Arc<Mutex<Option<Session>>>;
struct Sessions{next:u64,opening:usize,live:BTreeMap<u64,SessionSlot>}
fn sessions()->&'static Mutex<Sessions>{
    static LIVE:OnceLock<Mutex<Sessions>>=OnceLock::new();
    LIVE.get_or_init(||Mutex::new(Sessions{next:1,opening:0,live:BTreeMap::new()}))
}
fn session_slot(id:u64)->std::result::Result<SessionSlot,i32>{
    sessions().lock().map_err(|_|PANIC)?.live.get(&id).cloned().ok_or(INVALID)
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
        let id={
            let mut registry=sessions().lock().map_err(|_|PANIC)?;
            if registry.live.len()+registry.opening>=8{return Err(SIZE);}
            let id=registry.next;
            registry.next=id.checked_add(1).ok_or(SIZE)?;
            registry.opening+=1;
            id
        };
        // Initialization can block in the driver. Reserve capacity first,
        // construct off-lock, then publish only a completely live session.
        let result=catch_unwind(AssertUnwindSafe(||{
            let context=host::Context::session(features).map_err(|e|{eprintln!("V06B open: {e}");BACKEND})?;
            Ok::<_,i32>(Arc::new(Mutex::new(Some(Session{context,shader_dir:path.into(),failed:false}))))
        }));
        let mut registry=sessions().lock().map_err(|_|PANIC)?;
        registry.opening-=1;
        let slot=match result{Ok(r)=>r?,Err(_)=>return Err(PANIC)};
        registry.live.insert(id,slot);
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
        let slot=session_slot(id)?;
        let mut guard=slot.lock().map_err(|_|PANIC)?;
        let session=guard.as_mut().ok_or(INVALID)?;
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
        let slot=session_slot(id)?;
        let guard=slot.lock().map_err(|_|PANIC)?;
        let session=guard.as_ref().ok_or(INVALID)?;
        if session.failed{return Err(BACKEND);}
        let value=session.context.timeline().map_err(|_|BACKEND)?;
        unsafe{out.write_unaligned(value)};Ok(())
    })
}
#[no_mangle]
pub extern "C" fn wh_native_close_v2(id:u64)->i32{
    status(||{
        let slot=session_slot(id)?;
        // Keep the membership charged until the device actually closes.
        // Lock order: membership lookup, release, then slot; never wait for
        // a slot while holding the global registry.
        // A panic may poison this session only. Close is the one operation
        // permitted to recover its lock, solely to tear down the device.
        let mut guard=slot.lock().unwrap_or_else(|e|e.into_inner());
        let session=guard.take().ok_or(INVALID)?;
        let result=catch_unwind(AssertUnwindSafe(||session.context.close().map_err(|_|BACKEND)));
        sessions().lock().map_err(|_|PANIC)?.live.remove(&id);
        match result{Ok(r)=>r,Err(_)=>Err(PANIC)}
    })
}
#[no_mangle]
pub extern "C" fn wh_native_session_abi_version()->u32{2}

pub fn require_discrete_heaps(id: u64) -> i32 {
    status(|| {
        let slot=session_slot(id)?;
        let guard=slot.lock().map_err(|_|PANIC)?;
        let session=guard.as_ref().ok_or(INVALID)?;
        if session.failed { return Err(BACKEND); }
        if !session.context.supports_discrete_heaps() { return Err(UNSUPPORTED); }
        Ok(())
    })
}

// V06C persistent resource ABI. Resource IDs are scoped to a live session.
fn buffer_call<T>(id:u64,f:impl FnOnce(&mut crate::persistent::Store)->std::result::Result<T,crate::persistent::Error>)->std::result::Result<T,i32>{
    use crate::persistent::Error;
    let slot=session_slot(id)?;
    let mut guard=slot.lock().map_err(|_|PANIC)?;
    let session=guard.as_mut().ok_or(INVALID)?;
    if session.failed{return Err(BACKEND);}
    match session.context.buffer_op(f){
        Ok(value)=>Ok(value),Err(Error::Invalid)=>Err(INVALID),Err(Error::Limit)=>Err(SIZE),
        Err(Error::Backend)=>{session.failed=true;Err(BACKEND)}
    }
}
// Native aperture mutation must observe real completion of all previous
// work, including resources used by another logical queue in this session.
// buffer_call uses Context::buffer_op, whose first step is Store::drain.
pub fn drain_for_page_mapping(id:u64)->i32{
    status(||buffer_call(id,|_|Ok(())))
}
// Private snapshot transport. The authenticated provider is responsible
// for retaining live guest registrations and synchronizing descriptor
// reads at queue execution. The packet supplies no executable SPIR-V,
// physical offsets, argument word values, or native GPU addresses.
const GRAPHICS_RECORD_HEADER:usize=32;
const GRAPHICS_RECORD_MAX:usize=GRAPHICS_RECORD_HEADER+3*1024*1024+12+32*40+4096*32;
struct GraphicsRecordRequest<'a>{
    pair:&'a [u8],parameter:usize,
    records:BTreeMap<(usize,u32),crate::descriptor::Key>,
    buffers:Vec<crate::persistent::GraphicsGuestBuffer>,
}
fn graphics_record_request(data:&[u8])->std::result::Result<GraphicsRecordRequest<'_>,i32>{
    if !(GRAPHICS_RECORD_HEADER..=GRAPHICS_RECORD_MAX).contains(&data.len())||
        &data[..8]!=b"WHGRS1\0\0"{return Err(INVALID);}
    let u32_at=|i:usize|u32::from_le_bytes(data[i..i+4].try_into().unwrap());
    let u64_at=|i:usize|u64::from_le_bytes(data[i..i+8].try_into().unwrap());
    let parameter=u32_at(8) as usize;let pair_len=u32_at(12) as usize;
    let count=u32_at(16) as usize;let ranges=u32_at(20) as usize;
    if parameter>=32||!(15..=3*1024*1024+12).contains(&pair_len)||
        !(1..=32).contains(&count)||ranges>4096||u32_at(24)!=0||u32_at(28)!=0{
        return Err(INVALID);
    }
    let start=GRAPHICS_RECORD_HEADER+pair_len;
    let end=start+40*count;
    if data.len()!=end+32*ranges{return Err(INVALID);}
    let pair=&data[GRAPHICS_RECORD_HEADER..start];
    let mut records=BTreeMap::new();
    for i in 0..count{
        let at=start+i*40;let p=u32_at(at) as usize;let d=u32_at(at+4);
        if p!=parameter||records.insert((p,d),std::array::from_fn(|j|u32_at(at+8+4*j))).is_some(){
            return Err(INVALID);
        }
    }
    let mut buffers=Vec::new();buffers.try_reserve_exact(ranges).map_err(|_|SIZE)?;
    for i in 0..ranges{
        let at=end+i*32;
        buffers.push(crate::persistent::GraphicsGuestBuffer{guest_base:u64_at(at),resource:u64_at(at+8),
            resource_offset:u64_at(at+16),bytes:u64_at(at+24)});
    }
    Ok(GraphicsRecordRequest{pair,parameter,records,buffers})
}
fn graphics_record_mode(get:impl Fn(&str)->Option<String>)->bool{
    get("WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING").as_deref()==Some("1")&&
        get("WORMHOLE_NATIVE_INPUT_ASSEMBLY").as_deref()==Some("1")&&
        get("WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR").as_deref().is_some_and(|p|Path::new(p).is_absolute())
}
// The guest queries exact logical coordinates before reading any heap.
 // The response contains no native addresses and does not authorize a draw.
fn graphics_record_plan_words(slots:&[crate::containers::GraphicsLogicalSlot],resources:&[crate::containers::GraphicsPhysicalResource])->std::result::Result<[u32;66],i32>{
    if slots.is_empty()||slots.len()>32||resources.len()!=slots.len(){return Err(INVALID);}
    let parameter=slots[0].parameter;
    if parameter>=32{return Err(INVALID);}
    let mut rows=BTreeMap::new();
    for slot in slots{
        let mut matches=resources.iter().filter(|r|r.byte_offset==slot.byte_offset);
        let class=match matches.next().map(|r|r.class){Some(0)=>0,Some(2)=>0x100,_=>return Err(INVALID)};
        if matches.next().is_some()||slot.parameter!=parameter||slot.flags&!1!=0||
            rows.insert(slot.descriptor,slot.flags|class).is_some(){return Err(INVALID);}
    }
    let mut out=[0u32;66];out[0]=parameter as u32;out[1]=rows.len() as u32;
    for (i,(descriptor,flags)) in rows.into_iter().enumerate(){out[2+2*i]=descriptor;out[3+2*i]=flags;}
    Ok(out)
}
pub fn graphics_record_plan(id:u64,data:&[u8],out:&mut [u32;66])->i32{
    graphics_record_plan_impl(id,data,out,false)
}
pub fn graphics_raw_record_plan(id:u64,data:&[u8],out:&mut [u32;66])->i32{
    graphics_record_plan_impl(id,data,out,true)
}
pub fn graphics_split_route_plan(id:u64,data:&[u8],out:&mut [u32;66])->i32{
    // Do not recover any rejected ordinary pipeline unless the caller
    // opted into the existing checked raw execution path.
    if std::env::var("WORMHOLE_NATIVE_RAW_GRAPHICS_EXECUTION").as_deref()!=Ok("1"){return UNSUPPORTED;}
    let mut plan=[0;66];
    let code=graphics_record_plan_impl(id,data,&mut plan,true);
    if code!=0{eprintln!("V07 SPLIT_ROUTE_RECORD_REJECT status={code}");return code;}
    if plan[0]!=0{eprintln!("V07 SPLIT_ROUTE_RECORD_REJECT reason=table_ordinal");return INVALID;}
    status(||{buffer_call(id,|s|s.prove_split_graphics_route(data))?;*out=plan;Ok(())})
}
fn graphics_record_plan_impl(id:u64,data:&[u8],out:&mut [u32;66],raw:bool)->i32{
    status(||{
        if raw&&std::env::var("WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE").ok().as_deref()!=Some("1"){return Err(UNSUPPORTED);}
        if !graphics_record_mode(|k|std::env::var(k).ok()){return Err(UNSUPPORTED);}
        if !(15..=3*1024*1024+12).contains(&data.len()){return Err(INVALID);}
        let parts=crate::programs::request(data).map_err(|_|INVALID)?;
        if parts.iter().any(|p|p.is_empty()||p.len()>1024*1024){return Err(INVALID);}
        let report=|phase:&str,why:String|{
            if raw{eprintln!("V07 GRAPHICS_RAW_PLAN_REJECT phase={phase} reason={why}");}
            INVALID
        };
        let sig=crate::containers::root_signature(parts[0]).map_err(|e|report("root",e))?;
        let pair=crate::containers::GraphicsPairBindings::parse(parts[1],parts[2],&sig).map_err(|e|report("pair",e))?;
        let slots=if raw{pair.raw_capture_slots(&sig)}else{pair.logical_slots(&sig)}.map_err(|e|report("slots",e))?;
        let physical=pair.shared_resources().map_err(|e|report("shared",e))?;
        let plan=graphics_record_plan_words(&slots,&physical.resources).map_err(|e|{
            if raw{eprintln!("V07 GRAPHICS_RAW_PLAN_REJECT phase=wire status={e}");}e
        })?;
        metadata_call(id,|_|Ok(()))?;
        *out=plan;Ok(())
    })
}
/// Capture one shared physical resource table. This is a private
/// preparation operation only; successful capture never admits a draw.
pub fn graphics_record_capture(id:u64,data:&[u8],out:&mut u64)->i32{
    status(||{
        if !graphics_record_mode(|k|std::env::var(k).ok()){return Err(UNSUPPORTED);}
        let r=graphics_record_request(data)?;
        let parts=crate::programs::request(r.pair).map_err(|_|INVALID)?;
        let signature=crate::containers::root_signature(parts[0]).map_err(|_|INVALID)?;
        let pair=crate::containers::GraphicsPairBindings::parse(parts[1],parts[2],&signature).map_err(|_|INVALID)?;
        let (table,_)=buffer_call(id,|s|s.capture_graphics_pair_records(&signature,r.parameter,&pair,&r.records,&r.buffers,true))?;
        *out=table;
        Ok(())
    })
}
/// Raw observation uses a distinct RPC and coordinate space. The result
/// cannot be used as a logical-root argument snapshot.
pub fn graphics_raw_record_capture(id:u64,data:&[u8],out:&mut u64)->i32{
    status(||{
        if !graphics_record_mode(|k|std::env::var(k).ok())||
            std::env::var("WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE").ok().as_deref()!=Some("1"){return Err(UNSUPPORTED);}
        let r=graphics_record_request(data)?;
        let parts=crate::programs::request(r.pair).map_err(|_|INVALID)?;
        let (table,_)=buffer_call(id,|s|s.capture_graphics_raw_pair_records(parts,r.parameter,&r.records,&r.buffers))?;
        *out=table;
        println!("V07 GRAPHICS_RAW_CAPTURE PASS records={} logical_origin=0 runtime_admitted=0",r.records.len());
        Ok(())
    })
}
// Private sampler snapshot: retain the complete supplied heap interval
// in original index order. This does not certify shader index bounds or
// integer-image compatibility. All rows must be valid ordinary samplers.
fn graphics_sampler_request(data:&[u8])->std::result::Result<Vec<([u32;4],bool)>,i32>{
    if data.len()<16||data.len()>16+2048*16||&data[..8]!=b"WHGSS1\0\0"{return Err(INVALID);}
    let count=u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
    if !(1..=2048).contains(&count)||data[12..16]!=[0;4]||data.len()!=16+16*count{return Err(INVALID);}
    Ok(data[16..].chunks_exact(16).map(|p|(std::array::from_fn(|i|
        u32::from_le_bytes(p[i*4..i*4+4].try_into().unwrap())),false)).collect())
}
pub fn graphics_sampler_capture(id:u64,data:&[u8],out:&mut u64)->i32{
    status(||{
        if !graphics_record_mode(|k|std::env::var(k).ok()){return Err(UNSUPPORTED);}
        let rows=graphics_sampler_request(data)?;
        let (table,_)=buffer_call(id,|s|s.capture_graphics_sampler_table(&rows))?;
        *out=table;Ok(())
    })
}
pub fn graphics_record_release(id:u64,table:u64)->i32{
    status(||{
        if !graphics_record_mode(|k|std::env::var(k).ok()){return Err(UNSUPPORTED);}
        buffer_call(id,|s|s.release_graphics_physical_table(table))
    })
}
// Ordered raw split draw: no host addresses, shader module bytes or
// fabricated pipeline IDs. The exact original profile is reconstructed
// from the retained guest PSO; the host selects its own private package.
const RAW_DRAW_HEADER:usize=360;
struct RawDrawRequest<'a>{
    profile:&'a [u8],specialization:&'a [u8],resource:u64,sampler:u64,
    initialized:u64,words:[u32;64],draw:crate::vertex_input::DrawRequest,
    extra:Vec<u64>,depth:Option<(u64,u32)>,dynamic:crate::graphics_state::DrawState,
}
fn raw_draw_request(data:&[u8])->std::result::Result<RawDrawRequest<'_>,i32>{
    if data.len()<RAW_DRAW_HEADER||&data[..8]!=b"WHGDR1\0\0"{return Err(INVALID);}
    let u32at=|i:usize|u32::from_le_bytes(data[i..i+4].try_into().unwrap());
    let u64at=|i:usize|u64::from_le_bytes(data[i..i+8].try_into().unwrap());
    let plen=u32at(8) as usize;let slen=u32at(12) as usize;let dlen=u32at(16) as usize;let count=u32at(20) as usize;
    if !(159..=3*1024*1024+3492).contains(&plen)||!(8..=264).contains(&slen)||slen%8!=0||
        !(72..=1096).contains(&dlen)||count>7||u32at(60)!=0{return Err(INVALID);}
    let start=RAW_DRAW_HEADER+8*count;let spec=start+plen;let draw=spec+slen;
    if data.len()!=draw+dlen{return Err(INVALID);}
    let depth=match (u64at(48),u32at(56)){(0,0)=>None,(id,r) if id!=0&&r<=255=>Some((id,r)),_=>return Err(INVALID)};
    let draw=crate::vertex_input::DrawRequest::decode_profile(&data[draw..],true).map_err(|_|INVALID)?;
    if draw.image==0||draw.pipeline!=0||!draw.roots.is_empty(){return Err(INVALID);}
    let extra=(0..count).map(|i|u64at(RAW_DRAW_HEADER+8*i)).collect::<Vec<_>>();
    if extra.contains(&0){return Err(INVALID);}
    Ok(RawDrawRequest{profile:&data[start..spec],specialization:&data[spec..spec+slen],
        resource:u64at(24),sampler:u64at(32),initialized:u64at(40),words:std::array::from_fn(|i|u32at(104+4*i)),
        draw,extra,depth,dynamic:crate::graphics_state::DrawState::decode(&data[64..104]).map_err(|_|INVALID)?})
}
pub fn graphics_raw_live_draw(id:u64,data:&[u8],out:&mut u32)->i32{
    status(||{
        if !graphics_record_mode(|k|std::env::var(k).ok())||
            std::env::var("WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE").as_deref()!=Ok("1")||
            (std::env::var_os("WORMHOLE_NATIVE_RAW_GRAPHICS_LIBRARY").is_none()&&
             std::env::var_os("WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT").is_none()){return Err(UNSUPPORTED);}
        let r=raw_draw_request(data)?;
        let execute=std::env::var("WORMHOLE_NATIVE_RAW_GRAPHICS_EXECUTION").as_deref()==Ok("1");
        let done=buffer_call(id,|s|s.live_raw_graphics(r.profile,r.specialization,r.resource,r.sampler,r.initialized,r.words,
            &r.draw,&r.extra,r.depth,r.dynamic,execute))?;
        *out=u32::from(done);Ok(())
    })
}
#[cfg(test)]
mod graphics_record_wire_tests{
    use super::*;
    #[test]fn raw_draw_wire_has_exact_extent_and_no_executable_id(){
        let mut b=vec![0u8;RAW_DRAW_HEADER+159+8+72];b[..8].copy_from_slice(b"WHGDR1\0\0");
        for (at,value) in [(8,159u32),(12,8),(16,72)]{b[at..at+4].copy_from_slice(&value.to_le_bytes());}
        let at=RAW_DRAW_HEADER+159+8;
        b[at..at+8].copy_from_slice(&1u64.to_le_bytes());
        b[at+16..at+20].copy_from_slice(&3u32.to_le_bytes());b[at+20..at+24].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(raw_draw_request(&b).unwrap().draw.count,3);
        b[at+8]=1;assert!(raw_draw_request(&b).is_err());b[at+8]=0;
        b[60]=1;assert!(raw_draw_request(&b).is_err());b[60]=0;
        assert!(raw_draw_request(&b[..b.len()-1]).is_err());
    }
    #[test]fn graphics_sampler_wire(){
        let mut b=b"WHGSS1\0\0".to_vec();
        for v in [2u32,0,146,0,(1<<26)|(1<<29),0,146,1,(1<<26)|(1<<29),0]{b.extend(v.to_le_bytes());}
        let rows=graphics_sampler_request(&b).unwrap();
        assert_eq!(rows,[([146,0,(1<<26)|(1<<29),0],false),([146,1,(1<<26)|(1<<29),0],false)]);
        for n in 0..b.len(){assert!(graphics_sampler_request(&b[..n]).is_err());}
        for (off,value) in [(8,0u32),(8,2049),(12,1)]{
            let mut bad=b.clone();bad[off..off+4].copy_from_slice(&value.to_le_bytes());
            assert!(graphics_sampler_request(&bad).is_err());
        }
    }
    #[test]fn graphics_record_plan_coordinates(){
        use crate::containers::GraphicsLogicalSlot;
        let a=GraphicsLogicalSlot{byte_offset:32,parameter:2,descriptor:9,flags:1};
        let b=GraphicsLogicalSlot{byte_offset:64,parameter:2,descriptor:3,flags:0};
        use crate::containers::GraphicsPhysicalResource;
        let x=GraphicsPhysicalResource{class:2,space:1,register:1,byte_offset:32};
        let y=GraphicsPhysicalResource{class:0,space:1,register:2,byte_offset:64};
        let p=graphics_record_plan_words(&[a,b],&[x,y]).unwrap();
        assert_eq!(&p[..6],&[2,2,3,0,9,0x101]);assert!(p[6..].iter().all(|v|*v==0));
        assert!(graphics_record_plan_words(&[],&[]).is_err());
        assert!(graphics_record_plan_words(&[a,a],&[x,y]).is_err());
        assert!(graphics_record_plan_words(&[a,GraphicsLogicalSlot{parameter:3,..b}],&[x,y]).is_err());
        assert!(graphics_record_plan_words(&[GraphicsLogicalSlot{flags:2,..b}],&[y]).is_err());
        assert!(graphics_record_plan_words(&[GraphicsLogicalSlot{parameter:32,..b}],&[y]).is_err());
        assert!(graphics_record_plan_words(&[a;33],&[x;33]).is_err());
        assert!(graphics_record_plan_words(&[a,b],&[x,x]).is_err());
        assert!(graphics_record_plan_words(&[a],&[GraphicsPhysicalResource{class:9,..x}]).is_err());
    }
    #[test]fn graphics_record_wire(){
        let mut b=b"WHGRS1\0\0".to_vec();
        for v in [2u32,15,2,1,0,0,1,1,1]{b.extend(v.to_le_bytes());}
        b.extend(b"rvs");
        for (d,first) in [(7u32,11u32),(8,19)]{
            for v in [2,d,first,1,2,3,4,5,6,7]{b.extend(v.to_le_bytes());}
        }
        for v in [0x1000u64,9,16,128]{b.extend(v.to_le_bytes());}
        let r=graphics_record_request(&b).unwrap();
        assert_eq!(r.parameter,2);assert_eq!(&r.pair[12..],b"rvs");
        assert_eq!(r.records[&(2,7)],[11,1,2,3,4,5,6,7]);
        assert_eq!(r.records[&(2,8)][0],19);
        assert_eq!(r.buffers,[crate::persistent::GraphicsGuestBuffer{guest_base:0x1000,resource:9,resource_offset:16,bytes:128}]);
        for len in 0..b.len(){assert!(graphics_record_request(&b[..len]).is_err());}
        for (offset,value) in [(8,32u32),(12,14),(16,0),(16,33),(20,4097),(24,1),(28,1),(47,3),(91,7)]{
            let mut bad=b.clone();bad[offset..offset+4].copy_from_slice(&value.to_le_bytes());
            assert!(graphics_record_request(&bad).is_err(),"offset={offset}");
        }
        let mut bad=b.clone();bad.push(0);assert!(graphics_record_request(&bad).is_err());
        assert!(!graphics_record_mode(|_|None));
        assert!(graphics_record_mode(|k|Some(if k.ends_with("DIR"){"/private/capture"}else{"1"}.into())));
        assert!(!graphics_record_mode(|k|Some(if k.ends_with("DIR"){"relative"}else{"1"}.into())));
    }
}
// Only root-layout reflection and independent image requirements are
// admitted here. All resource access and destruction retain buffer_call.
fn metadata_call<T>(id:u64,f:impl FnOnce(&crate::persistent::Store)->std::result::Result<T,crate::persistent::Error>)->std::result::Result<T,i32>{
    use crate::persistent::Error;
    let slot=session_slot(id)?;
    let mut guard=slot.lock().map_err(|_|PANIC)?;
    let session=guard.as_mut().ok_or(INVALID)?;
    if session.failed{return Err(BACKEND);}
    match session.context.metadata_op(f){
        Ok(value)=>Ok(value),Err(Error::Invalid)=>Err(INVALID),Err(Error::Limit)=>Err(SIZE),
        Err(Error::Backend)=>{session.failed=true;Err(BACKEND)}
    }
}
fn coherent_call<T>(id:u64,f:impl FnOnce(&mut crate::persistent::Store)->std::result::Result<T,crate::persistent::Error>)->std::result::Result<T,i32>{
    use crate::persistent::Error;
    let slot=session_slot(id)?;
    let mut guard=slot.lock().map_err(|_|PANIC)?;
    let session=guard.as_mut().ok_or(INVALID)?;
    if session.failed{return Err(BACKEND);}
    match session.context.coherent_buffer_op(f){
        Ok(value)=>Ok(value),Err(Error::Invalid)=>Err(INVALID),Err(Error::Limit)=>Err(SIZE),
        Err(Error::Backend)=>{session.failed=true;Err(BACKEND)}
    }
}
/// # Safety
/// out points to writable storage for one u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_buffer_create_v2(id:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let buffer=coherent_call(id,|s|s.create_coherent(size))?;unsafe{out.write_unaligned(buffer)};Ok(())})
}
/// # Safety
/// data points to n initialized readable bytes that remain immutable for this call.
#[no_mangle]
pub unsafe extern "C" fn wh_native_buffer_write_v2(id:u64,buffer:u64,offset:u64,data:*const u8,n:usize)->i32{
    if data.is_null()||n==0||n>crate::persistent::MAX_BYTES as usize{return INVALID;}
    status(||coherent_call(id,|s|s.write_coherent(buffer,offset,unsafe{slice::from_raw_parts(data,n)})))
}
/// # Safety
/// out points to n exclusively writable bytes for this call.
#[no_mangle]
pub unsafe extern "C" fn wh_native_buffer_read_v2(id:u64,buffer:u64,offset:u64,out:*mut u8,n:usize)->i32{
    if out.is_null()||n==0||n>crate::persistent::MAX_BYTES as usize{return INVALID;}
    status(||{let data=coherent_call(id,|s|s.read_coherent(buffer,offset,n))?;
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
    status(||{
        use crate::persistent::Error;
        let slot=session_slot(id)?;
        let mut guard=slot.lock().map_err(|_|PANIC)?;
        let session=guard.as_mut().ok_or(INVALID)?;
        if session.failed{return Err(BACKEND);}
        match session.context.retire_buffer(buffer){
            Ok(())=>Ok(()),Err(Error::Invalid)=>Err(INVALID),Err(Error::Limit)=>Err(SIZE),
            Err(Error::Backend)=>{session.failed=true;Err(BACKEND)}
        }
    })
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

/// # Safety
/// out points to writable storage for one u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_create_v2(id:u64,width:u32,height:u32,out:*mut u64)->i32{
    unsafe{wh_native_image_create_format_v2(id,width,height,28,out)}
}
/// # Safety
/// out points to writable storage for one u64.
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

// Versioned private depth-storage control. No PE export or Xbox flag mapping.
pub fn depth_storage_requirements(id:u64,width:u32,height:u32,format:u32,out:&mut [u64;5])->i32{
    status(||{*out=metadata_call(id,|s|s.depth_storage_wire_requirements(width,height,format))?;Ok(())})
}
pub fn depth_storage_create(id:u64,width:u32,height:u32,format:u32,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.depth_storage_create(width,height,format))?;Ok(())})
}
pub fn depth_storage_clear(id:u64,pair:u64,depth:f32,stencil:u32)->i32{
    status(||buffer_call(id,|s|s.depth_storage_clear(pair,depth,stencil)))
}
pub fn depth_storage_zero(id:u64,pair:u64)->i32{
    status(||buffer_call(id,|s|s.depth_storage_zero(pair)))
}
pub fn depth_storage_prepare_attachment(id:u64,pair:u64)->i32{
    status(||buffer_call(id,|s|s.depth_storage_prepare_attachment(pair)))
}
pub fn depth_storage_read(id:u64,pair:u64,out:&mut [u8])->i32{
    status(||{let bytes=buffer_call(id,|s|s.depth_storage_control_read(pair,out.len()))?;
        out.copy_from_slice(&bytes);Ok(())})
}
pub fn depth_storage_read_range(id:u64,pair:u64,offset:u64,out:&mut [u8])->i32{
    status(||{let bytes=buffer_call(id,|s|s.depth_storage_control_read_range(pair,offset,out.len()))?;
        out.copy_from_slice(&bytes);Ok(())})
}
pub fn depth_storage_destroy(id:u64,pair:u64)->i32{
    status(||buffer_call(id,|s|s.depth_storage_destroy(pair)))
}
// Typed native MSAA resource operations. No new public PE export.
pub fn retail_msaa_requirements(id:u64,width:u32,height:u32,format:u32,flags:u32,samples:u32,alignment:u64,out:&mut [u64;2])->i32{
    status(||{let (size,align)=metadata_call(id,|s|s.msaa_image_requirements(width,height,format,flags,samples,alignment))?;*out=[size,align];Ok(())})
}
pub fn retail_msaa_create(id:u64,width:u32,height:u32,format:u32,flags:u32,samples:u32,alignment:u64,place:Option<(u64,u64)>,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.msaa_image_create(width,height,format,flags,samples,alignment,place))?;Ok(())})
}
// Exact small-image RPC variants. No new public PE export.
pub fn retail_line_requirements(id:u64,width:u32,height:u32,layers:u32,mips:u32,format:u32,flags:u32,alignment:u64,out:&mut [u64;2])->i32{
    status(||{let (size,align)=metadata_call(id,|s|s.line_requirements(width,height,layers,mips,format,flags,alignment))?;
        *out=[size,align];Ok(())})
}
pub fn retail_line_create(id:u64,width:u32,height:u32,layers:u32,mips:u32,format:u32,flags:u32,alignment:u64,place:Option<(u64,u64)>,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.line_create(width,height,layers,mips,format,flags,alignment,place))?;Ok(())})
}
pub fn retail_small_image_requirements(id:u64,width:u32,height:u32,format:u32,flags:u32,alignment:u64,out:&mut [u64;2])->i32{
    status(||{let (size,align)=metadata_call(id,|s|s.small_image_requirements(width,height,format,flags,alignment))?;
        *out=[size,align];Ok(())})
}
pub fn retail_small_image_create(id:u64,width:u32,height:u32,format:u32,flags:u32,alignment:u64,place:Option<(u64,u64)>,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.small_image_create(width,height,format,flags,alignment,place))?;Ok(())})
}
// Internal native-host operations. No new public PE export.
pub fn retail_image_key(
    session:u64,image:u64,access:u32,out:&mut [u32;8]
)->i32{
    status(||{
        *out=buffer_call(
            session,|s|s.retail_image_key(image,access)
        )?;
        Ok(())
    })
}

pub fn retail_native_view(session:u64,image:u64,access:u32,format:u32,mapping:u32,kind:u32,range:Option<(u32,u32)>,mip:(u32,u32),out:&mut [u32;8])->i32{
    status(||{*out=buffer_call(session,|s|s.retail_native_view(image,access,format,mapping,kind,range,mip))?;Ok(())})
}

pub fn resolve_retail_image(
    session:u64,key:&[u32;8],access:u32,out:&mut u64
)->i32{
    status(||{
        *out=buffer_call(
            session,|s|s.resolve_retail_image(key,access)
        )?;
        Ok(())
    })
}

#[no_mangle]
pub extern "C" fn wh_native_image_destroy_v2(id:u64,image:u64)->i32{
    status(||coherent_call(id,|s|s.image_destroy(image)))
}
/// # Safety
/// input is a valid readable byte region containing 48-byte little-endian records.
/// # Safety
/// input points to len initialized immutable bytes, containing 48-byte little-endian image records.
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_batch_v2(id:u64,input:*const u8,len:usize)->i32{
    if input.is_null()||len==0||len%48!=0||len>256*48{return INVALID;}
    status(||{
        let items:Vec<[u64;6]>=unsafe{slice::from_raw_parts(input,len)}.chunks_exact(48).map(|record|
            std::array::from_fn(|i|u64::from_le_bytes(record[i*8..i*8+8].try_into().unwrap()))).collect();
        buffer_call(id,|s|s.image_batch(&items))
    })
}

/// # Safety
/// input points to len initialized immutable bytes; out points to a disjoint writable u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_graphics_create_v2(id:u64,input:*const u8,len:usize,out:*mut u64)->i32{
    unsafe{wh_native_graphics_create_format_v2(id,input,len,28,out)}
}
/// # Safety
/// input points to len initialized immutable bytes; out points to a disjoint writable u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_graphics_create_format_v2(id:u64,input:*const u8,len:usize,dxgi:u32,out:*mut u64)->i32{
    if input.is_null()||out.is_null()||!(15..=3*1024*1024+12).contains(&len){return INVALID;}
    status(||{
        let data=unsafe{slice::from_raw_parts(input,len)};
        let slot=session_slot(id)?;
        let mut guard=slot.lock().map_err(|_|PANIC)?;
        let session=guard.as_mut().ok_or(INVALID)?;
        let handle=session.context.buffer_op(|s|s.graphics_create(&session.shader_dir,data,dxgi))
            .map_err(|e|match e{crate::persistent::Error::Invalid=>INVALID,crate::persistent::Error::Limit=>SIZE,crate::persistent::Error::Backend=>BACKEND})?;
        unsafe{out.write_unaligned(handle)};Ok(())
    })
}
// New opcode is opt-in and does not change the existing graphics ABI.
/// General guest backing requirements, deliberately independent of native
/// image creation and backing-coherence admission.
pub fn typed_xg_span(id:u64,image:u64,sub:u32,out:&mut [u64;2])->i32{
    status(||{let (offset,bytes)=metadata_call(id,|s|s.typed_xg_span(image,sub))?;*out=[offset,bytes];Ok(())})
}
pub fn typed_xg_upload(id:u64,image:u64,sub:u32,data:&[u8])->i32{
    status(||{buffer_call(id,|s|s.typed_xg_transfer(image,sub,data,false))?;Ok(())})
}
pub fn typed_xg_read(id:u64,image:u64,sub:u32,data:&[u8],out:&mut [u8])->i32{
    status(||{if data.len()!=out.len(){return Err(INVALID);}
        let bytes=buffer_call(id,|s|s.typed_xg_transfer(image,sub,data,true))?;
        if bytes.len()!=out.len(){return Err(BACKEND);}
        out.copy_from_slice(&bytes);Ok(())})
}
pub fn native_mip_requirements(id:u64,desc:crate::xg::TypedLayout,out:&mut [u64;2])->i32{
    status(||{let (size,align)=metadata_call(id,|s|s.native_mip_requirements(desc))?;*out=[size,align];Ok(())})
}
pub fn native_mip_create(id:u64,desc:crate::xg::TypedLayout,place:Option<(u64,u64)>,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.native_mip_create(desc,place))?;Ok(())})
}
pub fn typed_xg_create(id:u64,desc:crate::xg::TypedLayout,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.typed_xg_create(desc,None))?;Ok(())})
}
pub fn typed_xg_requirements(id:u64,desc:crate::xg::TypedLayout,out:&mut [u64;2])->i32{
    status(||{*out=metadata_call(id,|_|desc.requirements()
        .map(|(bytes,align)|[bytes,align]).map_err(|why|{
            eprintln!("V07 GENERAL_XG_REJECT format={} layout={} reason={why}",desc.format,desc.layout);
            crate::persistent::Error::Invalid
        }))?;
        println!("V07 GENERAL_XG_REQUIREMENTS format={} layout={} width={} height={} layers={} mips={} size={} alignment={}",
            desc.format,desc.layout,desc.width,desc.height,desc.layers,desc.mips,out[0],out[1]);
        Ok(())})
}
pub fn retail_xg_requirements(id:u64,width:u32,height:u32,format:u32,layout:u32,flags:u32,alignment:u64,out:&mut [u64;2])->i32{
    status(||{*out=metadata_call(id,|_|crate::xg::retail_requirements(width,height,format,layout,flags,alignment)
        .map(|(bytes,align)|[bytes,align]).map_err(|_|crate::persistent::Error::Invalid))?;Ok(())})
}
pub fn retail_volume_requirements(id:u64,width:u32,height:u32,depth:u32,format:u32,layout:u32,flags:u32,alignment:u64,out:&mut [u64;2])->i32{
    status(||{*out=metadata_call(id,|_|crate::xg::retail_volume_requirements(width,height,depth,format,layout,flags,alignment)
        .map(|(bytes,align)|[bytes,align]).map_err(|_|crate::persistent::Error::Invalid))?;Ok(())})
}
pub fn retail_array_requirements(id:u64,width:u32,height:u32,layers:u32,format:u32,flags:u32,alignment:u64,out:&mut [u64;2])->i32{
    status(||{let (size,align)=metadata_call(id,|s|s.array_requirements(width,height,layers,format,flags,alignment))?;*out=[size,align];Ok(())})
}
pub fn retail_array_create(id:u64,width:u32,height:u32,layers:u32,format:u32,flags:u32,alignment:u64,place:Option<(u64,u64)>,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.array_create(width,height,layers,format,flags,alignment,place))?;Ok(())})
}
pub fn retail_xg_array_requirements(id:u64,width:u32,height:u32,layers:u32,format:u32,layout:u32,flags:u32,alignment:u64,out:&mut [u64;2])->i32{
    status(||{*out=metadata_call(id,|_|crate::xg::retail_array_requirements(width,height,layers,format,layout,flags,alignment).map(|(bytes,align)|[bytes,align]).map_err(|_|crate::persistent::Error::Invalid))?;Ok(())})
}
pub fn retail_linear_requirements(id:u64,desc:crate::xg::LinearDesc,out:&mut [u64;2])->i32{
    status(||{let (size,align)=metadata_call(id,|s|s.linear_requirements(desc))?;*out=[size,align];Ok(())})
}
pub fn retail_linear_create(id:u64,desc:crate::xg::LinearDesc,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.linear_create(desc))?;Ok(())})
}
pub fn retail_xg_line_transfer(id:u64,image:u64,bytes:&[u8],download:bool)->std::result::Result<Vec<u8>,i32>{
    let mut out=Vec::new();
    let rc=status(||{out=buffer_call(id,|s|s.xg_line_transfer(image,bytes,download))?;Ok(())});
    if rc==0{Ok(out)}else{Err(rc)}
}
pub fn retail_xg_array_create(id:u64,width:u32,height:u32,layers:u32,format:u32,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.retail_array_create(width,height,layers,format))?;Ok(())})
}
pub fn retail_volume_create(id:u64,width:u32,height:u32,depth:u32,format:u32,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.retail_volume_create(width,height,depth,format))?;Ok(())})
}
pub fn retail_microtile_create(id:u64,width:u32,height:u32,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.retail_microtile_create(width,height))?;Ok(())})
}
pub fn retail_typed_microtile_create(id:u64,width:u32,height:u32,format:u32,flags:u32,out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.retail_typed_microtile_create(width,height,format,flags))?;Ok(())})
}
pub fn retail_microtile_upload(id:u64,image:u64,data:&[u8])->i32{
    if !(256..=4*1024*1024).contains(&data.len())||data.len()%256!=0{return INVALID;}
    status(||buffer_call(id,|s|s.retail_microtile_upload(image,data)))
}
pub fn retail_microtile_read(id:u64,image:u64,original:&[u8],out:&mut [u8])->i32{
    if !(256..=4*1024*1024).contains(&out.len())||out.len()%256!=0||original.len()!=out.len(){return INVALID;}
    status(||{let bytes=buffer_call(id,|s|s.retail_microtile_read(image,original))?;
        if bytes.len()!=out.len(){return Err(INVALID);}out.copy_from_slice(&bytes);Ok(())})
}
pub fn retail_xg_upload(id:u64,image:u64,data:&[u8])->i32{
    if !(4096..=64*32768).contains(&data.len())||data.len()%4096!=0{return INVALID;}
    status(||buffer_call(id,|s|s.retail_xg_upload(image,data)))
}
pub fn retail_xg_read(id:u64,image:u64,original:&[u8],out:&mut [u8])->i32{
    if !(4096..=64*32768).contains(&out.len())||out.len()%4096!=0||!(original.len()==out.len()||(original.is_empty()&&out.len()==32768)){return INVALID;}
    status(||{let bytes=buffer_call(id,|s|s.retail_xg_read(image,original))?;
        if bytes.len()!=out.len(){return Err(INVALID);}out.copy_from_slice(&bytes);Ok(())})
}
pub fn retail_image_masks(id:u64,pipeline:u64,out:&mut [u32;2])->i32{
    status(||{*out=metadata_call(id,|s|s.image_binding_masks(pipeline))?;Ok(())})
}
pub fn retail_dispatch_profile(id:u64,pipeline:u64,out:&mut [u32;5])->i32{
    status(||{*out=metadata_call(id,|s|s.typed_dispatch_profile(pipeline))?;Ok(())})
}
pub fn retail_typed_masks(id:u64,pipeline:u64,out:&mut [u32;3])->i32{
    status(||{*out=metadata_call(id,|s|s.typed_binding_masks(pipeline))?;Ok(())})
}
pub fn retail_capture_images_constants(id:u64,pipeline:u64,table:&[crate::descriptor::Key],
    mask:u64,words:&[u32;64],out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.capture_image_table_constants(pipeline,table,mask,words))?;Ok(())})
}
pub fn retail_capture_images(id:u64,pipeline:u64,table:&[crate::descriptor::Key],out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.capture_image_table(pipeline,table))?;Ok(())})
}
pub fn retail_release_images(id:u64,snapshot:u64)->i32{
    status(||coherent_call(id,|s|s.release_image_table(snapshot)))
}
pub fn retail_compute_create(id:u64,data:&[u8],out:&mut u64)->i32{
    if !(10..=2*1024*1024+8).contains(&data.len()){return INVALID;}
    status(||{*out=buffer_call(id,|s|s.retail_compute_create(data))?;Ok(())})
}
pub fn retail_graphics_create(id:u64,data:&[u8],color:u32,dsv:u32,out:&mut u64)->i32{
    if !(15..=3*1024*1024+12).contains(&data.len()){return INVALID;}
    status(||{*out=buffer_call(id,|s|s.retail_graphics_create(data,crate::gpu::RetailRasterKey::legacy(color,dsv)))?;Ok(())})
}
/// Versioned semantic raster request; legacy RPC 67 remains unchanged.
pub fn retail_graphics_state_create(id:u64,data:&[u8],state:[u32;11],out:&mut u64)->i32{
    let [color,depth_stencil,clip,mask,blend,src,dst,op,sa,da,oa]=state;
    if clip>1||blend>1||(blend==0&&[src,dst,op,sa,da,oa]!=[0;6]){return INVALID;}
    let key=crate::gpu::RetailRasterKey{color,depth_stencil,depth_clip:clip!=0,mask,
        blend:(blend!=0).then_some([src,dst,op,sa,da,oa])};
    status(||{*out=buffer_call(id,|s|s.retail_graphics_create(data,key))?;Ok(())})
}
/// Normalized input layout RPC. The caller must supply translated locations,
/// not unverified Xbox semantic ordinals. Legacy graphics RPCs are unchanged.
pub fn retail_input_pipeline_create(id:u64,data:&[u8],state:[u32;11],spec:&[u8],out:&mut u64)->i32{
    let [color,depth_stencil,clip,mask,blend,src,dst,op,sa,da,oa]=state;
    if clip>1||blend>1||depth_stencil!=0||(blend==0&&[src,dst,op,sa,da,oa]!=[0;6]){return INVALID;}
    let Ok(input)=crate::vertex_input::Spec::decode(spec)else{return INVALID;};
    let key=crate::gpu::RetailRasterKey{color,depth_stencil,depth_clip:clip!=0,mask,
        blend:(blend!=0).then_some([src,dst,op,sa,da,oa])};
    status(||{*out=buffer_call(id,|s|s.retail_graphics_create_input(data,key,Some(input)))?;Ok(())})
}
pub fn retail_named_input_pipeline_create(id:u64,data:&[u8],state:[u32;11],spec:&[u8],out:&mut u64)->i32{
    let [color,depth_stencil,clip,mask,blend,src,dst,op,sa,da,oa]=state;
    if clip>1||blend>1||depth_stencil!=0||(blend==0&&[src,dst,op,sa,da,oa]!=[0;6]){return INVALID;}
    let Ok(input)=crate::vertex_input::NamedSpec::decode(spec)else{return INVALID;};
    let key=crate::gpu::RetailRasterKey{color,depth_stencil,depth_clip:clip!=0,mask,
        blend:(blend!=0).then_some([src,dst,op,sa,da,oa])};
    status(||{*out=buffer_call(id,|s|s.retail_graphics_create_named(data,key,input))?;Ok(())})
}
pub fn retail_input_specialize(id:u64,template:u64,data:&[u8],out:&mut u64)->i32{
    status(||{*out=buffer_call(id,|s|s.retail_input_specialize(template,data))?;Ok(())})
}
pub fn retail_depth_pipeline_create(id:u64,data:&[u8],state:[u32;11],depth_words:[u32;14],spec:&[u8],out:&mut u64)->i32{
    let [color,depth_stencil,clip,mask,blend,src,dst,op,sa,da,oa]=state;
    if clip>1||blend>1||depth_stencil==0||(blend==0&&[src,dst,op,sa,da,oa]!=[0;6]){return INVALID;}
    let key=crate::gpu::RetailRasterKey{color,depth_stencil,depth_clip:clip!=0,mask,
        blend:(blend!=0).then_some([src,dst,op,sa,da,oa])};
    let Ok((_,format))=key.formats()else{return INVALID;};
    let Ok(depth)=crate::graphics_state::DepthStencil::decode(depth_words,format)else{return INVALID;};
    let input=if spec.is_empty(){None}else{
        let Ok(input)=crate::vertex_input::NamedSpec::decode(spec)else{return INVALID;};Some(input)
    };
    status(||{*out=buffer_call(id,|s|s.retail_graphics_create_depth(data,key,input,depth))?;Ok(())})
}
pub fn retail_mrt_pipeline_create(id:u64,data:&[u8],state:[u32;11],depth_words:[u32;14],extra:&[u8],spec:&[u8],out:&mut u64)->i32{
    if extra.is_empty(){return INVALID;}
    retail_profile_pipeline_create(id,data,state,depth_words,extra,spec,crate::graphics_state::RasterProfile::default().0,out)
}
pub fn retail_profile_pipeline_create(id:u64,data:&[u8],state:[u32;11],depth_words:[u32;14],extra:&[u8],spec:&[u8],profile:[u32;9],out:&mut u64)->i32{
    let Ok(profile)=crate::graphics_state::RasterProfile::decode(profile)else{return INVALID;};
    let [color,depth_stencil,clip,mask,blend,src,dst,op,sa,da,oa]=state;
    if clip>1||blend>1||(blend==0&&[src,dst,op,sa,da,oa]!=[0;6])||extra.len()%36!=0||extra.len()>7*36{return INVALID;}
    let key=crate::gpu::RetailRasterKey{color,depth_stencil,depth_clip:clip!=0,mask,
        blend:(blend!=0).then_some([src,dst,op,sa,da,oa])};
    let Ok((_,format))=key.formats()else{return INVALID;};
    let depth=if depth_stencil==0{
        if depth_words!=[0;14]{return INVALID;}None
    }else{
        let Ok(d)=crate::graphics_state::DepthStencil::decode(depth_words,format)else{return INVALID;};Some(d)
    };
    let mut keys=Vec::new();
    for row in extra.chunks_exact(36){
        let [color,mask,blend,src,dst,op,sa,da,oa]=std::array::from_fn(|i|u32::from_le_bytes(row[i*4..i*4+4].try_into().unwrap()));
        if blend>1||(blend==0&&[src,dst,op,sa,da,oa]!=[0;6]){return INVALID;}
        let extra=crate::gpu::RetailRasterKey{color,depth_stencil:0,depth_clip:clip!=0,mask,blend:(blend!=0).then_some([src,dst,op,sa,da,oa])};
        if extra.formats().is_err(){return INVALID;}keys.push(extra);
    }
    let input=if spec.is_empty(){None}else{
        let Ok(input)=crate::vertex_input::NamedSpec::decode(spec)else{return INVALID;};Some(input)
    };
    status(||{*out=buffer_call(id,|s|s.retail_graphics_create_profile(data,key,input,depth,keys,profile))?;Ok(())})
}
pub fn retail_mrt_draw(id:u64,depth_image:u64,reference:u32,extra:&[u8],data:&[u8])->i32{
    if extra.is_empty()||extra.len()%8!=0||extra.len()>56||reference>255||(depth_image==0&&reference!=0){return INVALID;}
    let extra:Vec<_>=extra.chunks_exact(8).map(|p|u64::from_le_bytes(p.try_into().unwrap())).collect();
    let Ok(request)=crate::vertex_input::DrawRequest::decode_profile(data,true)else{return INVALID;};
    let depth=(depth_image!=0).then_some((depth_image,reference));
    status(||buffer_call(id,|s|s.retail_input_draw_mrt(&request,depth,&extra)))
}
pub fn retail_dynamic_draw(id:u64,depth_image:u64,reference:u32,extra:&[u8],state:&[u8],data:&[u8])->i32{
    if extra.len()%8!=0||extra.len()>56||reference>255||(depth_image==0&&reference!=0){return INVALID;}
    let extra:Vec<_>=extra.chunks_exact(8).map(|p|u64::from_le_bytes(p.try_into().unwrap())).collect();
    let Ok(request)=crate::vertex_input::DrawRequest::decode_profile(data,true)else{return INVALID;};
    let Ok(state)=crate::graphics_state::DrawState::decode(state)else{return INVALID;};
    status(||buffer_call(id,|s|s.retail_draw_dynamic(&request,(depth_image!=0).then_some((depth_image,reference)),&extra,Some(state))))
}
pub fn retail_graphics_table_plan(id:u64,pipeline:u64,out:&mut [u32;513])->i32{
    status(||{let rows=buffer_call(id,|s|s.graphics_table_plan(pipeline))?;
        out.fill(0);out[0]=rows.len() as u32;for (i,row) in rows.iter().enumerate(){out[1+4*i..5+4*i].copy_from_slice(row);}Ok(())})
}
pub fn retail_table_draw(id:u64,depth_image:u64,reference:u32,extra:&[u8],state:&[u8],table:&[u8],data:&[u8])->i32{
    if extra.len()%8!=0||extra.len()>56||reference>255||(depth_image==0&&reference!=0)||table.len()%40!=0||table.len()>5120{return INVALID;}
    let extra:Vec<_>=extra.chunks_exact(8).map(|p|u64::from_le_bytes(p.try_into().unwrap())).collect();
    let rows:Vec<[u64;5]>=table.chunks_exact(40).map(|row|std::array::from_fn(|i|u64::from_le_bytes(row[i*8..i*8+8].try_into().unwrap()))).collect();
    let Ok(request)=crate::vertex_input::DrawRequest::decode_profile(data,true)else{return INVALID;};
    let Ok(state)=crate::graphics_state::DrawState::decode(state)else{return INVALID;};
    status(||buffer_call(id,|s|s.retail_draw_tables(&request,(depth_image!=0).then_some((depth_image,reference)),&extra,Some(state),&rows)))
}
pub fn retail_indirect_draw(id:u64,depth_image:u64,reference:u32,extra:&[u8],state:&[u8],table:&[u8],data:&[u8],
    args:u64,offset:u64,count:u64,count_offset:u64,max_count:u32,stride:u32)->i32{
    if extra.len()%8!=0||extra.len()>56||reference>255||(depth_image==0&&reference!=0)||table.len()%40!=0||table.len()>5120{return INVALID;}
    let extra:Vec<_>=extra.chunks_exact(8).map(|p|u64::from_le_bytes(p.try_into().unwrap())).collect();
    let rows:Vec<[u64;5]>=table.chunks_exact(40).map(|row|std::array::from_fn(|i|u64::from_le_bytes(row[i*8..i*8+8].try_into().unwrap()))).collect();
    let Ok(request)=crate::vertex_input::DrawRequest::decode_profile(data,true)else{return INVALID;};
    let Ok(state)=crate::graphics_state::DrawState::decode(state)else{return INVALID;};
    // Only the captured binding identity is consumed from the template.
    if request.count!=1||request.instances!=1||request.first!=0||request.base_vertex!=0||request.first_instance!=0{return INVALID;}
    status(||buffer_call(id,|s|s.retail_indirect_draw(&request,(depth_image!=0).then_some((depth_image,reference)),
        &extra,state,&rows,args,offset,count,count_offset,max_count,stride)))
}
pub fn retail_depth_clear(id:u64,image:u64,depth:f32,stencil:u32)->i32{
    status(||buffer_call(id,|s|s.retail_depth_clear(image,depth,stencil)))
}
pub fn retail_depth_draw(id:u64,image:u64,reference:u32,data:&[u8])->i32{
    let Ok(request)=crate::vertex_input::DrawRequest::decode_profile(data,true)else{return INVALID;};
    status(||buffer_call(id,|s|s.retail_input_draw_depth(&request,Some((image,reference)))))
}
pub fn retail_input_draw(id:u64,data:&[u8])->i32{
    let Ok(request)=crate::vertex_input::DrawRequest::decode(data)else{return INVALID;};
    status(||buffer_call(id,|s|s.retail_input_draw(&request)))
}
#[no_mangle]
pub extern "C" fn wh_native_graphics_destroy_v2(id:u64,pipeline:u64)->i32{
    status(||buffer_call(id,|s|s.graphics_destroy(pipeline)))
}

/// # Safety
/// out points to writable storage for one u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_heap_create_v2(id:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.heap_create(size))?;unsafe{out.write_unaligned(h)};Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_heap_destroy_v2(id:u64,heap:u64)->i32{
    status(||buffer_call(id,|s|s.heap_destroy(heap)))
}
/// # Safety
/// out points to writable storage for one u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_placed_create_v2(id:u64,heap:u64,offset:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let r=buffer_call(id,|s|s.placed_create(heap,offset,size))?;unsafe{out.write_unaligned(r)};Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_placed_destroy_v2(id:u64,resource:u64)->i32{
    status(||buffer_call(id,|s|s.placed_destroy(resource)))
}

/// # Safety
/// out points to writable storage for one u64.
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
        let slot=session_slot(id)?;
        let mut guard=slot.lock().map_err(|_|PANIC)?;
        let session=guard.as_mut().ok_or(INVALID)?;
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
        let slot=session_slot(id)?;
        let mut guard=slot.lock().map_err(|_|PANIC)?;
        let session=guard.as_mut().ok_or(INVALID)?;
        session.context.wait_ticket(ticket).map_err(|e|match e{
            crate::persistent::Error::Invalid=>INVALID,crate::persistent::Error::Limit=>SIZE,crate::persistent::Error::Backend=>BACKEND})
    })
}

#[no_mangle]
pub extern "C" fn wh_native_present_v2(id:u64,image:u64,token:u64)->i32{
    status(||buffer_call(id,|s|s.present(image,token)))
}

/// # Safety
/// input points to len initialized immutable bytes; out points to a disjoint writable u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_compute_create_v2(id:u64,input:*const u8,len:usize,out:*mut u64)->i32{
    if input.is_null()||out.is_null()||!(10..=2*1024*1024+8).contains(&len){return INVALID;}
    status(||{
        let data=unsafe{slice::from_raw_parts(input,len)};
        let slot=session_slot(id)?;
        let mut guard=slot.lock().map_err(|_|PANIC)?;
        let session=guard.as_mut().ok_or(INVALID)?;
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

/// # Safety
/// input points to len initialized immutable bytes, containing 24-byte little-endian compute records.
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

fn decode_ordered_records(input:&[u8])->std::result::Result<Vec<[u64;7]>,i32>{
    if input.is_empty()||input.len()%56!=0||input.len()>6464*56{return Err(INVALID);}
    let mut items=Vec::new();
    items.try_reserve_exact(input.len()/56).map_err(|_|SIZE)?;
    for row in input.chunks_exact(56){
        items.push(std::array::from_fn(|i|u64::from_le_bytes(row[i*8..i*8+8].try_into().unwrap())));
    }
    Ok(items)
}
pub fn preflight_timestamp_copies(id:u64,input:&[u8])->i32{
    status(||{
        let items=decode_ordered_records(input)?;
        metadata_call(id,|s|s.preflight_timestamp_copies(&items))
    })
}

/// # Safety
/// input points to immutable little-endian 56-byte tagged records for len bytes.
#[no_mangle]
pub unsafe extern "C" fn wh_native_ordered_batch_v2(id:u64,input:*const u8,len:usize)->i32{
    if input.is_null()||len==0||len%56!=0||len>6464*56{return INVALID;}
    status(||{
        let input=unsafe{slice::from_raw_parts(input,len)};
        let items=decode_ordered_records(input)?;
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
        let items=decode_ordered_records(unsafe{slice::from_raw_parts(input,len)})?;
        let slot=session_slot(id)?;
        let mut guard=slot.lock().map_err(|_|PANIC)?;
        let session=guard.as_mut().ok_or(INVALID)?;
        if session.failed{return Err(BACKEND);}
        let ticket=match session.context.compute_async_op(&items){
            Ok(ticket)=>ticket,Err(Error::Invalid)=>return Err(INVALID),
            Err(Error::Limit)=>return Err(SIZE),
            Err(Error::Backend)=>{session.failed=true;return Err(BACKEND);}
        };
        unsafe{out.write_unaligned(ticket)};Ok(())
    })
}

/// # Safety
/// input points to len initialized immutable bytes; out points to a disjoint, exclusively writable 128-byte layout buffer.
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

pub fn retail_constant_profile(id:u64,input:&[u8],out:&mut [u32;64])->i32{
    if input.is_empty()||input.len()>1024*1024{return INVALID;}
    status(||{*out=metadata_call(id,|s|s.retail_constant_profile(input))?;Ok(())})
}
pub fn retail_root_profile(id:u64,input:&[u8],out:&mut [u32;32])->i32{
    if input.is_empty()||input.len()>1024*1024{return INVALID;}
    status(||{*out=metadata_call(id,|s|s.retail_root_profile(input))?;Ok(())})
}

/// # Safety
/// out points to writable storage for one u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_table_snapshot_v2(id:u64,backing:u64,offset:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let table=buffer_call(id,|s|s.table_snapshot(backing,offset,size))?;unsafe{out.write_unaligned(table)};Ok(())})
}

// Experimental native-owned sparse image transport. It is intentionally
// separate from guest reserved-buffer and explicit heap-alias semantics.
fn sparse_image_control_enabled()->std::result::Result<(),i32>{
    if (std::env::var("WORMHOLE_NATIVE_SPARSE_IMAGE_CONTROL").as_deref()!=Ok("1")&&
        std::env::var("WORMHOLE_NATIVE_XBOX_SPARSE_TEXTURES").as_deref()!=Ok("1"))||
        std::env::var("WORMHOLE_NATIVE_SPARSE_IMAGES").as_deref()!=Ok("1"){return Err(INVALID);}
    Ok(())
}
pub fn sparse_image_control_create(id:u64,width:u32,height:u32,layers:u32,mips:u32,dxgi:u32,out:&mut u64)->i32{
    status(||{sparse_image_control_enabled()?;*out=buffer_call(id,|s|s.sparse_wire_create(width,height,layers,mips,dxgi))?;Ok(())})
}
pub fn sparse_image_control_geometry(id:u64,image:u64,out:&mut [u64;13])->i32{
    status(||{sparse_image_control_enabled()?;*out=metadata_call(id,|s|s.sparse_wire_geometry(image))?;Ok(())})
}
pub fn sparse_image_control_bind(id:u64,data:&[u8],out:&mut u64)->i32{
    status(||{sparse_image_control_enabled()?;*out=coherent_call(id,|s|s.sparse_wire_bind(data))?;Ok(())})
}
pub fn sparse_image_control_transfer(id:u64,data:&[u8],out:&mut u64)->i32{
    status(||{sparse_image_control_enabled()?;*out=coherent_call(id,|s|s.sparse_wire_transfer(data))?;Ok(())})
}
pub fn sparse_image_control_destroy(id:u64,image:u64)->i32{
    status(||{sparse_image_control_enabled()?;buffer_call(id,|s|s.sparse_wire_destroy(image))})
}
pub fn sparse_image_control_heap_create(id:u64,image:u64,bytes:u64,out:&mut u64)->i32{
    status(||{sparse_image_control_enabled()?;*out=buffer_call(id,|s|s.sparse_explicit_heap_create(image,bytes))?;Ok(())})
}
pub fn sparse_image_control_heap_destroy(id:u64,heap:u64)->i32{
    status(||{sparse_image_control_enabled()?;buffer_call(id,|s|s.sparse_explicit_heap_destroy(heap))})
}
pub fn sparse_image_control_explicit_maps(id:u64,data:&[u8],out:&mut u64)->i32{
    status(||{sparse_image_control_enabled()?;*out=buffer_call(id,|s|s.sparse_wire_explicit_maps(data))?;Ok(())})
}
pub fn retail_indirect_dispatch(id:u64,batch:u64,args:u64,offset:u64,count:u64,count_offset:u64,max_count:u32,stride:u32)->i32{
    status(||buffer_call(id,|s|s.retail_indirect_dispatch(batch,args,offset,count,count_offset,max_count,stride)))
}
pub fn retail_feature_format(id:u64,format:u32,samples:u32,out:&mut [u32;3])->i32{
    status(||{*out=metadata_call(id,|s|s.retail_feature_format(format,samples))?;Ok(())})
}
pub fn retail_sparse_texture_copy(id:u64,image:u64,buffer:u64,offset:u64,pitch:u32,sub:u32,upload:u32)->i32{
    if upload>1||std::env::var("WORMHOLE_NATIVE_XBOX_SPARSE_TEXTURES").as_deref()!=Ok("1"){return INVALID;}
    status(||{sparse_image_control_enabled()?;buffer_call(id,|s|s.sparse_guest_copy(image,buffer,offset,pitch,sub,upload==1))})
}
pub fn retail_sparse_texture_region(id:u64,image:u64,buffer:u64,offset:u64,pitch:u32,sub:u32,upload:u32,rect:[u32;4])->i32{
    if upload>1||std::env::var("WORMHOLE_NATIVE_XBOX_SPARSE_TEXTURES").as_deref()!=Ok("1"){return INVALID;}
    status(||{sparse_image_control_enabled()?;buffer_call(id,|s|s.sparse_guest_region(image,buffer,offset,pitch,sub,upload==1,rect))})
}
pub fn retail_sparse_image_copy(id:u64,dst:u64,src:u64,dsub:u32,ssub:u32,rect:[u32;4],dest:[u32;2])->i32{
    if std::env::var("WORMHOLE_NATIVE_XBOX_SPARSE_TEXTURES").as_deref()!=Ok("1"){return INVALID;}
    status(||{sparse_image_control_enabled()?;buffer_call(id,|s|s.sparse_guest_image_copy(dst,src,dsub,ssub,rect,dest))})
}
pub fn sparse_image_control_explicit_regions(id:u64,data:&[u8],out:&mut u64)->i32{
    status(||{sparse_image_control_enabled()?;*out=buffer_call(id,|s|s.sparse_wire_explicit_regions(data))?;Ok(())})
}
// Explicit host-side reserved-buffer profile. No Xbox slot mapping yet.
/// # Safety
/// out points to writable storage for one u64.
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

/// # Safety
/// out points to writable storage for one u64.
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

/// # Safety
/// input points to len initialized immutable bytes containing little-endian u64 resource IDs.
#[no_mangle]
pub unsafe extern "C" fn wh_native_buffer_residency_v2(id:u64,make:u32,input:*const u8,len:usize)->i32{
    if make>1||input.is_null()||len==0||len%8!=0||len>64*8{return INVALID;}
    status(||{let ids:Vec<u64>=unsafe{slice::from_raw_parts(input,len)}.chunks_exact(8).map(|p|u64::from_le_bytes(p.try_into().unwrap())).collect();
        buffer_call(id,|s|s.buffer_residency(&ids,make==1))})
}
/// # Safety
/// out points to writable storage for two consecutive u64 words.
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
/// # Safety
/// out points to writable storage for one u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_image_heap_create_v2(id:u64,bytes:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.image_heap_create(bytes))?;unsafe{out.write_unaligned(h)};Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_image_heap_destroy_v2(id:u64,heap:u64)->i32{
    status(||buffer_call(id,|s|s.image_heap_destroy(heap)))
}
/// # Safety
/// out points to writable storage for one u64.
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
/// # Safety
/// out points to writable storage for one u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_tile_view_create_v2(id:u64,pool:u64,offset:u64,size:u64,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.tile_view_create(pool,offset,size))?;unsafe{out.write_unaligned(h)};Ok(())})
}
/// # Safety
/// input points to len initialized immutable bytes containing 32-byte little-endian region records.
#[no_mangle]
pub unsafe extern "C" fn wh_native_sparse_regions_v2(id:u64,buffer:u64,input:*const u8,len:usize)->i32{
    if input.is_null()||len==0||len%32!=0||len>64*32{return INVALID;}
    status(||{
        let regions:Vec<[u64;4]>=unsafe{slice::from_raw_parts(input,len)}.chunks_exact(32).map(|p|std::array::from_fn(|i|u64::from_le_bytes(p[i*8..i*8+8].try_into().unwrap()))).collect();
        buffer_call(id,|s|s.sparse_tile_regions(buffer,&regions))
    })
}

/// Driver-reported static triangle BLAS requirements, no resource creation.
/// # Safety
/// out points to two writable u64 words.
#[no_mangle]
pub unsafe extern "C" fn wh_native_bvh_prebuild_v2(id:u64,count:u32,stride:u64,flags:u32,opaque:u32,out:*mut u64)->i32{
    if out.is_null()||opaque>1{return INVALID;}
    status(||{let sizes=metadata_call(id,|s|s.raytrace_guest_prebuild(count,stride,flags,opaque==1))?;
        unsafe{out.write_unaligned(sizes.result);out.add(1).write_unaligned(sizes.scratch);}Ok(())})
}

/// Query the selected native device clock; unsupported timestamp domains
/// leave the output untouched and do not poison a healthy session.
pub fn queue_clock_calibration(id:u64,out:&mut [u64;3])->i32{
    status(||{
        let slot=session_slot(id)?;
        let guard=slot.lock().map_err(|_|PANIC)?;
        let session=guard.as_ref().ok_or(INVALID)?;
        if session.failed{return Err(BACKEND);}
        let sample=session.context.clock_calibration().map_err(|_|BACKEND)?.ok_or(UNSUPPORTED)?;
        *out=sample;Ok(())
    })
}
pub fn queue_timestamp_frequency(id:u64,out:&mut u64)->i32{
    status(||{
        let hz=metadata_call(id,|s|s.queue_timestamp_frequency())?.ok_or(UNSUPPORTED)?;
        *out=hz;Ok(())
    })
}

/// Allocate a real native query pool; no query result is implied.
/// # Safety
/// out points to one writable u64.
#[no_mangle]
pub unsafe extern "C" fn wh_native_query_heap_create_v2(id:u64,kind:u32,count:u32,node:u32,out:*mut u64)->i32{
    if out.is_null(){return INVALID;}
    status(||{let h=buffer_call(id,|s|s.query_heap_create(kind,count,node))?;unsafe{out.write_unaligned(h)};Ok(())})
}
#[no_mangle]
pub extern "C" fn wh_native_query_heap_destroy_v2(id:u64,heap:u64)->i32{
    status(||buffer_call(id,|s|s.query_heap_destroy(heap)))
}

#[cfg(test)]
mod core_session_tests{
    use super::*;
    #[test]
    #[ignore="requires Vulkan and validation layer"]
    fn core_independent_sessions_vulkan(){
        let path=b"/tmp";
        let (mut a,mut b)=(0u64,0u64);
        unsafe{
            assert_eq!(wh_native_open_v2(path.as_ptr(),path.len(),0,&mut a),0);
            assert_eq!(wh_native_open_v2(path.as_ptr(),path.len(),0,&mut b),0);
        }
        assert_ne!(a,b);
        let slot=session_slot(a).unwrap();
        let held=slot.lock().unwrap();
        let (send,recv)=std::sync::mpsc::channel();
        let worker=std::thread::spawn(move||{
            let mut value=0;
            let code=unsafe{wh_native_timeline_v2(b,&mut value)};
            send.send((code,value)).unwrap();
        });
        // The second session must complete while the first lock remains
        // held. Always release and join before asserting the outcome.
        let result=recv.recv_timeout(std::time::Duration::from_secs(5));
        drop(held);worker.join().unwrap();
        let (code,value)=result.unwrap();
        assert_eq!(code,0);assert!(value>0);
        assert_eq!(wh_native_close_v2(a),0);
        assert!(slot.lock().unwrap().is_none());
        let mut value=0;assert_eq!(unsafe{wh_native_timeline_v2(a,&mut value)},INVALID);
        assert_eq!(wh_native_close_v2(b),0);
        println!("CORE INDEPENDENT_SESSIONS PASS sessions=2 stale_rejected=1");
    }
}

/// Snapshot version 1: 24 native-endian u64 words. This reports cached
/// completion evidence, not an implicit wait or fresh GPU counter query.
/// # Safety
/// out points to a writable array of 24 u64 values, exclusive for the call.
#[no_mangle]
pub unsafe extern "C" fn wh_native_core_stats_v2(id:u64,out:*mut u64,words:usize)->i32{
    if out.is_null()||words!=24{return INVALID;}
    status(||{
        let stats=metadata_call(id,|s|Ok(s.core_stats()))?;
        for (i,value) in stats.into_iter().enumerate(){unsafe{out.add(i).write_unaligned(value)};}
        Ok(())
    })
}

/// Enroll an independently owned, non-addressable transfer buffer in
/// bounded automatic residency. Disabling restores resident backing first.
#[no_mangle]
pub extern "C" fn wh_native_manage_buffer_v2(id:u64,buffer:u64,enabled:u32)->i32{
    if enabled>1{return INVALID;}
    status(||coherent_call(id,|s|s.manage_buffer(buffer,enabled==1)))
}
/// # Safety
/// out points to a writable array of six u64 words, exclusive for the call.
#[no_mangle]
pub unsafe extern "C" fn wh_native_managed_stats_v2(id:u64,out:*mut u64,words:usize)->i32{
    if out.is_null()||words!=6{return INVALID;}
    status(||{
        let stats=metadata_call(id,|s|Ok(s.managed_stats()))?;
        for (i,value) in stats.into_iter().enumerate(){unsafe{out.add(i).write_unaligned(value)};}
        Ok(())
    })
}
/// Read-only failure status, deliberately available even for a poisoned
/// session. Never enters the driver or resumes work on a failed device.
/// # Safety
/// out points to one writable u32.
#[no_mangle]
pub unsafe extern "C" fn wh_native_session_health_v2(id:u64,out:*mut u32)->i32{
    if out.is_null(){return INVALID;}
    status(||{
        let slot=session_slot(id)?;
        let value=match slot.lock(){
            Ok(guard)=>if guard.as_ref().ok_or(INVALID)?.failed{1}else{0},
            Err(poison)=>{if poison.into_inner().is_none(){return Err(INVALID);}2},
        };
        unsafe{out.write_unaligned(value)};Ok(())
    })
}
