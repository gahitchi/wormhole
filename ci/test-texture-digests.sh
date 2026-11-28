#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
set -euo pipefail
candidate="${1:?pass candidate output}"
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
cp "$candidate/after/runtime/d3d12/src/device/placement/digest.rs" "$scratch/digest.rs"
cp "$candidate/after/runtime/d3d12/src/tests/device/placement/contents.rs" "$scratch/tests.rs"
cat > "$scratch/harness.rs" <<'RS'
mod digest;
use digest::Digest;
#[cfg(test)]
mod tests;
#[test]
fn baseline_none_is_not_an_all_zero_mip() {
    let zero = Digest::of(&[0; 4096]);
    let baseline: Option<Digest> = None;
    assert_ne!(baseline, Some(zero));
    assert_eq!(Some(zero), Some(Digest::of(&[0; 4096])));
    assert!(std::mem::size_of::<Option<Digest>>() <= 64);
}
RS
rustc --edition=2021 --test -O "$scratch/harness.rs" -o "$scratch/test"
"$scratch/test"
