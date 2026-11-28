#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare opt-in, numeric pipeline telemetry; never modify the engine."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace, SCHED, TESTS

TELEMETRY = r'''
// Diagnostic-only observations, deliberately independent of admission policy.
// The threshold classifies combined declared input, not driver allocations.
const TRACE_LARGE: u64 = 512 << 10;

fn telemetry_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("WORMHOLE_PIPELINE_TELEMETRY")
        .is_some_and(|v| v == "1"))
}

#[derive(Default)]
struct TraceState {
    active: usize,
    large: usize,
    peak: usize,
    peak_large: usize,
}
impl TraceState {
    fn enter(&mut self, bytes: u64) {
        self.active += 1;
        self.large += usize::from(bytes >= TRACE_LARGE);
        self.peak = self.peak.max(self.active);
        self.peak_large = self.peak_large.max(self.large);
    }
    fn leave(&mut self, bytes: u64) {
        self.active -= 1;
        self.large -= usize::from(bytes >= TRACE_LARGE);
    }
}

static TRACE_STATE: std::sync::Mutex<TraceState> = std::sync::Mutex::new(TraceState {
    active: 0, large: 0, peak: 0, peak_large: 0,
});

#[derive(Clone, Copy)]
struct TraceAttempt {
    id: u64,
    bytes: u64,
    start: std::time::Instant,
}
impl TraceAttempt {
    fn new(bytes: u64) -> Option<Self> {
        if !telemetry_enabled() { return None; }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Some(Self { id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            bytes, start: std::time::Instant::now() })
    }

    fn emit(&self, detail: std::fmt::Arguments<'_>) {
        crate::diagnostics::log(&format!(
            "WORMHOLE_PSO pid={} id={} input_bytes={} {detail}",
            std::process::id(), self.id, self.bytes));
    }

    fn admitted(&self, budget: &wormhole_budget::Budget) {
        let s = budget.snapshot();
        self.emit(format_args!("event=admitted admission_us={} reserved_bytes={} reserved_jobs={} waiters={}",
            self.start.elapsed().as_micros(), s.reserved_bytes, s.active_jobs, budget.waiting()));
    }

    fn driver(self) -> TraceDriver {
        let (active, large, peak, peak_large) = {
            let mut s = TRACE_STATE.lock().unwrap_or_else(|e| e.into_inner());
            s.enter(self.bytes);
            (s.active, s.large, s.peak, s.peak_large)
        };
        self.emit(format_args!("event=begin active={active} large={large} peak={peak} peak_large={peak_large}"));
        TraceDriver { attempt: self, started: std::time::Instant::now(), status: None }
    }
}

struct TraceDriver {
    attempt: TraceAttempt,
    started: std::time::Instant,
    status: Option<i32>,
}
impl Drop for TraceDriver {
    fn drop(&mut self) {
        let elapsed = self.started.elapsed().as_micros();
        let (active, large, peak, peak_large) = {
            let mut s = TRACE_STATE.lock().unwrap_or_else(|e| e.into_inner());
            s.leave(self.attempt.bytes);
            (s.active, s.large, s.peak, s.peak_large)
        };
        let status = self.status.map_or_else(|| "unwind".to_string(), |v| format!("{:08x}", v as u32));
        self.attempt.emit(format_args!(
            "event=end driver_us={elapsed} status={status} active={active} large={large} peak={peak} peak_large={peak_large}"));
    }
}
'''

def prepare(engine):
    old = {p: (engine / p).read_text() for p in (SCHED, TESTS)}
    s = old[SCHED]
    anchor = "fn run_with_budget_bytes<R, F: FnOnce() -> windows::core::Result<R>>("
    s = replace(s, anchor, TELEMETRY + "\n" + anchor)
    s = replace(s, "    let (wait, max_waiters) = wait_policy();",
                "    let trace = TraceAttempt::new(bytes);\n    let (wait, max_waiters) = wait_policy();")
    s = replace(s, "        Err(reason) => {\n            static DENIED: AtomicU64",
                """        Err(reason) => {
            if let Some(t) = trace {
                t.emit(format_args!("event=denied admission_us={} reason={reason:?}", t.start.elapsed().as_micros()));
            }
            static DENIED: AtomicU64""")
    s = replace(s, "    run_logged_inner(label, || {\n        // This scope lives on the actual driver helper",
                """    if let Some(t) = trace { t.admitted(budget); }
    run_logged_inner(label, || {
        // This scope lives on the actual driver helper""")
    s = replace(s, '''        let _reset = Reset(IN_BOUNDED_HELPER.with(|v| v.replace(true)));
        job()
    }, |_, error| {''',
                '''        let _reset = Reset(IN_BOUNDED_HELPER.with(|v| v.replace(true)));
        let mut observation = trace.map(TraceAttempt::driver);
        let result = job();
        if let Some(t) = observation.as_mut() {
            t.status = Some(result.as_ref().err().map_or(0, |e| e.code().0));
        }
        result
    }, |_, error| {
        if let Some(t) = trace { t.emit(format_args!("event=spawn_failed")); }''')
    tests = old[TESTS] + '''
#[test]
fn pipeline_trace_counters_keep_independent_large_peak() {
    let mut trace = super::TraceState::default();
    trace.enter(1);
    trace.enter(super::TRACE_LARGE);
    trace.enter(super::TRACE_LARGE + 1);
    assert_eq!((trace.active, trace.large, trace.peak, trace.peak_large), (3, 2, 3, 2));
    trace.leave(super::TRACE_LARGE);
    trace.leave(1);
    trace.leave(super::TRACE_LARGE + 1);
    assert_eq!((trace.active, trace.large, trace.peak, trace.peak_large), (0, 0, 3, 2));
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
