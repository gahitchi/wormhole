#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Focused remaining V06 synthetic hardware gates; no title inputs.
set -euo pipefail
if [[ $# != 3 ]]; then
    echo "usage: $0 PINNED_COMMIT STRICT_BINARY_COMPUTE_RECEIPT_DIR NEW_OUTPUT_DIRECTORY" >&2; exit 2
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
unset WORMHOLE_REQUIRE_CPU WORMHOLE_NATIVE_COMPUTE WORMHOLE_NATIVE_GRAPHICS WORMHOLE_NATIVE_ASYNC_COPY WORMHOLE_NATIVE_PRESENT
export VK_LAYER_ENABLES=VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT
export WORMHOLE_BUFFER_PLACEMENT=staged
export WINEPREFIX="$out/wine-prefix" WINEDEBUG=-all WINEARCH=win64
wine_bin="${WORMHOLE_WINE:-wine}"
for cmd in cargo x86_64-w64-mingw32-gcc x86_64-w64-mingw32-objdump python3 spirv-val "$wine_bin"; do command -v "$cmd" >/dev/null; done
[[ -n "${DISPLAY:-}" ]] || { echo "X11/Xwayland DISPLAY is required for V06S" >&2; exit 2; }
python3 tools/native-vulkan/prepare_compute_library.py --compiler "$compiler" --out "$out/compute"
export CARGO_TARGET_DIR="$out/target"
cargo +1.85.1 build --locked --manifest-path crates/wormhole-vulkan/Cargo.toml 2>&1 | tee "$out/build.log"
cd "$root/crates/wormhole-vulkan"
mkdir "$out/pe" "$out/xmem"
cc=x86_64-w64-mingw32-gcc
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -Wno-misleading-indentation -shared fixtures/xbox-native-provider.c fixtures/rpc-client.c fixtures/xmem-backing.c -lws2_32 -luuid -o "$out/pe/d3d12_xs_native.dll"
cp "$out/pe/d3d12_xs_native.dll" "$out/compute/"
cp "$out/pe/d3d12_xs_native.dll" "$out/xmem/"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror fixtures/rpc-client.c fixtures/arena-guest.c -lws2_32 -o "$out/pe/arena-guest.exe"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -shared fixtures/xmem-backing-fake.c -o "$out/xmem/xmem.dll"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror fixtures/xbox-xmem-guest.c -luuid -o "$out/xmem/xbox-xmem-guest.exe"
for f in async present; do
    "$cc" -std=c11 -O2 -Wall -Wextra -Werror "fixtures/xbox-$f-guest.c" -luuid -o "$out/pe/xbox-$f-guest.exe"
done
"$cc" -std=c11 -O2 -Wall -Wextra -Werror fixtures/xbox-compute-guest.c -luuid -o "$out/compute/xbox-compute-guest.exe"
x86_64-w64-mingw32-objdump -p "$out/pe/d3d12_xs_native.dll" > "$out/pe-imports.log"
! grep -Ei 'DLL Name: (d3d12|dxgi)\.dll' "$out/pe-imports.log"
"$wine_bin" wineboot.exe --init
run() {
    local name="$1" guest="$2" marker="$3" host_marker="$4"
    python3 "$root/tools/native-vulkan/test_pe_rpc.py" --host "$out/target/debug/native-host" --guest "$guest" --shaders "$(dirname "$guest")" --out "$out/$name" --wine "$wine_bin" --require-device "$WORMHOLE_REQUIRE_DEVICE_ID" --marker "$marker" --host-marker "$host_marker"
}
run arena "$out/pe/arena-guest.exe" 'V06M SHARED ARENA PASS bytes=1048576 invalid_unchanged=1' 'V06M ARENA UPLOAD bytes=1048576'
run xmem-source "$out/xmem/xbox-xmem-guest.exe" 'V06NO XMEM SOURCE PASS scattered=2 snapshots=2 bytes=128 retired=1 holds_released=2' 'V06M ARENA UPLOAD bytes=64'
WORMHOLE_NATIVE_COMPUTE=1 run compute-execution "$out/compute/xbox-compute-guest.exe" 'V06Q XBOX COMPUTE PASS dispatches=2 words=128 invalid_va_rejected=1' 'V06Q DISPATCH words=64 offset=256'
test "$(grep -c 'V06Q COMPUTE_CREATE' "$out/compute-execution/host.log")" -eq 1
test "$(grep -c 'V06 COMPUTE_REUSE.*refs=2' "$out/compute-execution/host.log")" -eq 1
WORMHOLE_NATIVE_ASYNC_COPY=1 run async "$out/pe/xbox-async-guest.exe" 'V06R XBOX ASYNC PASS bytes=1048576 fence64=1' 'V06R COPY_ASYNC ticket=2 count=1'
WORMHOLE_NATIVE_PRESENT=1 run present "$out/pe/xbox-present-guest.exe" 'V06S XBOX PRESENT PASS frames=2 tokens=11,12' 'V06S PRESENT PASS frame=2 token=12'
grep -F 'V06S PRESENT PASS frame=1 token=11' "$out/present/host.log"
cd "$root"
python3 tools/native-vulkan/build_native_bundle.py --revision "$rev" --out "$out/bundle" --cargo-target "$out/target"
python3 tools/native-vulkan/launch_native_bundle.py --backend native-vulkan --bundle "$out/bundle" --revision "$rev" --out "$out/launch" --wine "$wine_bin" --device "$WORMHOLE_REQUIRE_DEVICE_ID"
python3 - "$out" "$rev" "$WORMHOLE_REQUIRE_DEVICE_ID" <<'PY'
import hashlib,json,pathlib,sys
out=pathlib.Path(sys.argv[1])
files=[out/"target/debug/native-host",out/"pe/d3d12_xs_native.dll",out/"compute/receipt.json",out/"compute/compute.whcso",out/"bundle/manifest.json"]
for name in ("arena","xmem-source","compute-execution","async","present"):
    files.extend([out/name/"host.log",out/name/"guest.log"])
files.extend([out/"launch/execution/host.log",out/"launch/execution/guest.log"])
receipt={"passed":True,"scope":"bounded V06 M–T hardware fixtures; fake XMem, no title","revision":sys.argv[2],"device":sys.argv[3],"title_execution_authorized":False,"title_execution_verified":False,"sha256":{str(p.relative_to(out)):hashlib.sha256(p.read_bytes()).hexdigest() for p in files}}
(out/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
print(json.dumps(receipt,indent=2))
PY
# Preserve the bundle, shader identities, logs and receipts; no global cleanup.
rm -rf -- "$out/target" "$out/wine-prefix"
