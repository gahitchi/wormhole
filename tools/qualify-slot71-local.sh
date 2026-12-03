#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Local synthetic and title qualification; never publish private inputs.
set -euo pipefail
umask 077
if [[ "$#" != 1 || "$1" != "--authorize-initialization" ]]; then
    echo "Usage: $0 --authorize-initialization" >&2
    exit 2
fi
OBS_SRC="$(cd "$(dirname "$0")/.." && pwd)"
LAB="$HOME/leonida-lab"
W="$LAB/wormhole-rtx4050-integration"
REV=f899979bf8ca3be47387e8a993126b3fcf73c25e
SRC="$W/engine-f899979b"
PREVIOUS="$W/pool-reset-139.K6l3ujR6/run"
CONTROL_SHA=12cb71fd27fe06d8bcf51cb44892be339d14a50459d107d04ffdbf37be11e9d6
BASELINE="$LAB/v07-codex-mvp-qualified.gt5nx361"
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_BUILD_JOBS=2
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json
unset VK_ICD_FILENAMES WORMHOLE_REQUIRE_CPU
exec 9>"$LAB/v07-codex-qualify.lock"
flock -n 9 || { echo "Another qualification holds the lock"; exit 1; }

git -C "$W/engine-ae8cef80" fetch https://github.com/gahitchi/wormhole.git "$REV"
if [[ ! -d "$SRC" ]]; then
    git -C "$W/engine-ae8cef80" worktree add --detach "$SRC" "$REV"
fi
cd "$SRC"
test "$(git rev-parse HEAD)" = "$REV"
git diff --quiet HEAD --
test "$(sha256sum "$PREVIOUS/summary.json" | cut -d' ' -f1)" = 6bb5a2f66c8d804455a0ba05c21791e125bd0368c125300e24f71ab88895e7dd
test "$(sha256sum "$PREVIOUS/bundle/manifest.json" | cut -d' ' -f1)" = 9a11ec1ee40f3f505af7bce933c1ae43efe302ab40fb9eaf64a95b30fd624eb6
CONTROL_PREVIOUS=""
while IFS= read -r -d '' FILE; do
    if [[ "$(sha256sum "$FILE" | cut -d' ' -f1)" == "$CONTROL_SHA" ]]; then
        CONTROL_PREVIOUS="$FILE"
        break
    fi
done < <(find "$W" -type f -name retail-device.exe -print0)
test -n "$CONTROL_PREVIOUS" || { echo "Verified retail control not found"; exit 1; }
test -d "$BASELINE"
python3 -E -B - "$PREVIOUS" <<'PY'
import sys
import pathlib
sys.path.insert(0,"tools/native-vulkan")
import production_launch
production_launch.verify_plan(pathlib.Path(sys.argv[1])/"production-plan",accepted_revision="ae8cef80e0ed9d11c6cb3a41f1685509acda9064")
print("Previous qualification verified")
PY
PLAN="$PREVIOUS/production-plan/plan.json"
COMPILER=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["source"])' "$PLAN")
mapfile -t MODULES < <(python3 -c 'import json,sys; [print(m["path"]) for m in json.load(open(sys.argv[1]))["modules"]]' "$PLAN")
test "${#MODULES[@]}" -gt 0
MODULE_ARGS=()
for MODULE in "${MODULES[@]}"; do
    test -f "$MODULE"
    MODULE_ARGS+=(--module "$MODULE")
done
RUN=$(mktemp -d "$W/slot71-qualified.XXXXXXXX")
echo "RESULT_DIRECTORY=$RUN"
prime-run python3 -E -B tools/native-vulkan/qualify_mvp_local.py \
    --revision "$REV" --source "$COMPILER" \
    --graphics "$LAB/mvp-qualification-20261201-214240/graphics" \
    --cargo-profile native-tuned --cargo-target "$W/target" --out "$RUN/run" \
    --device 10de:28e1 --xmem-fixture --dynamic-present \
    --logical-mib 256 --physical-mib 192 --arena-mib 96 --reserve-mib 512 \
    --production-xmem "$PREVIOUS/production-plan/providers/xmem.dll" "${MODULE_ARGS[@]}" \
    2>&1 | tee "$RUN/qualification.log"
SUMMARY=$(sha256sum "$RUN/run/summary.json" | cut -d' ' -f1)
MANIFEST=$(sha256sum "$RUN/run/bundle/manifest.json" | cut -d' ' -f1)
printf 'SUMMARY=%s\nMANIFEST=%s\n' "$SUMMARY" "$MANIFEST"

