#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare opt-in finite waiting for already-accounted provider requests."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace, SCHED, TESTS

def prepare(engine):
    old = {p: (engine / p).read_text() for p in (SCHED, TESTS)}
    s = old[SCHED]
    anchor = "fn run_with_budget_bytes<R, F: FnOnce() -> windows::core::Result<R>>("
    s = replace(s, anchor, '''// Only the explicitly selected bounded policy may wait. A nested call on
// our helper thread never waits for a slot held by its own parent.
std::thread_local! {
    static IN_BOUNDED_HELPER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn wait_policy() -> (std::time::Duration, usize) {
    static POLICY: std::sync::OnceLock<(std::time::Duration, usize)> = std::sync::OnceLock::new();
    *POLICY.get_or_init(|| {
        let ms = std::env::var("WORMHOLE_PIPELINE_WAIT_MS").ok()
            .and_then(|v| v.parse::<u64>().ok()).filter(|&v| v <= 5000).unwrap_or(0);
        let waiters = std::env::var("WORMHOLE_PIPELINE_MAX_WAITERS").ok()
            .and_then(|v| v.parse::<usize>().ok()).filter(|&v| v <= 32).unwrap_or(4);
        (std::time::Duration::from_millis(ms), waiters)
    })
}

fn reserve_pipeline<'a>(budget: &'a wormhole_budget::Budget, bytes: u64,
    wait: std::time::Duration, max_waiters: usize)
    -> Result<wormhole_budget::Lease<'a>, wormhole_budget::WaitDenied>
{
    if IN_BOUNDED_HELPER.with(|v| v.get()) || wait.is_zero() {
        budget.try_reserve(bytes).map_err(wormhole_budget::WaitDenied::Admission)
    } else {
        budget.reserve_for(bytes, wait, max_waiters)
    }
}

fn run_with_budget_bytes<R, F: FnOnce() -> windows::core::Result<R>>(''')
    s = replace(s, '    let _lease = match budget.try_reserve(bytes.max(1)) {',
                '''    let (wait, max_waiters) = wait_policy();
    let _pause = (!wait.is_zero()).then(crate::title_watchdog::pause);
    let _lease = match reserve_pipeline(budget, bytes.max(1), wait, max_waiters) {''')
    s = replace(s, '        Err(_) => {\n            static DENIED: AtomicU64',
                '        Err(reason) => {\n            static DENIED: AtomicU64')
    s = replace(s, 'input={bytes} bytes): {label}', 'input={bytes} bytes, {reason:?}): {label}')
    s = replace(s, '    run_logged_inner(label, job, |_, error| {',
                '''    run_logged_inner(label, || {
        // This scope lives on the actual driver helper, not its waiting caller.
        struct Reset(bool);
        impl Drop for Reset {
            fn drop(&mut self) { IN_BOUNDED_HELPER.with(|v| v.set(self.0)); }
        }
        let _reset = Reset(IN_BOUNDED_HELPER.with(|v| v.replace(true)));
        job()
    }, |_, error| {''')
    tests = old[TESTS] + '''
#[test]
fn nested_helper_never_waits_for_its_own_slot() {
    let budget = wormhole_budget::Budget::new(wormhole_budget::Limits { jobs: 1, bytes: 10 });
    let r = super::run_with_budget_bytes(&budget, "outer", 10, || {
        let nested = super::reserve_pipeline(&budget, 1, std::time::Duration::from_secs(1), 4);
        assert!(matches!(nested, Err(wormhole_budget::WaitDenied::Admission(_))));
        assert_eq!(budget.waiting(), 0);
        Ok(11)
    });
    assert_eq!(r.unwrap(), 11);
    assert_eq!(budget.snapshot().active_jobs, 0);
}
'''
    return old, {SCHED: s, TESTS: tests}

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
