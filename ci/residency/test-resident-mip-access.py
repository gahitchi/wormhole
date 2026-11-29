#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Extract and execute the exact production mip-span helper on the host."""
import argparse
from pathlib import Path
import subprocess
import tempfile

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("engine", type=Path)
a = p.parse_args()
s = (a.engine / "runtime/d3d12/src/device/placement/guest_read.rs").read_text()
start = "fn mip_source_span("
end = "/// A check that has not yet found every mip as it was uploaded."
assert s.count(start) == s.count(end) == 1
helper = s[s.index(start):s.index(end)]
assert "mip_source_span(self.mips.iter().skip(held)" in s
tests = r'''
#[test]
fn empty_and_small_first() {
    assert_eq!(mip_source_span(std::iter::empty()), None);
    let ranges = [65536..262144, 16384..65536, 0..16384];
    assert_eq!(mip_source_span(ranges.iter().cloned()), Some(0..262144));
    assert_eq!(mip_source_span(ranges.iter().skip(1).cloned()), Some(0..65536));
    assert_eq!(mip_source_span(ranges.iter().skip(2).cloned()), Some(0..16384));
    assert_eq!(mip_source_span(ranges.iter().skip(3).cloned()), None);
}
#[test]
fn differential_all_suffixes() {
    let mut state = 0x459be57a93d11aefu64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        state >> 32
    };
    for _ in 0..4096 {
        let n = (next() % 20) as usize;
        let ranges: Vec<_> = (0..n).map(|_| {
            let start = next() * 64;
            start..start + next() * 64 + 1
        }).collect();
        for held in 0..=n {
            let suffix = &ranges[held..];
            let expected = suffix.iter().map(|r| r.start).min()
                .zip(suffix.iter().map(|r| r.end).max()).map(|(a,b)| a..b);
            assert_eq!(mip_source_span(suffix.iter().cloned()), expected);
        }
    }
}
#[test]
fn modeled_access_scope_35000_textures() {
    // Deliberately synthetic small-first chain; not a title capture.
    let mips = [65536..262144, 16384..65536, 0..16384];
    let mut full_bytes = 0u64;
    let mut selected_bytes = 0u64;
    for id in 0..35000 {
        let first = id % 3;
        let full = mip_source_span(mips.iter().cloned()).unwrap();
        let held = mip_source_span(mips.iter().skip(first).cloned()).unwrap();
        full_bytes += full.end.next_multiple_of(65536) - (full.start & !65535);
        selected_bytes += held.end.next_multiple_of(65536) - (held.start & !65535);
    }
    assert!(selected_bytes < full_bytes);
    println!("MIP_ACCESS_MODEL textures=35000 full_requested_bytes={full_bytes} held_requested_bytes={selected_bytes}");
}
'''
with tempfile.TemporaryDirectory(prefix="wormhole-mip-access-") as tmp:
    path = Path(tmp) / "span.rs"
    path.write_text(helper + tests)
    exe = path.with_suffix("")
    subprocess.run(["rustc", "--edition=2024", "-O", "--test", str(path), "-o", str(exe)], check=True)
    subprocess.run([str(exe), "--nocapture", "--test-threads=1"], check=True)
