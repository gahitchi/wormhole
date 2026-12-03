#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Isolated GPU qualification. No title launch or production overlay changes.
set -euo pipefail
umask 077
LAB="$HOME/leonida-lab"
W="$LAB/wormhole-rtx4050-integration"
REV=eb5a67cd2f8915f1cc66f7cda2ed77d452209107
BASE=f899979bf8ca3be47387e8a993126b3fcf73c25e
SRC="$W/engine-eb5a67cd"
PREVIOUS="$W/slot71-qualified.P4n3P2Z1/run"
BUNDLE="$PREVIOUS/bundle"
export PATH="$HOME/.cargo/bin:$PATH"
exec 9>"$LAB/v07-codex-qualify.lock"
flock -n 9 || { echo "Another qualification holds the lock"; exit 1; }
for var in "${!WORMHOLE_@}"; do unset "$var"; done
unset WINEDLLPATH WINEDLLOVERRIDES WINEPREFIX WINEARCH WINEDEBUG VK_ICD_FILENAMES
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json
test -f "$VK_DRIVER_FILES"
command -v prime-run >/dev/null
git -C "$W/engine-f899979b" fetch https://github.com/gahitchi/wormhole.git "$REV"
if [[ ! -d "$SRC" ]]; then
    git -C "$W/engine-f899979b" worktree add --detach "$SRC" "$REV"
fi
cd "$SRC"
test "$(git rev-parse HEAD)" = "$REV"
git diff --quiet HEAD --
# Reuse only the previously qualified native host; all changes in this
# pass are guest C code. The comparison covers the entire native crate
# except the independent PE fixtures.
git diff --quiet "$BASE" "$REV" -- crates/wormhole-vulkan \
    ':!crates/wormhole-vulkan/fixtures'
test "$(sha256sum "$PREVIOUS/summary.json" | cut -d' ' -f1)" = 97bfa4a7ac801b49c0611daf1c9cee0e1a1947dc5a4ebf8546c359d3f665c031
test "$(sha256sum "$BUNDLE/manifest.json" | cut -d' ' -f1)" = a5a895cea8c9c36c481ab6b85ebe9c33751a7ac95a6771e05860f09591fd0227
python3 -E -B - "$BUNDLE" "$BASE" <<'PY'
import pathlib,sys
sys.path.insert(0,"tools/native-vulkan")
import mvp_runtime
mvp_runtime.verify_bundle(pathlib.Path(sys.argv[1]),sys.argv[2],False)
print("Prior native host and shader bundle verified")
PY
RUN=$(mktemp -d "$W/virtual-dword-gpu.XXXXXXXX")
echo "RESULT_DIRECTORY=$RUN"
CC=x86_64-w64-mingw32-gcc
F=crates/wormhole-vulkan/fixtures
mkdir "$RUN/synthetic" "$RUN/retail"
"$CC" -std=c11 -O2 -Wall -Wextra -Werror -Wno-misleading-indentation \
    -shared -static-libgcc guest/xbox-native-provider.c guest/rpc-client.c \
    guest/xmem-backing.c "$F/xbox-native-provider.def" -lws2_32 -luuid \
    -o "$RUN/synthetic/d3d12_xs.dll"
python3 -E -B tools/native-vulkan/check_provider_imports.py "$RUN/synthetic/d3d12_xs.dll"
"$CC" -std=c11 -O2 -Wall -Wextra -Werror "$F/xbox-queue-timestamp-guest.c" -luuid \
    -o "$RUN/synthetic/control.exe"
"$CC" -std=c11 -O2 -Wall -Wextra -Werror -shared "$F/xmem-backing-fake.c" \
    -o "$RUN/synthetic/xmem.dll"
