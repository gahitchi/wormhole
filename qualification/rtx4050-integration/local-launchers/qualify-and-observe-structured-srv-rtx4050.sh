#!/usr/bin/env bash
set -euo pipefail
umask 077
here=$(cd -- "${WORMHOLE_RTX_WORKSPACE:?Set WORMHOLE_RTX_WORKSPACE to the existing private integration directory}" && pwd)
lab=$(dirname -- "$here")
revision=92fcd82445e223329b35abf2833cb91a4224a5db
cd "$here/engine-92fcd824"
if [[ $(git rev-parse HEAD) != "$revision" ]]; then
    echo "Expected the integration source revision $revision" >&2
    exit 1
fi
export PATH="$HOME/.cargo/bin:$PATH" CARGO_BUILD_JOBS=2 CARGO_NET_OFFLINE=true
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json
unset VK_ICD_FILENAMES WORMHOLE_REQUIRE_CPU
compiler="$lab/wormhole-native-safe.17oFDCpG/leonida"
bundle="$here/structured-srv-check/bundle-92fcd824"
manifest=b0f7791ac7149df3ddbe668f9030e34a6c0a048dc39a402a6ad898fd6a63b465
previous="$lab/wormhole-v07l-bundle.20261202-134922/production-plan"
module=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["modules"][0]["path"])' "$previous/plan.json")
exec 9>"$lab/v07-codex-qualify.lock"
flock -n 9 || { echo "Another V07 run holds the qualification lock" >&2; exit 1; }
run=$(mktemp -d "$here/structured-srv.XXXXXXXX")
echo "Local qualification directory: $run"
python3 -B - "$run" <<'PYHEADROOM'
import json
import pathlib
import sys
sys.path.insert(0, "tools/native-vulkan")
from mvp_runtime import capacity_profile
from prepare_v07 import headroom
out = pathlib.Path(sys.argv[1])
(out / "headroom.json").write_text(json.dumps(headroom(out, capacity_profile(256,192,96,512,False)), indent=2))
PYHEADROOM
python3 -B -m unittest discover -s tools/native-vulkan -p 'test_*.py' > "$run/portable.log" 2>&1 || { tail -18 "$run/portable.log"; exit 1; }
python3 -E -B tools/native-vulkan/qualify_mvp_local.py \
    --revision "$revision" --source "$compiler" --prebuilt-bundle "$bundle" --manifest-sha256 "$manifest" \
    --cargo-profile native-tuned --out "$run/run" \
    --device 10de:28e1 --xmem-fixture --dynamic-present \
    --logical-mib 256 --physical-mib 192 --arena-mib 96 --reserve-mib 512 \
    --production-xmem "$previous/providers/xmem.dll" --module "$module" \
    > "$run/qualification.log" 2>&1 || { tail -12 "$run/qualification.log"; exit 1; }
mkdir -m 700 "$run/control"
install -m 500 "$here/structured-srv-check/retail-device.exe" "$run/control/retail-device.exe"
expected_control=12cb71fd27fe06d8bcf51cb44892be339d14a50459d107d04ffdbf37be11e9d6
[[ $(sha256sum "$run/control/retail-device.exe" | cut -d' ' -f1) == "$expected_control" ]] || { echo "Retail fixture digest mismatch" >&2; exit 1; }
install -m 500 "$run/run/bundle/d3d12_xs_native.dll" "$run/control/d3d12_xs.dll"
cmp -s "$run/control/d3d12_xs.dll" "$run/run/bundle/d3d12_xs_native.dll"
summary=$(sha256sum "$run/run/summary.json" | cut -d' ' -f1)
echo "Physical qualification passed. Starting V07 controls and title observation."
cd "$here/observer-6d64fbaa"
[[ $(git rev-parse HEAD) == 6d64fbaa4e034cf89197b9529417523e31e67b17 ]] || { echo "Observer revision mismatch" >&2; exit 1; }
git diff --quiet HEAD --
echo "Local V07 result directory: $run/observation"
prime-run python3 -E -B tools/native-vulkan/observe_v07_tuned.py \
    --run "$run/run" --summary-sha256 "$summary" --baseline "$lab/v07-codex-mvp-qualified.gt5nx361" \
    --control "$run/control" --out "$run/observation" --authorize-initialization || {
    echo "V07 stopped. Local result directory: $run/observation"; exit 1;
}
cat "$run/observation/initialization.json"
