#!/usr/bin/env bash
set -euo pipefail
umask 077
here=$(cd -- "${WORMHOLE_RTX_WORKSPACE:?Set WORMHOLE_RTX_WORKSPACE to the existing private integration directory}" && pwd)
cd "$here/observer-9d841643"
revision=9d841643d4721c684e8faea6b1547cf3982ee926
[[ $(git rev-parse HEAD) == "$revision" ]] || { echo "Observer revision mismatch" >&2; exit 1; }
git diff --quiet "$revision" --
exec 9>"$here/../v07-codex-qualify.lock"
flock -n 9 || { echo "Another V07 observation is running" >&2; exit 1; }
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json
unset VK_ICD_FILENAMES WORMHOLE_REQUIRE_CPU
work=$(mktemp -d "$here/title.XXXXXXXX")
echo "V07 result directory: $work/observation"
prime-run python3 -E -B tools/native-vulkan/observe_v07_tuned.py \
    --run "$here/qualification.CbGJHCoc/run" --baseline "$here/../v07-codex-mvp-qualified.gt5nx361" \
    --control "$here/title-control" --out "$work/observation" --authorize-initialization || {
    echo "V07 stopped. Local result directory: $work/observation"; exit 1;
}
cat "$work/observation/initialization.json"
