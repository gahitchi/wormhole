#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
candidate="${1:?pass candidate output directory}"
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
cp "$candidate/after/runtime/d3d12/src/big_stack.rs" "$scratch/"
mkdir "$scratch/tests"
cp "$candidate/after/runtime/d3d12/src/tests/big_stack.rs" "$scratch/tests/"
cp "$root/integration/tuxbox/scheduler_harness.rs" "$scratch/harness.rs"
rustc --edition=2021 --crate-name wormhole_budget --crate-type=rlib \
    "$root/crates/wormhole-budget/src/lib.rs" -o "$scratch/libwormhole_budget.rlib"
rustc --edition=2024 --test "$scratch/harness.rs" \
    --extern wormhole_budget="$scratch/libwormhole_budget.rlib" -o "$scratch/test"
env -u WORMHOLE_PIPELINE_SLOTS "$scratch/test" --test-threads=1
WORMHOLE_PIPELINE_SLOTS=1 "$scratch/test" \
    --exact big_stack::tests::bounded_deadline_mode_never_detaches_or_queues --test-threads=1
