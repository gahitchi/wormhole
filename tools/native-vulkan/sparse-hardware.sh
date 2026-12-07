#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# All sparse hardware qualification, one shared target directory; no title inputs.
set -euo pipefail
if [[ $# -lt 1 || $# -gt 2 || ! $1 =~ ^[[:xdigit:]]{4}:[[:xdigit:]]{4}$ ]]; then
    echo "usage: bash $0 VENDOR:DEVICE [new-output-directory]" >&2
    exit 2
fi
device="${1,,}"
repo="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
revision="$(git -C "$repo" rev-parse HEAD)"
[[ -z "$(git -C "$repo" status --porcelain --untracked-files=no)" ]] || { echo "tracked checkout is dirty" >&2; exit 2; }
for tool in git rustup cargo python3 glslangValidator spirv-val glslc vulkaninfo sha256sum; do
    command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 2; }
done
if [[ $# == 2 ]]; then
    mkdir -- "$2"; out="$(realpath "$2")"
else
    out="$(mktemp -d "$HOME/wormhole-sparse-hardware.XXXXXXXX")"
fi
echo "OUTPUT=$out"
exec > >(tee "$out/qualification.log") 2>&1
trap 'rc=$?; printf "QUALIFICATION_EXIT=%s\n" "$rc"; exit "$rc"' EXIT
while IFS= read -r name; do unset "$name"; done < <(compgen -v | grep '^WORMHOLE_' || true)
unset VK_DRIVER_FILES VK_ICD_FILENAMES
export WORMHOLE_REQUIRE_DEVICE_ID="$device"
export WORMHOLE_NATIVE_SPARSE_IMAGES=1 WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING=1
export WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=128
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$out/target}"
mkdir -p "$CARGO_TARGET_DIR"
export CARGO_TARGET_DIR="$(realpath "$CARGO_TARGET_DIR")"
cd "$repo"
printf 'REVISION=%s\nDEVICE=%s\n' "$revision" "$device" | tee "$out/identity.txt"
uname -a
rustup run 1.85.1 rustc --version
vulkaninfo --summary > "$out/vulkaninfo.txt" 2>&1
for name in sparse_sample sparse_descriptor; do
    glslangValidator -V --target-env vulkan1.1 -S comp "crates/wormhole-vulkan/tests/fixtures/$name.comp" -o "$out/$name.spv"
    spirv-val --target-env vulkan1.1 "$out/$name.spv"
done
export WORMHOLE_SPARSE_SAMPLE_SPV="$out/sparse_sample.spv"
export WORMHOLE_SPARSE_DESCRIPTOR_SPV="$out/sparse_descriptor.spv"
manifest=crates/wormhole-vulkan/Cargo.toml
cargo +1.85.1 test --manifest-path "$manifest" --locked --release --lib | tee "$out/unit.log"
run_case() {
    local profile="$1" test="$2"
    shift 2
    env "$@" cargo +1.85.1 test --manifest-path "$manifest" --locked --release --lib "$test" -- --ignored --nocapture | tee "$out/$profile-$test.log"
    grep -Eq '^test result: ok\. 1 passed; 0 failed;' "$out/$profile-$test.log"
    printf 'PASS %s %s\n' "$profile" "$test" | tee -a "$out/cases.txt"
}
for test in native_sparse_image_tiles_vulkan native_sparse_image_tails_vulkan native_sparse_tile_restore_vulkan native_sparse_tail_restore_vulkan native_sparse_pressure_vulkan native_sparse_read_set_vulkan native_sparse_sampled_view_vulkan; do
    run_case dedicated "$test"
done
run_case dedicated native_sparse_compute_descriptors_vulkan
run_case dedicated native_sparse_graphics_descriptors_vulkan WORMHOLE_NATIVE_GPU_ARENA_MIB=16
run_case dedicated native_sparse_explicit_heaps_vulkan
run_case dedicated native_sparse_explicit_tail_heaps_vulkan
run_case dedicated native_sparse_guest_texture_vulkan
run_case dedicated native_sparse_guest_image_copy_vulkan
run_case dedicated native_mixed_guest_image_copy_vulkan
for test in native_sparse_image_pools_vulkan native_sparse_binding_batches_vulkan native_sparse_async_bindings_vulkan native_sparse_transfer_batches_vulkan native_sparse_restore_batches_vulkan; do
    run_case pooled "$test" WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS=1
done
cargo +1.85.1 build --manifest-path "$manifest" --locked --release --bin native-host
python3 tools/native-vulkan/qualify_sparse_image_rpc.py --host "$CARGO_TARGET_DIR/release/native-host" --device "$device" | tee "$out/rpc.log"
grep -Fx 'CORE SPARSE_IMAGE_RPC PASS geometry=1 mapping=2 transfers=4 readback=1 stale=1 cleanup=1 explicit_heap=1 explicit_tail=1' "$out/rpc.log"
grep -Fx 'V07 RESERVED_TEXTURE_RPC PASS pitched=1 map=1 rollback=1 padding=1 cleanup=1' "$out/rpc.log"
grep -Fx 'V07 SPARSE_REGION_RPC PASS cross_tiles=1 offset=1 unchanged=1 padding=1 bounds=1' "$out/rpc.log"
grep -Fx 'V07 SPARSE_IMAGE_COPY_RPC PASS native=1 full=1 offset=1 hole_reject=1 undefined_reject=1 cleanup=1' "$out/rpc.log"
grep -Fx 'V07 MIXED_IMAGE_COPY_RPC PASS directions=2 partial=1 provenance=1 full=1 cleanup=1' "$out/rpc.log"
printf 'PASS pooled native_sparse_image_rpc\n' >> "$out/cases.txt"
(cd "$out" && sha256sum identity.txt cases.txt unit.log dedicated-*.log pooled-*.log rpc.log vulkaninfo.txt sparse_sample.spv sparse_descriptor.spv > SHA256SUMS)
echo "CORE SPARSE_HARDWARE_SUITE PASS cases=$(wc -l < "$out/cases.txt") revision=$revision device=$device"
