#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Exercise the actual production selection methods, with host-only state/flag shims."""
import argparse
from pathlib import Path
import subprocess
import tempfile

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("engine", type=Path)
a = p.parse_args()
root = a.engine / "runtime/d3d12/src/device"
r = (root / "placement/residency.rs").read_text()
s = (root / "placement.rs").read_text()

def section(src, start, end):
    assert src.count(start) == src.count(end) == 1
    i, j = src.index(start), src.index(end)
    assert i < j
    return src[i:j]

method = section(r, "    pub(super) fn can_defer_first_flush(", "    /// The first mip with memory;")
policy = section(s, "fn defer_flush_selection(", "impl PlacementMemory {")
shim = r'''
#![allow(dead_code, non_camel_case_types)]
use std::sync::{Mutex, MutexGuard};
use std::sync::atomic::{AtomicBool, Ordering};
use std::ops::{BitAnd, BitOr};
#[derive(Clone, Copy)]
struct D3D12_RESOURCE_FLAGS(u32);
const D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAGS(1);
const D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAGS(2);
const D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAGS(4);
impl BitAnd for D3D12_RESOURCE_FLAGS {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self { Self(self.0 & rhs.0) }
}
impl BitOr for D3D12_RESOURCE_FLAGS {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self { Self(self.0 | rhs.0) }
}
fn lock<T>(v: &Mutex<T>) -> MutexGuard<'_, T> { v.lock().unwrap() }
mod tracking {
    #[derive(Clone, Copy)]
    pub enum Arrival { Flush(u64), Submit(u64), Noted }
}
mod residency {
    use super::*;
    pub(super) enum Residency { Committed, Reserved { backing: Mutex<Option<()>>, whole: AtomicBool } }
    impl Residency {
'''
tests = r'''
#[test]
fn full_cross_product_of_flush_and_residency_states() {
    use residency::Residency;
    use tracking::Arrival;
    let mut count = 0;
    for enabled in [false, true] {
        for held in [false, true] {
            for arrival in [Arrival::Flush(0), Arrival::Submit(0), Arrival::Noted] {
                for backed in [false, true] {
                    for whole in [false, true] {
                        for flags in 0..8 {
                            let res = Residency::Reserved { backing: Mutex::new(backed.then_some(())), whole: AtomicBool::new(whole) };
                            let actual = defer_flush_selection(arrival, held, enabled)
                                && res.can_defer_first_flush(D3D12_RESOURCE_FLAGS(flags));
                            let expected = enabled && !held && matches!(arrival, Arrival::Flush(_)) && !backed && !whole && flags == 0;
                            assert_eq!(actual, expected);
                            count += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(!Residency::Committed.can_defer_first_flush(D3D12_RESOURCE_FLAGS(0)));
    println!("DEFER_POLICY combinations={count} committed_preserved=1");
}
'''
with tempfile.TemporaryDirectory(prefix="wormhole-defer-") as tmp:
    path = Path(tmp) / "policy.rs"
    path.write_text(shim + method + "\n}\n}\n" + policy + tests)
    exe = path.with_suffix("")
    subprocess.run(["rustc", "--edition=2024", "-O", "--test", str(path), "-o", str(exe)], check=True)
    subprocess.run([str(exe), "--nocapture"], check=True)
