#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Execute upstream generic descriptor tests on the host. The sole Windows
# COM heap constructor is omitted, not simulated. Real GPU remains local.
set -euo pipefail
candidate="$(realpath -- "$1")"
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
python3 - "$candidate" "$scratch" <<'PY'
import sys
from pathlib import Path
candidate,scratch=map(Path,sys.argv[1:])
root=candidate/"after/runtime/d3d12/src"
src=(root/"device/placement/descriptors.rs").read_text()
line="use windows::Win32::Graphics::Direct3D12::*;\n"
assert src.count(line)==1
src=src.replace(line,"")
a=src.index("    pub(crate) fn heap(\n")
b=src.index("    pub(crate) fn copy(\n",a)
assert "GetCPUDescriptorHandleForHeapStart()" in src[a:b]
src=src[:a]+src[b:]
assert "D3D12_" not in src and "windows::" not in src
p=scratch/"device/placement/descriptors.rs"
p.parent.mkdir(parents=True)
p.write_text(src)
p=scratch/"tests/device/placement/descriptors.rs"
p.parent.mkdir(parents=True)
p.write_text((root/"tests/device/placement/descriptors.rs").read_text()+'''
#[test]
fn range_union_and_subtraction_match_pointwise_reference() {
    let mut state = 0x92e4_7a11_u64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((state >> 32) % 64) as usize
    };
    for _ in 0..512 {
        let a: Vec<_> = (0..12).map(|_| next()..next()).collect();
        let b: Vec<_> = (0..12).map(|_| next()..next()).collect();
        let merged = coalesce(&a);
        let uncovered = outside(&merged, &coalesce(&b));
        for point in 0..64 {
            let in_a = a.iter().any(|r| r.contains(&point));
            let in_b = b.iter().any(|r| r.contains(&point));
            assert_eq!(merged.iter().filter(|r| r.contains(&point)).count(), usize::from(in_a));
            assert_eq!(uncovered.iter().filter(|r| r.contains(&point)).count(), usize::from(in_a && !in_b));
        }
    }
}
''')
PY
cat > "$scratch/harness.rs" <<'RS'
#![allow(dead_code)]
use std::sync::{Mutex, MutexGuard};
fn lock<T>(v: &Mutex<T>) -> MutexGuard<'_, T> {
    v.lock().unwrap_or_else(|e| e.into_inner())
}
struct Texture;
#[path = "device/placement/descriptors.rs"]
mod descriptors;
RS
rustc --edition=2024 --test -O "$scratch/harness.rs" -o "$scratch/test"
"$scratch/test"