cp "$RUN/synthetic/d3d12_xs.dll" "$RUN/retail/"
cp "$RUN/synthetic/control.exe" "$RUN/retail/"
(
    export WINEPREFIX="$RUN/synthetic-prefix" WINEARCH=win64 WINEDEBUG=-all
    export WINEDLLOVERRIDES='d3d12_xs=n;xmem=n;mscoree=d;mshtml=d'
    export WORMHOLE_NATIVE_COMPUTE=1 WORMHOLE_NATIVE_XMEM_ACCESS=1 WORMHOLE_NATIVE_XMEM_WRITEBACK=1
    export WORMHOLE_TEST_TIMESTAMP_BASE=1 WORMHOLE_TEST_TIMESTAMP_XMEM=1
    timeout 90s wineboot -u
    prime-run python3 -E -B tools/native-vulkan/test_pe_rpc.py \
        --host "$BUNDLE/native-host" --guest "$RUN/synthetic/control.exe" \
        --shaders "$BUNDLE" --out "$RUN/synthetic-result" \
        --marker "V07 PRODUCTION BASE TIMESTAMP PASS queues=2 query=2 address=2" \
        --host-marker "V06 MIXED_NATIVE" --require-device 10de:28e1 --guest-timeout 180
    timeout 45s wineserver -w
) 2>&1 | tee "$RUN/synthetic.log"
for type in 0 2; do
    grep -Fxq "V07 VIRTUAL DWORD GPU PASS type=$type writes=4 lists=2 busy=2 guards=1 unknown=1 released=1" "$RUN/synthetic-result/guest.log"
done
test "$(grep -Fxc 'V07 EXTERNAL_DWORD_DEPENDENCIES PASS writes=4' "$RUN/synthetic-result/guest.log")" -eq 2
echo "=== RETAIL FRAME SUBMISSION CONTROL ==="
(
    export WINEPREFIX="$RUN/retail-prefix" WINEARCH=win64 WINEDEBUG=-all
    export WINEDLLOVERRIDES='d3d12_xs=n;mscoree=d;mshtml=d'
    export WORMHOLE_NATIVE_COMPUTE=1 WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS=1
    timeout 90s wineboot -u
    prime-run python3 -E -B tools/native-vulkan/test_pe_rpc.py \
        --host "$BUNDLE/native-host" --guest "$RUN/retail/control.exe" \
        --shaders "$BUNDLE" --out "$RUN/retail-result" \
        --marker "V07 RETAIL TIMESTAMP CONTROL PASS" \
        --guest-marker "V07 RETAIL EXECUTE FRAME PASS type=0 token=1" \
        --require-device 10de:28e1 --guest-timeout 180
    timeout 45s wineserver -w
) 2>&1 | tee "$RUN/retail.log"
grep -Fxq "V07 RETAIL EXECUTE FRAME PASS type=2 token=0" "$RUN/retail-result/guest.log"
python3 -E -B - "$RUN" "$REV" "$BASE" <<'PY'
import hashlib,json,pathlib,sys
run=pathlib.Path(sys.argv[1])
files=["synthetic/d3d12_xs.dll","synthetic/xmem.dll","synthetic/control.exe",
       "synthetic-result/guest.log","synthetic-result/host.log",
       "retail-result/guest.log","retail-result/host.log"]
result={"scope":"isolated_virtual_dword_and_retail_frame_gpu_controls",
        "guest_revision":sys.argv[2],"native_host_revision":sys.argv[3],
        "device":"10de:28e1","synthetic_virtual_dword_direct":True,
        "synthetic_virtual_dword_compute":True,"retail_frame_submission_direct":True,
        "retail_frame_submission_compute":True,"actual_virtual_allocator_verified":False,
        "title_started":False,"gameplay_verified":False,"passed":True,
        "sha256":{f:hashlib.sha256((run/f).read_bytes()).hexdigest() for f in files}}
out=run/"receipt.json"
out.write_text(json.dumps(result,indent=2)+"\n")
print(out.read_text())
PY
echo "V07 VIRTUAL DWORD AND RETAIL FRAME HARDWARE PASS"
echo "RESULT_DIRECTORY=$RUN"
