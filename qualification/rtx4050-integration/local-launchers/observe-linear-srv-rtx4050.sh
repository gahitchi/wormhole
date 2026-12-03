#!/usr/bin/env bash
set -euo pipefail
umask 077
here=$(cd -- "${WORMHOLE_RTX_WORKSPACE:?Set WORMHOLE_RTX_WORKSPACE to the existing private integration directory}" && pwd)
cd "$here/observer-8f0ec38b"
revision=8f0ec38ba8a863ad92d9e51a9fbbeeee1057fcc4
[[ $(git rev-parse HEAD) == "$revision" ]] || { echo "Observer revision mismatch" >&2; exit 1; }
git diff --quiet "$revision" --
exec 9>"$here/../v07-codex-qualify.lock"
flock -n 9 || { echo "Another V07 observation is running" >&2; exit 1; }
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json
unset VK_ICD_FILENAMES WORMHOLE_REQUIRE_CPU
work=$(mktemp -d "$here/title-linear-srv.XXXXXXXX")
echo "V07 result directory: $work/observation"
prime-run python3 -E -B tools/native-vulkan/observe_v07_tuned.py \
    --run "$here/qualification-linear-srv.CK6hDvTD/run" --baseline "$here/../v07-codex-mvp-qualified.gt5nx361" \
    --control "$here/qualification-linear-srv.CK6hDvTD/control" --out "$work/observation" --authorize-initialization || {
    echo "V07 stopped. Local result directory: $work/observation"; exit 1;
}
cat "$work/observation/initialization.json"
