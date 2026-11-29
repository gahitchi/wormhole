#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Exercise exact production sweep helpers with abstract region states."""
import argparse
from pathlib import Path
import subprocess
import tempfile

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("engine", type=Path)
a = p.parse_args()
s = (a.engine / "runtime/d3d12/src/device/heap.rs").read_text()
start = "// BEGIN WORMHOLE FREE HEAP SWEEP"
end = "// END WORMHOLE FREE HEAP SWEEP"
assert s.count(start) == s.count(end) == 1
helper = s[s.index(start):s.index(end)]
tests = r'''
use std::{collections::BTreeMap, sync::Arc};
#[test]
fn positive_proof_only() {
    assert!(!completely_free(0, 0, |_| Some((0, 64, true))));
    assert!(!completely_free(0, 64, |_| None));
    assert!(!completely_free(0, 64, |_| Some((0, 64, false))));
    assert!(!completely_free(0, 64, |_| Some((1, 64, true))));
    assert!(!completely_free(16, 64, |_| Some((0, 16, true))));
    assert!(!completely_free(u64::MAX - 4, u64::MAX, |_| Some((u64::MAX - 4, 8, true))));
    assert!(completely_free(12, 96, |at| Some((at / 32 * 32, 32, true))));
    assert!(!completely_free(12, 96, |at| Some((at / 32 * 32, 32, at < 64))));
}
#[test]
fn pin_and_ownership_are_independent() {
    let mut map: BTreeMap<_, _> = (0..5).map(|id| (id*64, Arc::new((id+1)*64))).collect();
    let pin = map[&0].clone();
    let mut queried = Vec::new();
    let result = sweep_released(&mut map, |end| *end, |start, _| {
        queried.push(start);
        start == 64 || start == 0
    });
    assert_eq!(queried, [64,128,192,256]);
    assert_eq!((result.pinned,result.retained,result.released), (1,3,1));
    assert_eq!((result.pinned_bytes,result.retained_bytes,result.released_bytes), (64,192,64));
    assert_eq!(map.keys().copied().collect::<Vec<_>>(), [0,128,192,256]);
    drop(pin);
    let result = sweep_released(&mut map, |end| *end, |start,_| start == 0);
    assert_eq!(result.released, 1);
    assert_eq!(sweep_released(&mut map, |end| *end, |_,_| false).released, 0);
}
#[test]
fn modeled_577_heap_registry() {
    let mut map: BTreeMap<_, _> = (0..577u64).map(|i| (i*65536, Arc::new((i+1)*65536))).collect();
    let pins: Vec<_> = (0..577).step_by(2).map(|i| map[&(i*65536)].clone()).collect();
    let result = sweep_released(&mut map, |end| *end, |start,_| start / 65536 % 3 == 0);
    assert_eq!(result.pinned, pins.len());
    assert_eq!(result.released, (0..577).filter(|i| i%2==1 && i%3==0).count());
    assert_eq!(result.pinned+result.retained+result.released,577);
    println!("RENDER_SWEEP_MODEL entries=577 pinned={} retained={} released={} released_registry_bytes={}",result.pinned,result.retained,result.released,result.released_bytes);
}
'''
with tempfile.TemporaryDirectory(prefix="wormhole-render-sweep-") as tmp:
    path = Path(tmp) / "sweep.rs"
    path.write_text(helper + tests)
    exe = path.with_suffix("")
    subprocess.run(["rustc", "--edition=2024", "-O", "--test", str(path), "-o", str(exe)], check=True)
    subprocess.run([str(exe), "--nocapture", "--test-threads=1"], check=True)
