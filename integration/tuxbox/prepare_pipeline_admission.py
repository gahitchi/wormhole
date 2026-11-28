#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Review-only source transformation for the composed private engine."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import tomllib

SCHED = "runtime/d3d12/src/big_stack.rs"
TESTS = "runtime/d3d12/src/tests/big_stack.rs"
MANIFEST = "runtime/d3d12/Cargo.toml"
LOCK = "Cargo.lock"
CALLERS = {
    "runtime/d3d12/src/device/graphics.rs": (2, 0),
    "runtime/d3d12/src/device/compute.rs": (2, 2),
    "runtime/d3d12/src/device/stream.rs": (3, 0),
}
FALLBACK = "runtime/d3d12/src/device/fallback.rs"

def replace(source, old, new):
    if source.count(old) != 1:
        raise ValueError("unexpected source anchor: " + repr(old[:100]))
    return source.replace(old, new, 1)

WRAPPER = '''// Modified by Wormhole: opt-in process-wide pipeline admission.
// Legacy deadline and deferred behavior stays unchanged when the option is unset.
fn bounded_budget() -> Option<&'static wormhole_budget::Budget> {
    static BUDGET: std::sync::OnceLock<Option<wormhole_budget::Budget>> = std::sync::OnceLock::new();
    BUDGET.get_or_init(|| {
        let value = std::env::var_os("WORMHOLE_PIPELINE_SLOTS")?;
        let slots = value.to_str().and_then(|s| s.parse::<usize>().ok())
            .filter(|&n| (1..=16).contains(&n)).unwrap_or(0);
        crate::diagnostics::log(&format!(
            "Wormhole bounded pipeline mode: {slots} slots (0 means invalid configuration, fail closed)"
        ));
        Some(wormhole_budget::Budget::new(wormhole_budget::Limits {
            jobs: slots, bytes: u64::MAX,
        }))
    }).as_ref()
}

pub(crate) fn bounded_enabled() -> bool {
    bounded_budget().is_some()
}

fn run_with_budget<R, F: FnOnce() -> windows::core::Result<R>>(
    budget: &wormhole_budget::Budget, label: &str, job: F,
) -> windows::core::Result<R> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use windows::Win32::Foundation::E_OUTOFMEMORY;
    let _lease = match budget.try_reserve(1) {
        Ok(lease) => lease,
        Err(_) => {
            static DENIED: AtomicU64 = AtomicU64::new(0);
            let count = DENIED.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
            if count.is_power_of_two() {
                crate::diagnostics::log(&format!("Wormhole pipeline admission denied ({count} total): {label}"));
            }
            return Err(windows::core::Error::from_hresult(E_OUTOFMEMORY));
        }
    };
    run_logged_inner(label, job, |_, error| {
        crate::diagnostics::log(&format!("Wormhole pipeline helper spawn failed: {error}"));
        Err(windows::core::Error::from_hresult(E_OUTOFMEMORY))
    })
}

/// Driver calls returning a Windows result use this entry point.
pub(crate) fn run_logged_result<R, F: FnOnce() -> windows::core::Result<R>>(
    label: &str, job: F,
) -> windows::core::Result<R> {
    match bounded_budget() {
        Some(budget) => run_with_budget(budget, label, job),
        None => run_logged(label, job),
    }
}

pub(crate) fn run_logged<R, F: FnOnce() -> R>(label: &str, job: F) -> R {
    run_logged_inner(label, job, |job, _| job())
}

'''
OLD = "pub(crate) fn run_logged<R, F: FnOnce() -> R>(label: &str, job: F) -> R {"
INNER = """fn run_logged_inner<R, F: FnOnce() -> R>(
    label: &str, job: F, spawn_failure: impl FnOnce(F, std::io::Error) -> R,
) -> R {"""
NEW_TESTS = '''
// Wormhole bounded mode tests use a private ledger, not the global environment.
#[test]
fn bounded_admission_rejects_without_executing_and_releases_after_join() {
    use std::sync::Barrier;
    use windows::Win32::Foundation::E_OUTOFMEMORY;
    let budget = wormhole_budget::Budget::new(wormhole_budget::Limits {
        jobs: 1, bytes: u64::MAX,
    });
    let started = Barrier::new(2);
    let release = Barrier::new(2);
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| super::run_with_budget(&budget, "hold", || {
            started.wait();
            release.wait();
            Ok(17)
        }));
        started.wait();
        let rejected = super::run_with_budget(&budget, "busy", || -> windows::core::Result<()> {
            panic!("denied closure executed");
        });
        let active = budget.snapshot().active_jobs;
        release.wait();
        assert_eq!(worker.join().unwrap().unwrap(), 17);
        assert_eq!(rejected.unwrap_err().code(), E_OUTOFMEMORY);
        assert_eq!(active, 1);
    });
    assert_eq!(budget.snapshot().active_jobs, 0);
    assert_eq!(super::run_with_budget(&budget, "reuse", || Ok(19)).unwrap(), 19);
}

#[test]
fn bounded_admission_returns_driver_error_and_releases_lease() {
    use windows::Win32::Foundation::E_OUTOFMEMORY;
    let budget = wormhole_budget::Budget::new(wormhole_budget::Limits {
        jobs: 2, bytes: u64::MAX,
    });
    let result = super::run_with_budget(&budget, "error", || -> windows::core::Result<()> {
        Err(windows::core::Error::from_hresult(E_OUTOFMEMORY))
    });
    assert_eq!(result.unwrap_err().code(), E_OUTOFMEMORY);
    assert_eq!(budget.snapshot().active_jobs, 0);
}

#[test]
fn bounded_admission_honors_scope_and_borrowed_input() {
    let budget = wormhole_budget::Budget::new(wormhole_budget::Limits {
        jobs: 1, bytes: u64::MAX,
    });
    let text = String::from("native-pipeline");
    assert_eq!(super::run_with_budget(&budget, "borrowed", || Ok(text.as_str())).unwrap(),
               text.as_str());
    assert_eq!(budget.snapshot().active_jobs, 0);
}

#[test]
fn bounded_deadline_mode_never_detaches_or_queues() {
    // Execute this test in a separate process with WORMHOLE_PIPELINE_SLOTS=1.
    if std::env::var("WORMHOLE_PIPELINE_SLOTS").ok().as_deref() != Some("1") {
        return;
    }
    let gate = super::bounded_budget().unwrap();
    let lease = gate.try_reserve(1).unwrap();
    let result = super::run_deadline("busy", || -> windows::core::Result<()> {
        panic!("denied deadline closure executed");
    });
    match result {
        super::PipelineWait::Ready(Err(e)) => {
            assert_eq!(e.code(), windows::Win32::Foundation::E_OUTOFMEMORY);
        }
        _ => panic!("bounded mode did not return an explicit failure"),
    }
    assert!(super::queue().is_empty());
    drop(lease);
    assert!(matches!(super::run_deadline("ready", || Ok(23)),
                     super::PipelineWait::Ready(Ok(23))));
    assert_eq!(gate.snapshot().active_jobs, 0);
    assert_eq!(super::inflight(), 0);
}
'''

