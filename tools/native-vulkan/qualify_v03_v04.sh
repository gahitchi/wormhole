#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Focused remaining V03 + complete first V04 hardware gate, one build.
set -euo pipefail
if [[ $# -lt 1 || $# -gt 2 ]]; then
    echo "usage: $0 PINNED_LEONIDA_GIT_REPO [NEW_OUTPUT_DIRECTORY]" >&2; exit 2
fi
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SOURCE="$(realpath "$1")"
for tool in git cargo python3 llvm-mc spirv-val spirv-dis spirv-as glslangValidator timeout; do
    command -v "$tool" >/dev/null || { echo "missing dependency: $tool" >&2; exit 2; }
done
if [[ $# == 2 ]]; then
    OUT="$(realpath -m "$2")"
    mkdir "$OUT"
else
    OUT="$(mktemp -d "$HOME/wormhole-v03-v04.XXXXXXXX")"
fi
case "$OUT/" in "$REPO/"*|"$SOURCE/"*) echo "output must be outside source trees" >&2; exit 2;; esac
echo "Receipts: $OUT"
exec > >(tee "$OUT/qualification.log") 2>&1
cd "$REPO"
git rev-parse HEAD
git diff --quiet && git diff --cached --quiet || { echo "tracked source modifications" >&2; exit 2; }
export CARGO_TARGET_DIR="$OUT/target"
export WORMHOLE_REQUIRE_DEVICE_ID="${WORMHOLE_HARDWARE_ID:-10de:28e1}"
export __NV_PRIME_RENDER_OFFLOAD=1 __VK_LAYER_NV_optimus=NVIDIA_only VK_LAYER_VALIDATE_SYNC=1
unset WORMHOLE_REQUIRE_CPU VK_DRIVER_FILES VK_ICD_FILENAMES
unset VK_LAYER_ENABLES WORMHOLE_HEAP_CAP_BYTES WORMHOLE_BUFFER_PLACEMENT
echo "=== V03D SAMPLER COMPILER ==="
python3 tools/native-vulkan/qualify_leonida_sampler.py --source "$SOURCE" --out "$OUT/sampler-compiler"
echo "=== V03E BINARY COMPILER ==="
python3 tools/native-vulkan/qualify_leonida_compiler.py --source "$SOURCE" --out "$OUT/binary-compiler" --binary
echo "=== BUILD NATIVE RUNTIME ==="
cargo build --locked --manifest-path crates/wormhole-vulkan/Cargo.toml
BIN="$CARGO_TARGET_DIR/debug/wormhole-vulkan"
echo "=== V03D SAMPLER EXECUTION ==="
python3 tools/native-vulkan/test_translated_sampler.py --binary "$BIN" --compiler "$OUT/sampler-compiler" --out "$OUT/sampler-test"
echo "=== V03E BINARY-ORIGIN SPLIT ABI ==="
python3 tools/native-vulkan/test_translated_gpu.py --binary "$BIN" --compiler "$OUT/binary-compiler" --out "$OUT/binary-tail-test" --tail-only
echo "=== V04 MIXED COMMAND REPLAY ==="
SHADERS="$OUT/shaders"
"$BIN" --emit-spirv "$SHADERS"
for f in fullscreen.vert solid.frag address-add.comp indexed.vert; do
    glslangValidator -V --target-env vulkan1.3 "crates/wormhole-vulkan/fixtures/$f" -o "$SHADERS/$f.spv"
    spirv-val --target-env vulkan1.3 "$SHADERS/$f.spv"
done
cp "$OUT/binary-compiler/full/cs_wave32.spv" "$OUT/binary-compiler/full/cs_wave64.spv" "$SHADERS/"
python3 tools/native-vulkan/test_command_gpu.py --binary "$BIN" --shader-dir "$SHADERS" --compiler "$OUT/binary-compiler" --out "$OUT/command-test" --mode device
echo "=== V04 GROUPED LISTS / V05 RASTER ==="
python3 tools/native-vulkan/test_raster_gpu.py --binary "$BIN" --shader-dir "$SHADERS" --out "$OUT/raster-test" --mode device
sha256sum "$BIN" > "$OUT/binary.sha256"
rm -rf -- "$OUT/target"
echo "V03 V04 HARDWARE PASS sampler=1 binary_tail=2 translated_replay=2 batches=2"
echo "V05 INITIAL HARDWARE PASS indexed=1 indirect=2 depth=1 blend=1 scissor=1"
echo "Receipts: $OUT"
