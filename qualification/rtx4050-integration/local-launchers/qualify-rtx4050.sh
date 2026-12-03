#!/usr/bin/env bash
set -euo pipefail
umask 077
here=$(cd -- "${WORMHOLE_RTX_WORKSPACE:?Set WORMHOLE_RTX_WORKSPACE to the existing private integration directory}" && pwd)
lab=$(dirname -- "$here")
revision=c119d595b2781cb10293f6ea2f48979703818595
cd "$here/source"
if [[ $(git rev-parse HEAD) != "$revision" ]]; then
    echo "Expected the integration source revision $revision" >&2
    exit 1
fi
export PATH="$HOME/.cargo/bin:$PATH" CARGO_BUILD_JOBS=2 CARGO_NET_OFFLINE=true
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json
unset VK_ICD_FILENAMES WORMHOLE_REQUIRE_CPU
compiler="$lab/wormhole-native-safe.17oFDCpG/leonida"
graphics="$lab/mvp-qualification-20261201-214240/graphics"
previous="$lab/wormhole-v07l-bundle.20261202-134922/production-plan"
module=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["modules"][0]["path"])' "$previous/plan.json")
run=$(mktemp -d "$here/qualification.XXXXXXXX")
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
    --revision "$revision" --source "$compiler" --graphics "$graphics" \
    --cargo-profile native-tuned --cargo-target "$here/target" --out "$run/run" \
    --device 10de:28e1 --xmem-fixture --dynamic-present \
    --logical-mib 256 --physical-mib 192 --arena-mib 96 --reserve-mib 512 \
    --production-xmem "$previous/providers/xmem.dll" --module "$module" \
    > "$run/qualification.log" 2>&1 || { tail -12 "$run/qualification.log"; exit 1; }
cat "$run/run/summary.json"
