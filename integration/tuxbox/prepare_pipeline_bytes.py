#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Review-only input-byte accounting for the experimental bounded provider."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace, SCHED, TESTS

COMPUTE = "runtime/d3d12/src/device/compute.rs"
GRAPHICS = "runtime/d3d12/src/device/graphics.rs"
STREAM = "runtime/d3d12/src/device/stream.rs"

def prepare(engine):
    old = {p: (engine / p).read_text() for p in (SCHED, TESTS, COMPUTE, GRAPHICS, STREAM)}
    new = {}
    s = old[SCHED]
    s = replace(s, '        Some(wormhole_budget::Budget::new(wormhole_budget::Limits {\n            jobs: slots, bytes: u64::MAX,\n        }))',
                '''        // Input-byte accounting only: driver allocations, root metadata
        // and translated inputs already held by callers are not RAM reservations.
        let bytes = match std::env::var("WORMHOLE_PIPELINE_INPUT_MIB") {
            Ok(text) => text.parse::<u64>().ok().filter(|n| (1..=4096).contains(n))
                .map_or(0, |n| n << 20),
            Err(std::env::VarError::NotPresent) => 256 << 20,
            Err(_) => 0,
        };
        crate::diagnostics::log(&format!("Wormhole shader input budget: {bytes} bytes"));
        Some(wormhole_budget::Budget::new(wormhole_budget::Limits {
            jobs: slots, bytes,
        }))''')
    s = replace(s, '''fn run_with_budget<R, F: FnOnce() -> windows::core::Result<R>>(
    budget: &wormhole_budget::Budget, label: &str, job: F,
) -> windows::core::Result<R> {''',
                '''#[cfg(test)]
fn run_with_budget<R, F: FnOnce() -> windows::core::Result<R>>(
    budget: &wormhole_budget::Budget, label: &str, job: F,
) -> windows::core::Result<R> {
    run_with_budget_bytes(budget, label, 1, job)
}

fn run_with_budget_bytes<R, F: FnOnce() -> windows::core::Result<R>>(
    budget: &wormhole_budget::Budget, label: &str, bytes: u64, job: F,
) -> windows::core::Result<R> {''')
    s = replace(s, "match budget.try_reserve(1)", "match budget.try_reserve(bytes.max(1))")
    s = replace(s, 'Wormhole pipeline admission denied ({count} total): {label}',
                'Wormhole pipeline admission denied ({count} total, input={bytes} bytes): {label}')
    s = replace(s, '''/// Driver calls returning a Windows result use this entry point.
pub(crate) fn run_logged_result<R, F: FnOnce() -> windows::core::Result<R>>(
    label: &str, job: F,
) -> windows::core::Result<R> {
    match bounded_budget() {
        Some(budget) => run_with_budget(budget, label, job),
        None => run_logged(label, job),
    }
}''',
                '''/// Sum declared input byte lengths without wraparound. Zero is charged
/// as one unit by the admission ledger.
pub(crate) fn input_bytes(lengths: impl IntoIterator<Item = usize>) -> Option<u64> {
    lengths.into_iter().try_fold(0u64, |sum, n| sum.checked_add(u64::try_from(n).ok()?))
}

/// Calculate the charge only in bounded mode; legacy creates pay no scan.
pub(crate) fn run_logged_sized<R, F: FnOnce() -> windows::core::Result<R>>(
    label: &str, input: impl FnOnce() -> Option<u64>, job: F,
) -> windows::core::Result<R> {
    match bounded_budget() {
        Some(budget) => {
            let bytes = input().ok_or_else(|| windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_OUTOFMEMORY))?;
            run_with_budget_bytes(budget, label, bytes, job)
        }
        None => run_logged(label, job),
    }
}''')
    s = replace(s, 'return PipelineWait::Ready(run_logged_result(label, job));',
                '''// All reviewed bounded callers use the sized synchronous path.
        // Never allow an unaccounted deferred submission to bypass it.
        return PipelineWait::Ready(Err(windows::core::Error::from_hresult(
            windows::Win32::Foundation::E_OUTOFMEMORY)));''')
    new[SCHED] = s
    s = old[TESTS]
    s = replace(s, '''    assert!(matches!(super::run_deadline("ready", || Ok(23)),
                     super::PipelineWait::Ready(Ok(23))));''',
                '''    assert!(matches!(super::run_deadline("unsized", || Ok(23)),
                     super::PipelineWait::Ready(Err(_))));
    assert_eq!(super::run_logged_sized("ready", || Some(8), || Ok(23)).unwrap(), 23);''')
    s += '''
#[test]
fn shader_input_bytes_limit_is_atomic_and_released() {
    use std::sync::Barrier;
    let budget = wormhole_budget::Budget::new(wormhole_budget::Limits {
        jobs: 4, bytes: 100,
    });
    let started = Barrier::new(2);
    let release = Barrier::new(2);
    std::thread::scope(|scope| {
        let hold = scope.spawn(|| super::run_with_budget_bytes(&budget, "hold", 70, || {
            started.wait();
            release.wait();
            Ok(())
        }));
        started.wait();
        let rejected = super::run_with_budget_bytes(&budget, "denied", 31, || {
            panic!("byte limit bypassed");
            #[allow(unreachable_code)]
            Ok(())
        });
        let fits = super::run_with_budget_bytes(&budget, "fits", 30, || Ok(30));
        let sample = budget.snapshot();
        release.wait();
        hold.join().unwrap().unwrap();
        assert_eq!(rejected.unwrap_err().code(), windows::Win32::Foundation::E_OUTOFMEMORY);
        assert_eq!(fits.unwrap(), 30);
        assert_eq!(sample.reserved_bytes, 70);
    });
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert_eq!(super::run_with_budget_bytes(&budget, "reuse", 100, || Ok(100)).unwrap(), 100);
    assert_eq!(budget.snapshot().active_jobs, 0);
}

#[test]
fn shader_input_lengths_check_overflow() {
    assert_eq!(super::input_bytes([1, 2, 3]), Some(6));
    assert_eq!(super::input_bytes([]), Some(0));
    #[cfg(target_pointer_width = "64")]
    assert_eq!(super::input_bytes([usize::MAX, 1]), None);
}

#[test]
fn legacy_sized_call_does_not_evaluate_charge() {
    if super::bounded_enabled() { return; }
    assert_eq!(super::run_logged_sized("legacy", || panic!("unexpected scan"), || Ok(7)).unwrap(), 7);
}
'''
    new[TESTS] = s
    s = old[COMPUTE]
    s = replace(s, 'crate::big_stack::run_logged_result(&label, || {\n                    borrowed_compile',
                'crate::big_stack::run_logged_sized(&label, || crate::big_stack::input_bytes([shader.len()]), || {\n                    borrowed_compile')
    s = replace(s, 'crate::big_stack::run_logged_result(&label, || {\n            borrowed_compile',
                'crate::big_stack::run_logged_sized(&label, || crate::big_stack::input_bytes([code.len()]), || {\n            borrowed_compile')
    s = replace(s, 'crate::big_stack::run_logged_result("null CS", || unsafe',
                'crate::big_stack::run_logged_sized("null CS", || crate::big_stack::input_bytes([host.CS.BytecodeLength]), || unsafe')
    s = replace(s, '    if translation.is_some() && reflected.is_none() && scene_root.is_none() && native.is_err() {',
                '''    if crate::big_stack::bounded_enabled()
        && native.as_ref().err().is_some_and(|e| e.code() == windows::Win32::Foundation::E_OUTOFMEMORY)
    {
        unsafe { ManuallyDrop::drop(&mut host.pRootSignature) };
        return windows::Win32::Foundation::E_OUTOFMEMORY;
    }
    if translation.is_some() && reflected.is_none() && scene_root.is_none() && native.is_err() {''')
    new[COMPUTE] = s
    s = old[GRAPHICS]
    # Charge all declared graphics bytecodes, including unused zero-length slots.
    # Rectangle-generated geometry inside the helper is not included.
    s = replace(s, '    let native = if native_desc.PrimitiveTopologyType.0 == rectangle::PIPELINE_TYPE {',
                '''    let input = || crate::big_stack::input_bytes([
        desc.VS.BytecodeLength, desc.PS.BytecodeLength, desc.DS.BytecodeLength,
        desc.HS.BytecodeLength, desc.GS.BytecodeLength,
    ]);
    let native = if native_desc.PrimitiveTopologyType.0 == rectangle::PIPELINE_TYPE {''')
    if s.count('crate::big_stack::run_logged_result(&label,') != 2:
        raise ValueError("unexpected graphics callsites")
    new[GRAPHICS] = s.replace('crate::big_stack::run_logged_result(&label,',
                              'crate::big_stack::run_logged_sized(&label, input,')
    s = old[STREAM]
    # Compute lengths just before each native call, after link/geometry changes.
    s = replace(s, '    let label = stream_label(&original);',
                '''    let label = stream_label(&original);
    let input = || {
        // SAFETY: fields and geometry_record point into the live stream storage.
        // Only descriptor lengths are read; bytecode is not dereferenced.
        let lengths = fields.iter().flatten().map(|field| unsafe { (**field).BytecodeLength });
        let extra = if !geometry_record.is_null()
            && !fields.iter().flatten().any(|field| *field == geometry_record) {
            unsafe { (*geometry_record).BytecodeLength }
        } else { 0 };
        crate::big_stack::input_bytes(lengths.chain(std::iter::once(extra)))
    };''')
    for label in ('&label', '&linked_label', '&format!("linked {label}")'):
        s = replace(s, f'crate::big_stack::run_logged_result({label},',
                    f'crate::big_stack::run_logged_sized({label}, input,')
    s = replace(s, '    let status = error.code();\n    if let (Some(pixel), Some(root))',
                '''    let status = error.code();
    if crate::big_stack::bounded_enabled() && status == windows::Win32::Foundation::E_OUTOFMEMORY {
        return initial;
    }
    if let (Some(pixel), Some(root))''')
    new[STREAM] = s
    for p in (COMPUTE, GRAPHICS, STREAM):
        if "big_stack::run_logged_result(" in new[p]:
            raise ValueError("unsized callsite remains: " + p)
    return old, new

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    engine, output = args.engine.resolve(), args.output.resolve()
    if output == engine or engine in output.parents or output.exists():
        parser.error("output must be a new directory outside the engine")
    old, new = prepare(engine)
    output.mkdir(parents=True, mode=0o700)
    receipt = {}
    for p in old:
        receipt[p] = {}
        for folder, source in [("before", old[p]), ("after", new[p])]:
            dest = output / folder / p
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(source)
            receipt[p][folder] = hashlib.sha256(source.encode()).hexdigest()
    (output / "manifest.json").write_text(json.dumps(receipt, indent=2)+"\n")
    print("Prepared", len(receipt), "candidate files; no engine files modified.")

if __name__ == "__main__":
    main()
