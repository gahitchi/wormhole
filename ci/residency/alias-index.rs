// SPDX-License-Identifier: GPL-3.0-only
#![allow(dead_code)]
mod pending;
use std::hint::black_box;
use std::ops::Range;
use std::time::Instant;

#[derive(Clone, Debug)]
struct Image { id: usize, range: Range<u64> }

fn original(textures: &[Image], writes: &[Image]) -> bool {
    writes.iter().any(|w| textures.iter().any(|t|
        w.id != t.id && w.range.start < t.range.end && t.range.start < w.range.end))
}

fn actual(textures: &[Image], writes: &[Image]) -> bool {
    pending::any_write_alias(textures, writes, |t| t.id, |t| t.range.clone())
}

#[test]
fn differential_randomized_and_boundaries() {
    let mut state = 0x93d1_8b22_041f_a531u64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        state >> 32
    };
    for trial in 0..2048 {
        let n = (next() % 80) as usize;
        let textures: Vec<_> = (0..n).map(|id| {
            let start = (next() % 128) * 64;
            let len = (next() % 13) * 64;
            Image { id, range: start..start + len }
        }).collect();
        let writes: Vec<_> = textures.iter().filter(|_| next() % 3 != 0).cloned().collect();
        assert_eq!(actual(&textures, &writes), original(&textures, &writes), "trial {trial}");
    }
    for n in [0, 1, 8, 9, 64] {
        let textures: Vec<_> = (0..n).map(|id| Image {
            id, range: (u64::MAX - 4096 + id as u64 * 32)..(u64::MAX - 4096 + (id as u64 + 1) * 32)
        }).collect();
        assert!(!actual(&textures, &textures));
        if n > 1 {
            let mut overlap = textures.clone();
            overlap[1].range.start -= 1;
            assert!(actual(&overlap, &overlap));
        }
    }
}

#[test]
fn repeated_identity_is_not_an_alias() {
    let one = Image { id: 1, range: 0..128 };
    let writers = vec![one.clone(); 16];
    assert!(!actual(&[one.clone()], &writers));
    assert!(actual(&[Image { id: 2, range: 64..65 }], &writers));
    assert!(!actual(&[Image { id: 2, range: 128..129 }], &writers));
}

#[test]
fn world_scale_nonoverlapping_alias_scan_benchmark() {
    let textures: Vec<_> = (0..35_000).map(|id| Image {
        id, range: (id as u64 * 131072)..(id as u64 * 131072 + 65536),
    }).collect();
    let writes: Vec<_> = textures.iter().step_by(17).cloned().collect();
    assert!(!original(&textures, &writes));
    assert!(!actual(&textures, &writes));
    let mut baseline = Vec::new();
    let mut indexed = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        assert!(!black_box(original(black_box(&textures), black_box(&writes))));
        baseline.push(start.elapsed().as_nanos());
        let start = Instant::now();
        assert!(!black_box(actual(black_box(&textures), black_box(&writes))));
        indexed.push(start.elapsed().as_nanos());
    }
    baseline.sort_unstable();
    indexed.sort_unstable();
    println!("ALIAS_BENCH textures={} writers={} repetitions=5 baseline_ns={} indexed_ns={} baseline_samples={:?} indexed_samples={:?}",
        textures.len(), writes.len(), baseline[2], indexed[2], baseline, indexed);
    let mut aliased = textures.clone();
    aliased[1].range = textures[0].range.clone();
    assert!(actual(&aliased, &writes));
}
