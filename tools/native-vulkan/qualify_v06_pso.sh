#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Focused strict hardware PSO qualification, no title or dependency installation.
set -euo pipefail
if [[ $# != 3 ]]; then
    echo "usage: $0 PINNED_COMMIT STRICT_V05E1_COMPILER_RECEIPT_DIR NEW_OUTPUT_DIRECTORY" >&2; exit 2
fi
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
rev="$(git rev-parse HEAD)"
[[ "$rev" == "$1" ]] || { echo "unexpected revision: $rev" >&2; exit 2; }
git diff --quiet && git diff --cached --quiet || { echo "dirty tracked worktree" >&2; exit 2; }
compiler="$(realpath "$2")"
out="$(realpath -m "$3")"
mkdir "$out"
export WORMHOLE_REQUIRE_DEVICE_ID="${WORMHOLE_REQUIRE_DEVICE_ID:-10de:28e1}"
unset WORMHOLE_REQUIRE_CPU
export WORMHOLE_NATIVE_GRAPHICS=1
export VK_LAYER_ENABLES=VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT
export WORMHOLE_BUFFER_PLACEMENT=staged
export WINEPREFIX="$out/wine-prefix" WINEDEBUG=-all WINEARCH=win64
wine_bin="${WORMHOLE_WINE:-wine}"
for cmd in cargo x86_64-w64-mingw32-gcc x86_64-w64-mingw32-objdump python3 spirv-val "$wine_bin"; do command -v "$cmd" >/dev/null; done
python3 tools/native-vulkan/prepare_pso_library.py --compiler "$compiler" --out "$out/pe"
export CARGO_TARGET_DIR="$out/target"
cargo +1.85.1 build --locked --manifest-path crates/wormhole-vulkan/Cargo.toml 2>&1 | tee "$out/build.log"
cd "$root/crates/wormhole-vulkan"
x86_64-w64-mingw32-gcc -std=c11 -Wall -Wextra -Werror -Wno-misleading-indentation -shared fixtures/xbox-native-provider.c fixtures/rpc-client.c fixtures/xmem-backing.c -lws2_32 -luuid -o "$out/pe/d3d12_xs_native.dll"
x86_64-w64-mingw32-gcc -std=c11 -Wall -Wextra -Werror fixtures/xbox-pso-guest.c -luuid -o "$out/pe/xbox-pso-guest.exe"
x86_64-w64-mingw32-objdump -p "$out/pe/d3d12_xs_native.dll" > "$out/pe-imports.log"
! grep -Ei 'DLL Name: (d3d12|dxgi)\.dll' "$out/pe-imports.log"
"$wine_bin" wineboot.exe --init
python3 "$root/tools/native-vulkan/test_pe_rpc.py" --host "$out/target/debug/native-host" --guest "$out/pe/xbox-pso-guest.exe" --shaders "$out/pe" --out "$out/pso" --wine "$wine_bin" --require-device "$WORMHOLE_REQUIRE_DEVICE_ID" --marker "V06I XBOX PSO PASS draws=2 pixels=64 unknown_shader_rejected=1" --host-marker "V06I PIPELINE_CREATE"
test "$(grep -c 'V06I PIPELINE_CREATE' "$out/pso/host.log")" -eq 1
test "$(grep -c 'V06I PIPELINE_REUSE' "$out/pso/host.log")" -eq 1
grep -Fxq 'V06I XBOX PSO REUSE PASS distinct_handles=1 original_released=1' "$out/pso/guest.log"
python3 - "$out" "$rev" "$WORMHOLE_REQUIRE_DEVICE_ID" <<'PY'
import hashlib,json,pathlib,sys
out=pathlib.Path(sys.argv[1])
files=[out/"target/debug/native-host",out/"pe/d3d12_xs_native.dll",out/"pe/xbox-pso-guest.exe",out/"pe/receipt.json",out/"pso/host.log",out/"pso/guest.log",out/"pe-imports.log"]
receipt={"passed":True,"scope":"bounded synthetic Xbox PSO through Wine to strict hardware Vulkan","revision":sys.argv[2],"device":sys.argv[3],"title_execution_authorized":False,"title_execution_verified":False,"sha256":{str(p.relative_to(out)):hashlib.sha256(p.read_bytes()).hexdigest() for p in files}}
(out/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
print(json.dumps(receipt,indent=2))
PY
# Preserve all logs and prepared PE inputs; remove only this run's build/prefix.
rm -rf -- "$out/target" "$out/wine-prefix"
