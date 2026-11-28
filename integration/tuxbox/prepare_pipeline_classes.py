#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare opt-in class-aware admission using the same atomic budget."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace, SCHED, TESTS

def prepare(engine):
    old = {p: (engine / p).read_text() for p in (SCHED, TESTS)}
    s = old[SCHED]
    s = replace(s, '''        Some(wormhole_budget::Budget::new(wormhole_budget::Limits {
            jobs: slots, bytes,
        }))''',
                '''        let limits = wormhole_budget::Limits { jobs: slots, bytes };
        let budget = match std::env::var_os("WORMHOLE_PIPELINE_LARGE_SLOTS") {
            None => wormhole_budget::Budget::new(limits),
            Some(value) => {
                let cap = value.to_str().and_then(|v| v.parse::<usize>().ok())
                    .filter(|&v| v <= slots).unwrap_or(0);
                crate::diagnostics::log(&format!(
                    "Wormhole large pipeline budget: {cap} slots, threshold={TRACE_LARGE} bytes"));
                wormhole_budget::Budget::with_large_limit(limits, TRACE_LARGE, cap)
            }
        };
        Some(budget)''')
    tests = old[TESTS] + '''
#[test]
fn pipeline_large_class_leaves_capacity_for_small_inputs() {
    let budget = wormhole_budget::Budget::with_large_limit(
        wormhole_budget::Limits { jobs: 2, bytes: 4 * super::TRACE_LARGE },
        super::TRACE_LARGE, 1,
    );
    let held = budget.try_reserve(super::TRACE_LARGE).unwrap();
    let denied = super::reserve_pipeline(&budget, super::TRACE_LARGE,
        std::time::Duration::ZERO, 4);
    assert!(matches!(denied, Err(wormhole_budget::WaitDenied::Admission(
        wormhole_budget::Denied::LargeLimit))));
    assert_eq!(super::run_with_budget_bytes(&budget, "small", 4096, || Ok(19)).unwrap(), 19);
    drop(held);
    assert_eq!(super::run_with_budget_bytes(&budget, "large", super::TRACE_LARGE, || Ok(23)).unwrap(), 23);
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