def prepare(engine):
    paths = [SCHED, TESTS, MANIFEST, LOCK, FALLBACK, *CALLERS]
    old = {p: (engine / p).read_text() for p in paths}
    new = dict(old)
    s = old[SCHED]
    # The local background cap is deliberately left intact.
    s = replace(s, OLD, WRAPPER + INNER)
    s = replace(s, "Ok(handle) => Some(handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)).0),\n            Err(_) => None,",
                "Ok(handle) => Ok(handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)).0),\n            Err(error) => Err(error),")
    s = replace(s, 'Some(value) => value,\n        None => (slot.take().expect("pipeline job already taken"))(),',
                'Ok(value) => value,\n        Err(error) => spawn_failure(slot.take().expect("pipeline job already taken"), error),')
    s = replace(s, """pub(crate) fn run_deadline<R, F>(label: &str, job: F) -> PipelineWait<R>
where
    R: Send + 'static,
    F: FnOnce() -> R + Send + 'static,
{
    let deadline = pipeline_deadline();""",
                """pub(crate) fn run_deadline<R, F>(label: &str, job: F) -> PipelineWait<windows::core::Result<R>>
where
    R: Send + 'static,
    F: FnOnce() -> windows::core::Result<R> + Send + 'static,
{
    if bounded_enabled() {
        return PipelineWait::Ready(run_logged_result(label, job));
    }
    let deadline = pipeline_deadline();""")
    new[SCHED] = s
    new[TESTS] = old[TESTS] + NEW_TESTS
    for p, (sync, deferred) in CALLERS.items():
        s = old[p]
        if (s.count("crate::big_stack::run_logged("), s.count("crate::big_stack::run_deadline(")) != (sync, deferred):
            raise ValueError("unexpected callsite count: " + p)
        new[p] = "// Modified by Wormhole: shared pipeline admission.\n" + s.replace(
            "crate::big_stack::run_logged(", "crate::big_stack::run_logged_result(")
    # Detect any other driver callsite using the scheduler before modifying files.
    for p in (engine / "runtime/d3d12/src").rglob("*.rs"):
        rel = p.relative_to(engine).as_posix()
        if rel in CALLERS or rel in (SCHED, TESTS):
            continue
        if re.search(r"\bbig_stack::(?:run_logged|run_deadline)\s*\(", p.read_text()):
            raise ValueError("unreviewed scheduler callsite: " + rel)
    new[FALLBACK] = "// Modified by Wormhole: bounded diagnostic mode requires real pipelines.\n" + replace(
        old[FALLBACK], "pub(super) fn enabled() -> bool {\n",
        "pub(super) fn enabled() -> bool {\n    if crate::big_stack::bounded_enabled() { return false; }\n")
    new[MANIFEST] = replace(old[MANIFEST], "[dependencies]\n",
        '[dependencies]\nwormhole-budget = { path = "../../../crates/wormhole-budget" }\n')
    # Add just the dependency edge and local package; do not resolve or upgrade registry dependencies.
    lock = old[LOCK]
    parsed = tomllib.loads(lock)
    packages = parsed["package"]
    if any(p["name"] == "wormhole-budget" for p in packages):
        raise ValueError("budget already in lockfile")
    start = lock.index('[[package]]\nname = "tuxbox-d3d12"\n')
    end = lock.index("\n[[package]]", start + 1)
    block = lock[start:end]
    revised = replace(block, ' "windows",\n]', ' "windows",\n "wormhole-budget",\n]')
    new[LOCK] = lock[:start] + revised + lock[end:] + '\n[[package]]\nname = "wormhole-budget"\nversion = "0.1.0"\n'
    after = tomllib.loads(new[LOCK])
    expected = tomllib.loads(lock)
    for p in expected["package"]:
        if p["name"] == "tuxbox-d3d12":
            p["dependencies"].append("wormhole-budget")
    expected["package"].append({"name": "wormhole-budget", "version": "0.1.0"})
    if after != expected:
        raise ValueError("unexpected lockfile difference")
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
        for folder, source in [("before", old[p]), ("after", new[p])]:
            dest = output / folder / p
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(source)
        receipt[p] = {k: hashlib.sha256(v.encode()).hexdigest() for k,v in
                      [("before", old[p]), ("after", new[p])]}
    (output / "manifest.json").write_text(json.dumps(receipt, indent=2)+"\n")
    print("Prepared", len(receipt), "reviewed candidate files in", output)
    print("No engine files modified.")

if __name__ == "__main__":
    main()
