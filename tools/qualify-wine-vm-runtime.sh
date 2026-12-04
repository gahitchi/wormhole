#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Private upstream Wine build and isolated controls only. Never launch title.
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "$0")/.." && pwd)"
cd "$ROOT"
marker() {
    python3 -B - "$1" "$2" <<'PY'
import pathlib,sys
p=pathlib.Path(sys.argv[1]); data=p.read_bytes()
lines=data.decode("utf-8",errors="replace").splitlines()
if lines.count(sys.argv[2])!=1:
    raise SystemExit("Required exact marker missing or repeated: "+sys.argv[2])
print(sys.argv[2])
PY
}
LAB="${WH_LAB:-$HOME/leonida-lab}"
W="$LAB/wormhole-rtx4050-integration"
BASE=f899979bf8ca3be47387e8a993126b3fcf73c25e
WINE_REV=6a4bd25bb98dd0a840bef4a5ee8e8f4e07f3a987
PREVIOUS="$W/slot71-qualified.P4n3P2Z1/run"
BUNDLE="$PREVIOUS/bundle"
QUAL="$W/xmem-http-qualified.Zp4asZx7"
JOBS="${WH_WINE_JOBS:-4}"
[[ "$JOBS" =~ ^[1-8]$ ]]
test -d "$W"
git diff --quiet HEAD --
test -z "$(git status --porcelain --untracked-files=normal)"
for tool in git make gcc g++ flex bison pkg-config python3 x86_64-w64-mingw32-gcc prime-run flock timeout; do
    command -v "$tool" >/dev/null || { echo "MISSING_TOOL=$tool" >&2; exit 1; }
done
exec 9>"$LAB/v07-codex-qualify.lock"
flock -n 9
# Build footprint varies; refuse low-space runs without changing any files.
available=$(df -Pk "$W" | awk 'END {print $4}')
if ((available < 12*1024*1024)); then
    echo "Insufficient free space for private runtime build: ${available} KiB; minimum preflight 12 GiB" >&2
    exit 1
fi
RUN=$(mktemp -d "$W/wine-vm-runtime.XXXXXXXX")
echo "RESULT_DIRECTORY=$RUN"
echo "REVISION=$(git rev-parse HEAD)"
for var in "${!WORMHOLE_@}"; do unset "$var"; done
unset WINEDLLPATH WINELOADER WINESERVER VK_ICD_FILENAMES
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json

python3 -B tools/native-vulkan/verify_full_xmem_receipt.py --run "$QUAL"
git diff --quiet "$BASE" HEAD -- crates/wormhole-vulkan ':!crates/wormhole-vulkan/fixtures'
test "$(sha256sum "$BUNDLE/manifest.json" | cut -d' ' -f1)" = a5a895cea8c9c36c481ab6b85ebe9c33751a7ac95a6771e05860f09591fd0227
python3 -B - "$BUNDLE" "$BASE" <<'PY'
import pathlib,sys
sys.path.insert(0,"tools/native-vulkan")
import mvp_runtime
mvp_runtime.verify_bundle(pathlib.Path(sys.argv[1]),sys.argv[2],False)
print("NATIVE HOST VERIFIED")
PY

echo "=== PREPARE PINNED PRIVATE WINE SOURCE ==="
git init -q "$RUN/wine-source"
git -C "$RUN/wine-source" fetch --depth=1 --no-tags https://github.com/wine-mirror/wine.git "$WINE_REV"
git -C "$RUN/wine-source" checkout --detach FETCH_HEAD
test "$(git -C "$RUN/wine-source" rev-parse HEAD)" = "$WINE_REV"
python3 -B tools/native-vulkan/audit_wine_vm_source.py --wine "$RUN/wine-source" --out "$RUN/wine-source-inventory.json"
python3 -B tools/native-vulkan/prepare_wine_vm_candidate.py --wine "$RUN/wine-source"
git -C "$RUN/wine-source" diff --check
mkdir "$RUN/wine-build"

echo "=== CONFIGURE AND BUILD PRIVATE RUNTIME ==="
(
    cd "$RUN/wine-build"
    "$RUN/wine-source/configure" --prefix="$RUN/runtime" --enable-win64 --disable-tests \
        --without-x --without-wayland --without-vulkan
) 2>&1 | tee "$RUN/configure.log"
(
    cd "$RUN/wine-build"
    make -j"$JOBS"
) > "$RUN/build.log" 2>&1 || { tail -n 100 "$RUN/build.log"; exit 1; }
(
    cd "$RUN/wine-build"
    make install
) > "$RUN/install.log" 2>&1 || { tail -n 100 "$RUN/install.log"; exit 1; }
test -x "$RUN/runtime/bin/wine"
test -x "$RUN/runtime/bin/wineserver"
WINE="$RUN/runtime/bin/wine"
SERVER="$RUN/runtime/bin/wineserver"
"$WINE" --version
echo "PRIVATE_RUNTIME_BUILT=$RUN/runtime"

