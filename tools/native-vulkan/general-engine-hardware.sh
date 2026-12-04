#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Synthetic hardware acceptance only; never launches or modifies a retail title.
set -euo pipefail
if [[ $# -lt 1 || $# -gt 2 || ! $1 =~ ^[[:xdigit:]]{4}:[[:xdigit:]]{4}$ ]]; then
    echo "usage: bash $0 VENDOR:DEVICE [new-output-directory]" >&2
    exit 2
fi
device="${1,,}"
repo="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
revision="$(git -C "$repo" rev-parse HEAD)"
if [[ -n "$(git -C "$repo" status --porcelain --untracked-files=no)" ]]; then
    echo "tracked working tree is dirty; use a clean checkout" >&2
    exit 2
fi
for tool in git rustup cargo python3 glslangValidator spirv-val vulkaninfo sha256sum x86_64-w64-mingw32-gcc; do
    command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 2; }
done
if [[ $# == 2 ]]; then
    mkdir -- "$2"
    out="$(realpath "$2")"
else
    out="$(mktemp -d "$HOME/wormhole-general-hardware.XXXXXXXX")"
fi
echo "OUTPUT=$out"
exec > >(tee "$out/qualification.log") 2>&1
trap 'rc=$?; printf "QUALIFICATION_EXIT=%s\n" "$rc"; exit "$rc"' EXIT
# Deliberately clear experimental launch-only controls and forced software ICD.
while IFS= read -r name; do unset "$name"; done < <(compgen -v | grep '^WORMHOLE_' || true)
unset VK_DRIVER_FILES VK_ICD_FILENAMES
export WORMHOLE_REQUIRE_DEVICE_ID="$device"
printf 'REVISION=%s\nDEVICE=%s\n' "$revision" "$device" | tee "$out/identity.txt"
uname -a
rustup run 1.85.1 rustc --version
vulkaninfo --summary > "$out/vulkaninfo.txt" 2>&1
cd "$repo"
export CARGO_TARGET_DIR="$out/target"
cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib
cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib retail_microtile_transfer_vulkan -- --ignored --nocapture | tee "$out/microtile.log"
grep -Fx "V07 MICROTILE_TRANSFER_CONTROL PASS width=1280 height=720 bytes=3686400" "$out/microtile.log"
cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib retail_packed_hdr_transfer_vulkan -- --ignored --nocapture | tee "$out/packed-hdr.log"
grep -Fx "V07 PACKED_HDR_TRANSFER_CONTROL PASS format=67 encoding=132 pixels=6" "$out/packed-hdr.log"
grep -Fx "V07 PACKED_HDR_MICROTILE_TRANSFER PASS width=1280 height=720 bytes=3686400" "$out/packed-hdr.log"
WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=128 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib retail_packed_5551_vulkan -- --ignored --nocapture | tee "$out/packed-5551.log"
grep -Fx "V07 PACKED_5551_PLACEMENT PASS overlap_rejected=1 reuse=1 stale_view_rejected=1" "$out/packed-5551.log"
grep -Fx "V07 PACKED_5551_CONTROL PASS width=2560 height=1440 pixels=7372800 encoding=134" "$out/packed-5551.log"
cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib generic_mip_plane_vulkan -- --ignored --nocapture | tee "$out/mip-plane.log"
grep -E '^G03 MIP_PLANE_CONTROL PASS cases=19 subresources=228 pixels=[0-9]+$' "$out/mip-plane.log"
WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=128 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib generic_projected_mip_vulkan -- --ignored --nocapture | tee "$out/projected-mip.log"
grep -E '^G05 PROJECTED_MIP_CONTROL PASS cases=3 subresources=30 pixels=[0-9]+$' "$out/projected-mip.log"
cargo +1.85.1 build --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --bin native-host --bin wormhole-vulkan
mkdir "$out/guest"
x86_64-w64-mingw32-gcc -Wl,--no-insert-timestamp -std=c11 -O2 -Wall -Wextra -Werror -Wno-misleading-indentation -shared -static-libgcc guest/xbox-native-provider.c guest/rpc-client.c guest/xmem-backing.c crates/wormhole-vulkan/fixtures/xbox-native-provider.def -lws2_32 -luuid -o "$out/guest/d3d12_xs.dll"
sha256sum "$CARGO_TARGET_DIR/release/native-host" "$CARGO_TARGET_DIR/release/wormhole-vulkan" "$out/guest/d3d12_xs.dll" > "$out/binaries.sha256"
cc -std=c11 -O2 -Wall -Wextra -Werror tools/native-vulkan/native-input-wire-test.c -o "$out/guest/input-wire"
"$out/guest/input-wire" "$out/guest/named-input.bin" | tee "$out/input-wire.log"
sparse_args=()
if [[ ${WH_QUALIFY_SPARSE_INPUT:-0} == 1 ]]; then sparse_args+=(--sparse-input); fi
python3 tools/native-vulkan/general_raster_control.py --out "$out/render" --host "$CARGO_TARGET_DIR/release/wormhole-vulkan" --guest-input-layout "$out/guest/named-input.bin" "${sparse_args[@]}"
python3 - "$out/render" "$device" <<'PY'
import json, os, pathlib, re, sys
root, device = pathlib.Path(sys.argv[1]), sys.argv[2]
r = json.loads((root / "receipt.json").read_text())
assert r["scope"] == "synthetic_vulkan_raster_matrix"
assert [(c["space"], c["register"]) for c in r["coordinates"]] == [(3,0),(1,7),(0,19)]
expected = dict(draws=21,pixels=1344,negatives=2,access_negatives=2,shared_srv_draws=3,
                mixed_draws=3,mixed_pixels=192,mixed_missing_rejections=3,
                additional_control_draws=21,additional_control_pixels=1344,
                wire_draws=3,wire_pixels=192,wire_negatives=18,
                ordered_draws=3,ordered_pixels=192,ordered_split_rejections=3,
                input_runtime_draws=2,input_runtime_pixels=64,input_runtime_negatives=5,
                input_rpc_draws=1,input_rpc_pixels=64,input_rpc_negatives=3,
                named_input_draws=1,named_input_pixels=64,named_input_negatives=3,
                input_specializations=2,input_specialization_pixels=64,input_specialization_negatives=5,
                placed_input_draws=1,placed_input_pixels=64,placed_input_negatives=5,
                depth_stencil_draws=4,depth_stencil_pixel_checks=5,depth_stencil_negatives=8,
                mrt_draws=1,mrt_targets=2,mrt_pixels=128,mrt_negatives=5,
                dynamic_draws=2,dynamic_pixels=128,dynamic_negatives=4,
                graphics_table_draws=2,graphics_table_pixels=128,graphics_table_negatives=7,
                dynamic_sampler_draws=3,dynamic_sampler_pixels=192,dynamic_sampler_negatives=4,
                raster_msaa_draws=4,raster_msaa_pixels=256,raster_msaa_negatives=5,
                validation_errors=0)
for k, v in expected.items():
    assert r[k] == v, (k, r[k], v)
sparse = int(os.environ.get("WH_QUALIFY_SPARSE_INPUT","0") == "1")
assert (r["sparse_input_draws"],r["sparse_input_pixels"],r["sparse_input_negatives"]) == (sparse,64*sparse,3*sparse)
logs = list(root.glob("s*-t*/*render.log"))
assert len(logs) == 9, logs
vendor, product = device.split(":")
for log in logs:
    data = log.read_text()
    matches = re.findall(r"selected_identity vendor=([0-9a-f]{4}) device=([0-9a-f]{4}) type=(\S+)", data)
    assert len(matches) == 1, (log, matches)
    assert matches[0][:2] == (vendor, product) and matches[0][2] != "CPU", (log, matches)
print("V07 GENERAL_ENGINE_HARDWARE PASS device=" + device + " draws=48 pixels=3072 validation_errors=0")
PY
echo "Receipt: $out/render/receipt.json"
echo "Input resource controls: placed=required sparse=${WH_QUALIFY_SPARSE_INPUT:-0}"
echo "Hardware synthetic qualification only: retail shader translation, Wine guest execution and title launch are separate gates."
