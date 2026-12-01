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