echo "=== STAGE ACTUAL XMEM DEPENDENCIES AND BUILD CANDIDATE ==="
python3 -B tools/native-vulkan/build_cooperative_xmem_bridge.py \
    --xmem "$QUAL/forwarder/wh_actual_xmem.dll" --mode forwarder --runtime-vm --out "$RUN/bridge"
python3 -B tools/native-vulkan/stage_xmem_http_dependency.py \
    --xmem "$QUAL/forwarder/wh_actual_xmem.dll" --http "$QUAL/forwarder/tuxbox_xhttp.dll" \
    --require-qualified-http --bridge "$RUN/bridge"
CC=x86_64-w64-mingw32-gcc
F=crates/wormhole-vulkan/fixtures
"$CC" -std=c11 -O2 -Wall -Wextra -Werror "$F/wine-vm-native-control.c" -o "$RUN/bridge/native-control.exe"
cp "$QUAL/forwarder/d3d12_xs.dll" "$QUAL/forwarder/control.exe" "$RUN/bridge/"
cmp "$RUN/bridge/d3d12_xs.dll" "$QUAL/forwarder/d3d12_xs.dll"
cmp "$RUN/bridge/control.exe" "$QUAL/forwarder/control.exe"

export WINEDLLOVERRIDES='d3d12_xs=n;xmem=n;wh_actual_xmem=n;tuxbox_xhttp=n;mscoree=d;mshtml=d'
export WINEARCH=win64 WINEDEBUG=-all
echo "=== STOCK RUNTIME REFUSAL ==="
WINEPREFIX="$RUN/stock-prefix" timeout 90s wineboot -u
(
    cd "$RUN/bridge"
    WINEPREFIX="$RUN/stock-prefix" timeout 60s wine native-control.exe --stock
) 2>&1 | tee "$RUN/stock.log"
marker "$RUN/stock.log" 'V07 WINE VM STOCK REFUSAL PASS'
WINEPREFIX="$RUN/stock-prefix" timeout 45s wineserver -w

export PATH="$RUN/runtime/bin:$PATH"
export WINELOADER="$WINE" WINESERVER="$SERVER" WINEPREFIX="$RUN/private-prefix"
timeout 120s "$WINE" wineboot.exe -u
echo "=== PRIVATE RUNTIME ABI AND DIRECT NATIVE LIFETIME ==="
(
    cd "$RUN/bridge"
    timeout 60s "$WINE" native-control.exe
) 2>&1 | tee "$RUN/native.log"
marker "$RUN/native.log" 'V07 WINE VM NATIVE PASS win32=4 native=6 process_handle=1 guards=1 leases=2 reuse=1 release=1'
(
    cd "$RUN/bridge"
    timeout 60s "$WINE" bridge-probe.exe
) 2>&1 | tee "$RUN/bridge-probe.log"
marker "$RUN/bridge-probe.log" 'V07 COOPERATIVE XMEM PROBE PASS original=53 forwarded=52 passive=1 active=1 guards=1 released=1'

echo "=== NATIVE VULKAN GPU LIFETIME ==="
export WORMHOLE_NATIVE_COMPUTE=1 WORMHOLE_NATIVE_XMEM_ACCESS=1 WORMHOLE_NATIVE_XMEM_WRITEBACK=1
export WORMHOLE_TEST_TIMESTAMP_BASE=1 WORMHOLE_TEST_TIMESTAMP_FULL_VIRTUAL=1
prime-run python3 -B tools/native-vulkan/test_pe_rpc.py \
    --host "$BUNDLE/native-host" --guest "$RUN/bridge/control.exe" --shaders "$BUNDLE" \
    --out "$RUN/result" --wine "$WINE" --marker "V07 PRODUCTION BASE TIMESTAMP PASS" \
    --guest-marker "V07 VIRTUAL DWORD DEFERRED PASS" --require-device 10de:28e1 --guest-timeout 180 \
    2>&1 | tee "$RUN/qualification.log"
timeout 45s "$SERVER" -w
for TYPE in 0 2; do
    marker "$RUN/result/guest.log" "V07 VIRTUAL DWORD GPU PASS type=$TYPE writes=4 lists=2 busy=2 guards=1 unknown=1 released=1"
done
grep -F 'V07 VIRTUAL DWORD DEFERRED PASS' "$RUN/result/guest.log"
sha256sum "$RUN/bridge/"*.dll "$RUN/bridge/"*.exe "$RUN/native.log" "$RUN/stock.log" \
    "$RUN/bridge-probe.log" "$RUN/result/"*.log "$WINE" "$SERVER"
echo "V07 PRIVATE WINE VM AND GPU QUALIFICATION PASS production_authorized=0"
echo "RESULT_DIRECTORY=$RUN"
