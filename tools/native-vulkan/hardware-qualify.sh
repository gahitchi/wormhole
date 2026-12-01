#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Run from a checked-out Wormhole Native branch. No game inputs or sudo.
set -Eeuo pipefail
ROOT="$(git -C "$(dirname "${BASH_SOURCE[0]}")" rev-parse --show-toplevel)"
DEVICE="${WORMHOLE_HARDWARE_ID:-10de:28e1}"
if (( $# > 1 )); then echo 'Usage: hardware-qualify.sh [NEW_RECEIPT_DIR]' >&2; exit 2; fi
if (( $# == 1 )); then
  OUT="$(realpath -m "$1")"
  case "$OUT/" in "$ROOT/"*) echo 'Use a receipt path outside the repository' >&2; exit 2;; esac
  mkdir -- "$OUT" # Existing paths are rejected; never reuse an old build directory.
else
  OUT="$(mktemp -d "$HOME/wormhole-native-hw.XXXXXXXX")"
fi
OUT="$(realpath "$OUT")"
case "$OUT/" in "$ROOT/"*) echo 'Use a receipt path outside the repository' >&2; exit 2;; esac
exec > >(tee "$OUT/qualification.log") 2>&1
trap 'rc=$?; echo "qualification_exit=$rc receipts=$OUT"; exit "$rc"' EXIT
echo "receipts=$OUT"
echo "revision=$(git -C "$ROOT" rev-parse HEAD)"
git -C "$ROOT" status --porcelain --untracked-files=no
test -z "$(git -C "$ROOT" status --porcelain --untracked-files=no)" || { echo 'Tracked source is dirty'; exit 2; }
uname -srmo
df -h "$OUT"
for tool in cargo rustup vulkaninfo spirv-val glslangValidator cc python3 sha256sum timeout; do
  command -v "$tool" >/dev/null || { echo "missing prerequisite: $tool"; exit 2; }
done
nvidia-smi --query-gpu=name,pci.device_id,driver_version,memory.total,memory.free --format=csv || true
# Ignore inherited software ICD and selection overrides, but preserve normal driver config.
unset WORMHOLE_REQUIRE_CPU VK_DRIVER_FILES VK_ICD_FILENAMES
export WORMHOLE_REQUIRE_DEVICE_ID="$DEVICE"
export VK_LAYER_ENABLES=VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT
# On hybrid laptops these affect NVIDIA's implicit device-selection layer; the
# explicit vendor/device filter in the engine still rejects all other adapters.
export __NV_PRIME_RENDER_OFFLOAD=1
export __VK_LAYER_NV_optimus=NVIDIA_only
timeout 60s vulkaninfo --summary > "$OUT/vulkan-summary.txt" 2>&1
cat "$OUT/vulkan-summary.txt"
# Full driver capabilities are useful to later V02/V03 work, not a pass gate.
timeout 90s vulkaninfo > "$OUT/vulkan-capabilities.txt" 2>&1 || echo 'full vulkaninfo unavailable'
cd "$ROOT/crates/wormhole-vulkan"
# Use the installed default toolchain unless explicitly overridden; report it.
TOOLCHAIN="${WORMHOLE_RUST_TOOLCHAIN:-$(rustup show active-toolchain | awk '{print $1}')}"
rustc "+$TOOLCHAIN" --version
export CARGO_TARGET_DIR="$(mktemp -d "$OUT/target.XXXXXXXX")"
cargo "+$TOOLCHAIN" build --locked
BIN="$CARGO_TARGET_DIR/debug/wormhole-vulkan"
mkdir "$OUT/shaders"
"$BIN" --emit-spirv "$OUT/shaders"
for name in add5 sub1; do spirv-val --target-env vulkan1.3 "$OUT/shaders/$name.spv"; done
glslangValidator -V --target-env vulkan1.3 fixtures/fullscreen.vert -o "$OUT/shaders/fullscreen.vert.spv"
glslangValidator -V --target-env vulkan1.3 fixtures/solid.frag -o "$OUT/shaders/solid.frag.spv"
cc -std=c11 -Wall -Wextra -Werror fixtures/guest.c -o "$OUT/guest"
"$OUT/guest" "$OUT/guest.wh"
"$BIN" --write-fixture "$OUT/rust.wh"
cmp "$OUT/guest.wh" "$OUT/rust.wh"
sha256sum "$BIN" "$OUT/guest.wh" "$OUT"/shaders/*.spv
python3 "$ROOT/tools/native-vulkan/run.py" synthetic --binary "$BIN" --shader-dir "$OUT/shaders" --wire "$OUT/guest.wh" --repeat 3 --out "$OUT/native-receipts"
python3 - "$OUT" "$DEVICE" <<'PY'
import json, pathlib, re, sys
out=pathlib.Path(sys.argv[1]); expected=sys.argv[2].lower()
r=json.loads((out/"native-receipts/receipt.json").read_text())
assert r["status"]=="passed" and r["scope"]=="synthetic" and len(r["samples"])==3
for n,s in enumerate(r["samples"]):
    log=(out/f"native-receipts/synthetic-{n:03}.log").read_text()
    m=re.findall(r"^selected_identity vendor=([0-9a-f]{4}) device=([0-9a-f]{4}) type=(\w+)",log,re.M)
    assert len(m)==1 and ":".join(m[0][:2])==expected and m[0][2]!="CPU",m
    assert (s["commands"],s["readback_bytes"],s["logical_bytes"],s["pipeline_builds"])==(6,768,768,3)
    assert s["physical_allocation_bytes"]>=768
print(json.dumps(r,indent=2))
PY
echo "HARDWARE FOUNDATION PASS device=$DEVICE scope=synthetic"
# Build products are reproducible, receipts are small. Delete only the target
# directory created by this invocation, and only after success.
rm -rf -- "$CARGO_TARGET_DIR"
echo "Return qualification.log and native-receipts/receipt.json plus native-receipts/synthetic-000.log"
