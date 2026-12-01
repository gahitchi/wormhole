#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Focused V06 hardware qualification. No title inputs or package installation.
set -euo pipefail
if [[ $# != 2 ]]; then
    echo "usage: $0 PINNED_COMMIT NEW_OUTPUT_DIRECTORY" >&2; exit 2
fi
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
rev="$(git rev-parse HEAD)"
[[ "$rev" == "$1" ]] || { echo "unexpected revision: $rev" >&2; exit 2; }
git diff --quiet && git diff --cached --quiet || { echo "dirty tracked worktree" >&2; exit 2; }
out="$(realpath -m "$2")"
mkdir "$out"
export WORMHOLE_REQUIRE_DEVICE_ID="${WORMHOLE_REQUIRE_DEVICE_ID:-10de:28e1}"
unset WORMHOLE_REQUIRE_CPU
export VK_LAYER_ENABLES=VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT
export WORMHOLE_BUFFER_PLACEMENT=staged
export WINEPREFIX="$out/wine-prefix" WINEDEBUG=-all WINEARCH=win64
wine_bin="${WORMHOLE_WINE:-wine}"
for cmd in cargo cc x86_64-w64-mingw32-gcc x86_64-w64-mingw32-objdump glslangValidator python3 "$wine_bin"; do command -v "$cmd" >/dev/null; done
cd "$root/crates/wormhole-vulkan"
export CARGO_TARGET_DIR="$out/target"
mkdir "$out/shaders" "$out/pe"
cargo +1.85.1 build --locked 2>&1 | tee "$out/build.log"
glslangValidator -V --target-env vulkan1.3 fixtures/fullscreen.vert -o "$out/shaders/fullscreen.vert.spv"
glslangValidator -V --target-env vulkan1.3 fixtures/solid.frag -o "$out/shaders/solid.frag.spv"
cc -std=c11 -Wall -Wextra -Werror fixtures/native-provider-guest.c -L"$out/target/debug" -lwormhole_vulkan -o "$out/native-provider-guest"
LD_LIBRARY_PATH="$out/target/debug" "$out/native-provider-guest" "$out/shaders" 2>&1 | tee "$out/native.log"
grep -F 'V06A PROVIDER PASS' "$out/native.log"
grep -F 'V06B SESSION PASS' "$out/native.log"
grep -F 'V06C BUFFER PASS' "$out/native.log"
grep -F "selected_identity vendor=${WORMHOLE_REQUIRE_DEVICE_ID%:*} device=${WORMHOLE_REQUIRE_DEVICE_ID#*:}" "$out/native.log"
! grep -F 'Vulkan validation ERROR' "$out/native.log"
x86_64-w64-mingw32-gcc -std=c11 -Wall -Wextra -Werror fixtures/rpc-client.c fixtures/rpc-guest.c -lws2_32 -o "$out/pe/rpc-guest.exe"
x86_64-w64-mingw32-gcc -std=c11 -Wall -Wextra -Werror -Wno-misleading-indentation -shared fixtures/xbox-native-provider.c fixtures/rpc-client.c fixtures/xmem-backing.c -lws2_32 -luuid -o "$out/pe/d3d12_xs_native.dll"
x86_64-w64-mingw32-gcc -std=c11 -Wall -Wextra -Werror fixtures/xbox-native-guest.c -luuid -o "$out/pe/xbox-native-guest.exe"
x86_64-w64-mingw32-objdump -p "$out/pe/d3d12_xs_native.dll" > "$out/pe-imports.log"
! grep -Ei 'DLL Name: (d3d12|dxgi)\.dll' "$out/pe-imports.log"
python3 "$root/tools/native-vulkan/test_pe_rpc.py" --host "$out/target/debug/native-host" --guest "$out/pe/rpc-guest.exe" --shaders "$out/shaders" --out "$out/rpc" --wine "$wine_bin" --require-device "$WORMHOLE_REQUIRE_DEVICE_ID"
python3 "$root/tools/native-vulkan/test_pe_rpc.py" --host "$out/target/debug/native-host" --guest "$out/pe/xbox-native-guest.exe" --shaders "$out/shaders" --out "$out/xbox" --wine "$wine_bin" --require-device "$WORMHOLE_REQUIRE_DEVICE_ID" --marker "V06D XBOX ABI PASS factory=1 copy_bytes=64 fence64=1 rejected_copy=1" --host-marker "V06C COPY_BATCH count=2 submissions=1" --guest-marker "V06G XBOX RTV PASS pixels=6 persistent_submissions=2"
grep -F 'V06J NATIVE HEAP PASS' "$out/native.log"
grep -F 'V06J XBOX HEAP PASS' "$out/xbox/guest.log"
grep -F 'V06K XBOX COMMITTED PASS' "$out/xbox/guest.log"
grep -F 'V06J HEAP_CLOSE' "$out/xbox/host.log" | grep -F 'retained_views=2'
grep -F 'V06J HEAP_FREE' "$out/xbox/host.log"
python3 - "$out" "$rev" "$WORMHOLE_REQUIRE_DEVICE_ID" <<'PY'
import hashlib,json,pathlib,sys
out=pathlib.Path(sys.argv[1])
files=[out/"target/debug/native-host",out/"target/debug/libwormhole_vulkan.so",out/"pe/d3d12_xs_native.dll",out/"pe/xbox-native-guest.exe",out/"pe/rpc-guest.exe",out/"native.log",out/"rpc/host.log",out/"rpc/guest.log",out/"xbox/host.log",out/"xbox/guest.log"]
r={"passed":True,"scope":"bounded V06 native and Xbox PE transfer ABI; synthetic only","revision":sys.argv[2],"device":sys.argv[3],"title_execution_authorized":False,"title_execution_verified":False,"sha256":{str(p.relative_to(out)):hashlib.sha256(p.read_bytes()).hexdigest() for p in files}}
(out/"receipt.json").write_text(json.dumps(r,indent=2)+"\n")
print(json.dumps(r,indent=2))
PY
# Preserve receipts and PE binaries. Remove only this run's build/prefix to limit disk use.
rm -rf -- "$out/target" "$out/wine-prefix"
