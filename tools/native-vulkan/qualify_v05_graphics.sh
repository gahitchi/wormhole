#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Focused remaining V05 gates. No repeats of V05A-D3 or title launch.
set -euo pipefail
if [[ $# != 2 ]]; then
    echo "usage: $0 PINNED_LEONIDA_GIT_REPO PREVIOUS_QUALIFIED_SHADER_DIR" >&2
    exit 2
fi
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SOURCE="$(realpath "$1")"
SHADERS="$(realpath "$2")"
for tool in git cargo python3 llvm-mc spirv-val spirv-dis spirv-as glslangValidator; do
    command -v "$tool" >/dev/null || { echo "missing dependency: $tool" >&2; exit 2; }
done
for module in fullscreen.vert.spv solid.frag.spv; do
    test -s "$SHADERS/$module" || { echo "missing qualified shader: $module" >&2; exit 2; }
done
cd "$REPO"
git diff --quiet && git diff --cached --quiet || { echo "tracked source modifications" >&2; exit 2; }
OUT="$(mktemp -d "$HOME/wormhole-v05-graphics.XXXXXXXX")"
echo "Receipts: $OUT"
exec > >(tee "$OUT/qualification.log") 2>&1
git rev-parse HEAD | tee "$OUT/revision.txt"
export CARGO_TARGET_DIR="$OUT/target"
export WORMHOLE_REQUIRE_DEVICE_ID="${WORMHOLE_HARDWARE_ID:-10de:28e1}"
export __NV_PRIME_RENDER_OFFLOAD=1 __VK_LAYER_NV_optimus=NVIDIA_only VK_LAYER_VALIDATE_SYNC=1
unset WORMHOLE_REQUIRE_CPU VK_DRIVER_FILES VK_ICD_FILENAMES
unset VK_LAYER_ENABLES WORMHOLE_HEAP_CAP_BYTES WORMHOLE_BUFFER_PLACEMENT
echo "=== V05E1 STRICT GRAPHICS COMPILER ==="
python3 tools/native-vulkan/qualify_leonida_graphics.py --source "$SOURCE" --out "$OUT/compiler"
echo "=== V05E2 LINKED GRAPHICS COMPILER ==="
python3 tools/native-vulkan/qualify_leonida_graphics.py --source "$SOURCE" --out "$OUT/compiler-linked" --linked
echo "=== V05E3 SMOOTH GRAPHICS COMPILER ==="
python3 tools/native-vulkan/qualify_leonida_graphics.py --source "$SOURCE" --out "$OUT/compiler-smooth" --smooth
echo "=== V05E4 VERTEX FETCH COMPILER ==="
python3 tools/native-vulkan/qualify_leonida_graphics.py --source "$SOURCE" --out "$OUT/compiler-fetch" --fetch
echo "=== V05E5 BINDLESS GRAPHICS COMPILER ==="
python3 tools/native-vulkan/qualify_leonida_bindless_graphics.py --source "$SOURCE" --out "$OUT/compiler-bindless"
echo "=== V05E6 MESH GRAPHICS COMPILER ==="
python3 tools/native-vulkan/qualify_leonida_mesh.py --source "$SOURCE" --out "$OUT/compiler-mesh"
echo "=== BUILD NATIVE RUNTIME ==="
cargo build --locked --manifest-path crates/wormhole-vulkan/Cargo.toml
BIN="$CARGO_TARGET_DIR/debug/wormhole-vulkan"
sha256sum "$BIN" "$SHADERS/fullscreen.vert.spv" "$SHADERS/solid.frag.spv" > "$OUT/binary-and-shaders.sha256"
failures=0
run_gate(){
    local name="$1"; shift
    if "$@"; then printf "%s\tPASS\n" "$name" | tee -a "$OUT/gates.tsv";
    else local rc=$?; printf "%s\tFAIL\t%s\n" "$name" "$rc" | tee -a "$OUT/gates.tsv"; failures=$((failures+1)); fi
}
echo "=== V05D4 CONFIGURED GRAPHICS STATE ==="
run_gate D4 python3 tools/native-vulkan/test_graphics_state_gpu.py --binary "$BIN" --shader-dir "$SHADERS" --out "$OUT/state-test" --mode device
echo "=== V05D5 PERSISTENT DEPTH ==="
mkdir "$OUT/depth-shaders"
cp "$SHADERS/solid.frag.spv" "$OUT/depth-shaders/"
glslangValidator -V --target-env vulkan1.3 crates/wormhole-vulkan/fixtures/depth.vert -o "$OUT/depth-shaders/depth.vert.spv"
spirv-val --target-env vulkan1.3 "$OUT/depth-shaders/depth.vert.spv"
run_gate D5 python3 tools/native-vulkan/test_depth_state_gpu.py --binary "$BIN" --shader-dir "$OUT/depth-shaders" --out "$OUT/depth-state-test" --mode device
echo "=== V05D6 MULTISAMPLE STENCIL ==="
mkdir "$OUT/msaa-shaders"
cp "$SHADERS/fullscreen.vert.spv" "$SHADERS/solid.frag.spv" "$OUT/msaa-shaders/"
glslangValidator -V --target-env vulkan1.3 crates/wormhole-vulkan/fixtures/stencil_clip.frag -o "$OUT/msaa-shaders/stencil_clip.frag.spv"
spirv-val --target-env vulkan1.3 "$OUT/msaa-shaders/stencil_clip.frag.spv"
run_gate D6 python3 tools/native-vulkan/test_msaa_stencil_gpu.py --binary "$BIN" --shader-dir "$OUT/msaa-shaders" --out "$OUT/msaa-stencil-test" --mode device
echo "=== V05E1 TRANSLATED GRAPHICS ==="
run_gate E1 python3 tools/native-vulkan/test_translated_graphics.py --binary "$BIN" --compiler "$OUT/compiler" --out "$OUT/translated-test" --mode device
echo "=== V05E2 LINKED GRAPHICS ==="
run_gate E2 python3 tools/native-vulkan/test_translated_graphics.py --binary "$BIN" --compiler "$OUT/compiler-linked" --out "$OUT/linked-test" --mode device --linked --unlinked-compiler "$OUT/compiler"
echo "=== V05E3 SMOOTH GRAPHICS ==="
run_gate E3 python3 tools/native-vulkan/test_translated_graphics.py --binary "$BIN" --compiler "$OUT/compiler-smooth" --out "$OUT/smooth-test" --mode device --smooth --unlinked-compiler "$OUT/compiler"
echo "=== V05E4 VERTEX FETCH ==="
run_gate E4 python3 tools/native-vulkan/test_vertex_fetch.py --binary "$BIN" --compiler "$OUT/compiler-fetch" --out "$OUT/fetch-test" --mode device
echo "=== V05E5 BINDLESS GRAPHICS ==="
run_gate E5 python3 tools/native-vulkan/test_bindless_graphics.py --binary "$BIN" --compiler "$OUT/compiler-bindless" --out "$OUT/bindless-test" --mode device
echo "=== V05E6 MESH GRAPHICS ==="
run_gate E6 python3 tools/native-vulkan/test_mesh_graphics.py --binary "$BIN" --compiler "$OUT/compiler-mesh" --out "$OUT/mesh-test" --mode device
if (( failures != 0 )); then
    echo "V05 GRAPHICS HARDWARE INCOMPLETE failures=$failures; see $OUT/gates.tsv"
    echo "Receipts: $OUT"
    exit 1
fi
rm -rf -- "$OUT/target"
echo "V05 GRAPHICS HARDWARE PASS configured_state=1 persistent_depth=1 msaa_stencil=1 binary_graphics=1 flat_link=1 smooth_link=1 vertex_fetch=1 bindless_graphics=1 mesh_graphics=1"
echo "Receipts: $OUT"
