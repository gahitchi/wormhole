#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Resume an installed 8056851 private runtime without rebuilding it.
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "$0")/.." && pwd)"
cd "$ROOT"
LAB="${WH_LAB:-$HOME/leonida-lab}"
W="$LAB/wormhole-rtx4050-integration"
BASE=f899979bf8ca3be47387e8a993126b3fcf73c25e
BUILT=80568518cf10bbff4139e7a8d9f3db548288084d
WINE_REV=6a4bd25bb98dd0a840bef4a5ee8e8f4e07f3a987
BUNDLE="$W/slot71-qualified.P4n3P2Z1/run/bundle"
QUAL="$W/xmem-http-qualified.Zp4asZx7"
[[ $# == 1 ]]
OLD="$(realpath -e -- "$1")"
[[ "$OLD" == "$W"/wine-vm-runtime.* && -d "$OLD/runtime" ]]
test -z "$(git status --porcelain --untracked-files=normal)"
git diff --quiet "$BUILT" HEAD -- integration/wine/vm-lease tools/native-vulkan/prepare_wine_vm_candidate.py guest/xmem-wine-vm-bridge.c crates/wormhole-vulkan/fixtures/wine-vm-native-control.c
exec 9>"$LAB/v07-codex-qualify.lock"
flock -n 9
WINE="$OLD/runtime/bin/wine"
SERVER="$OLD/runtime/bin/wineserver"
test -x "$WINE" && test -x "$SERVER"
test "$(git -C "$OLD/wine-source" rev-parse HEAD)" = "$WINE_REV"
test "$( "$WINE" --version )" = wine-11.23
for var in "${!WORMHOLE_@}"; do unset "$var"; done
unset WINEDLLPATH WINELOADER WINESERVER VK_ICD_FILENAMES
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json

marker() {
    python3 -B - "$1" "$2" <<'PY'
import pathlib,sys
data=pathlib.Path(sys.argv[1]).read_bytes()
if data.decode("utf-8",errors="replace").splitlines().count(sys.argv[2])!=1:
    raise SystemExit("Required exact marker missing or repeated: "+sys.argv[2])
print(sys.argv[2])
PY
}
echo "=== PRIOR STOCK RESULT ==="
marker "$OLD/stock.log" 'V07 WINE VM STOCK REFUSAL PASS'
python3 -B - "$OLD/stock.log" <<'PY'
import pathlib,sys
data=pathlib.Path(sys.argv[1]).read_bytes()
print("STOCK_LOG_CRLF_COUNT="+str(data.count(b"\r\n")))
PY
python3 -B tools/native-vulkan/verify_full_xmem_receipt.py --run "$QUAL"
git diff --quiet "$BASE" HEAD -- crates/wormhole-vulkan ':!crates/wormhole-vulkan/fixtures'
test "$(sha256sum "$BUNDLE/manifest.json" | cut -d' ' -f1)" = a5a895cea8c9c36c481ab6b85ebe9c33751a7ac95a6771e05860f09591fd0227
python3 -B - "$BUNDLE" "$BASE" "$OLD" <<'PY'
import pathlib,sys,json,hashlib
sys.path.insert(0,"tools/native-vulkan")
import mvp_runtime
from stage_xmem_http_dependency import inspect,COOPERATIVE_HTTP_SHA256
mvp_runtime.verify_bundle(pathlib.Path(sys.argv[1]),sys.argv[2],False)
root=pathlib.Path(sys.argv[3])
stage=root/"bridge"
r=json.loads((stage/"build-receipt.json").read_text())
assert r["runtime_vm"] is True and r["mode"]=="forwarder" and r["production_authorized"] is False
assert set(r["sha256"])=={"xmem.dll","wh_actual_xmem.dll","bridge.def","bridge-original-exports.h","bridge-probe.exe"}
for name,expected in r["sha256"].items():
    p=stage/name
    assert p.is_file() and not p.is_symlink() and hashlib.sha256(p.read_bytes()).hexdigest()==expected,name
assert inspect(stage/"wh_actual_xmem.dll",stage/"tuxbox_xhttp.dll")["http_sha256"]==COOPERATIVE_HTTP_SHA256
print("NATIVE HOST AND PREVIOUS BRIDGE BUILD RECEIPT VERIFIED")
PY
cmp "$OLD/bridge/d3d12_xs.dll" "$QUAL/forwarder/d3d12_xs.dll"
cmp "$OLD/bridge/control.exe" "$QUAL/forwarder/control.exe"
RUN=$(mktemp -d "$OLD/resume.XXXXXXXX")
echo "RESULT_DIRECTORY=$RUN"
echo "REUSED_RUNTIME=$OLD/runtime"
# Record the installed runtime identity; no claim of independent rebuild.
find "$OLD/runtime" -type f \( -name ntdll.dll -o -name ntdll.so -o -name wine -o -name wineserver \) -print0 | sort -z | xargs -0 sha256sum | tee "$RUN/runtime-hashes.txt"
echo "=== STOCK SERVER RETIREMENT ==="
WINEPREFIX="$OLD/stock-prefix" timeout 45s /usr/bin/wineserver -w
echo "STOCK_SERVER_RETIRED"
export WINEDLLOVERRIDES='d3d12_xs=n;xmem=n;wh_actual_xmem=n;tuxbox_xhttp=n;mscoree=d;mshtml=d'
export WINEARCH=win64 WINEDEBUG=-all
export PATH="$OLD/runtime/bin:$PATH"
export WINELOADER="$WINE" WINESERVER="$SERVER" WINEPREFIX="$RUN/private-prefix"
echo "=== PRIVATE WINE PREFIX ==="
timeout 120s "$WINE" wineboot.exe -u 2>&1 | tee "$RUN/wineboot.log"
echo "=== PRIVATE RUNTIME ABI AND DIRECT NATIVE LIFETIME ==="
(
    cd "$OLD/bridge"
    timeout 60s "$WINE" native-control.exe
) 2>&1 | tee "$RUN/native.log"
marker "$RUN/native.log" 'V07 WINE VM NATIVE PASS win32=4 native=6 process_handle=1 guards=1 leases=2 reuse=1 release=1'
(
    cd "$OLD/bridge"
    timeout 60s "$WINE" bridge-probe.exe
) 2>&1 | tee "$RUN/bridge-probe.log"
marker "$RUN/bridge-probe.log" 'V07 COOPERATIVE XMEM PROBE PASS original=53 forwarded=52 passive=1 active=1 guards=1 released=1'
echo "=== NATIVE VULKAN GPU LIFETIME ==="
export WORMHOLE_NATIVE_COMPUTE=1 WORMHOLE_NATIVE_XMEM_ACCESS=1 WORMHOLE_NATIVE_XMEM_WRITEBACK=1
export WORMHOLE_TEST_TIMESTAMP_BASE=1 WORMHOLE_TEST_TIMESTAMP_FULL_VIRTUAL=1
prime-run python3 -B tools/native-vulkan/test_pe_rpc.py \
    --host "$BUNDLE/native-host" --guest "$OLD/bridge/control.exe" --shaders "$BUNDLE" \
    --out "$RUN/result" --wine "$WINE" --marker "V07 PRODUCTION BASE TIMESTAMP PASS" \
    --guest-marker "V07 VIRTUAL DWORD DEFERRED PASS" --require-device 10de:28e1 --guest-timeout 180 \
    2>&1 | tee "$RUN/qualification.log"
timeout 45s "$SERVER" -w
for TYPE in 0 2; do
    marker "$RUN/result/guest.log" "V07 VIRTUAL DWORD GPU PASS type=$TYPE writes=4 lists=2 busy=2 guards=1 unknown=1 released=1"
done
marker "$RUN/result/guest.log" 'V07 VIRTUAL DWORD DEFERRED PASS list_released=1 busy=1 ordered=3 guards=1 released=1'
sha256sum "$OLD/bridge/"*.dll "$OLD/bridge/"*.exe "$OLD/stock.log" "$RUN/"*.log "$RUN/result/"*.log "$RUN/runtime-hashes.txt"
echo "V07 PRIVATE WINE VM AND GPU QUALIFICATION PASS production_authorized=0"
echo "RESULT_DIRECTORY=$RUN"