echo "=== ISOLATED SYNTHETIC SLOT 71 CONTROL ==="
mkdir "$RUN/dword-input"
f=crates/wormhole-vulkan/fixtures
x86_64-w64-mingw32-gcc -std=c11 -O2 -Wall -Wextra -Werror "$f/xbox-queue-timestamp-guest.c" -luuid -o "$RUN/dword-input/xbox-queue-timestamp-guest.exe"
x86_64-w64-mingw32-gcc -std=c11 -O2 -Wall -Wextra -Werror -shared "$f/xmem-backing-fake.c" -o "$RUN/dword-input/xmem.dll"
cp "$RUN/run/bundle/d3d12_xs_native.dll" "$RUN/dword-input/d3d12_xs.dll"
(
    export WINEPREFIX="$RUN/synthetic-prefix" WINEARCH=win64 WINEDEBUG=-all
    export WINEDLLOVERRIDES='d3d12_xs=n;xmem=n;mscoree=d;mshtml=d'
    export WORMHOLE_NATIVE_COMPUTE=1 WORMHOLE_NATIVE_XMEM_ACCESS=1 WORMHOLE_NATIVE_XMEM_WRITEBACK=1
    export WORMHOLE_TEST_TIMESTAMP_BASE=1 WORMHOLE_TEST_TIMESTAMP_XMEM=1
    unset WORMHOLE_TEST_EXTERNAL_TIMESTAMP
    timeout 90s wineboot -u
    prime-run python3 -E -B tools/native-vulkan/test_pe_rpc.py \
        --host "$RUN/run/bundle/native-host" \
        --guest "$RUN/dword-input/xbox-queue-timestamp-guest.exe" \
        --shaders "$RUN/run/bundle" --out "$RUN/dword-control" \
        --marker "V07 PRODUCTION XMEM DWORD PASS exact=2 guards=2 leases=balanced repeated=1 unknown=1 retired=1" \
        --guest-marker "V07 GUEST DWORD DEFERRED PASS list_released=1 source_retained=1" \
        --require-device 10de:28e1 --guest-timeout 180
    timeout 45s wineserver -w
) 2>&1 | tee "$RUN/dword-control.log"
for type in 0 2; do
    grep -Fxq "V07 GUEST DWORD NATIVE PASS type=$type exact=2 invalid=2" "$RUN/dword-control/guest.log"
done
grep -Fxq "V07 EXTERNAL_DWORD_DEPENDENCIES PASS writes=3" "$RUN/dword-control/guest.log"
grep -Fxq "V07 DWORD SHARED MIRROR PASS lists=2 overlap=1 reacquired=1" "$RUN/dword-control/guest.log"
# The fake XMem DLL stays only in dword-input and its separate Wine prefix.
# The production observer stages the previously verified actual XMem instead.
mkdir "$RUN/control"
cp "$CONTROL_PREVIOUS" "$RUN/control/retail-device.exe"
cp "$RUN/run/bundle/d3d12_xs_native.dll" "$RUN/control/d3d12_xs.dll"

cd "$OBS_SRC"
echo "=== OBSERVER REGRESSION TESTS ==="
python3 -E -B -m unittest discover -s tools/native-vulkan -p test_observe_v07_slot71.py -v
OBSERVER=tools/native-vulkan/observe_v07_slot71.py
ARGS=(--run "$RUN/run" --baseline "$BASELINE" --control "$RUN/control" --summary-sha256 "$SUMMARY" --manifest-sha256 "$MANIFEST")
python3 -E -B "$OBSERVER" "${ARGS[@]}" --check-inputs
RC=0
prime-run python3 -E -B "$OBSERVER" "${ARGS[@]}" --out "$RUN/observation" --authorize-initialization || RC=$?
if [[ -f "$RUN/observation/initialization.json" ]]; then cat "$RUN/observation/initialization.json"; fi
for file in "$RUN/observation/timestamp-control/guest.log" "$RUN/observation/execution/guest.log" "$RUN/observation/execution/host.log"; do
    if [[ -f "$file" ]]; then echo "=== $(basename "$(dirname "$file")")/$(basename "$file") ==="; tail -n 60 "$file"; fi
done
echo "EXIT_CODE=$RC"
echo "RESULT_DIRECTORY=$RUN"
exit "$RC"
