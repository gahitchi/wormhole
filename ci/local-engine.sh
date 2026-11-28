#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Run commands in the private engine with the selected local toolchain.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
engine="$root/engine"
dxc_root="${WORMHOLE_DXC_ROOT:-$HOME/.local/opt/dxc-1.9.2609}"
export XWIN_SDK_ROOT="${XWIN_SDK_ROOT:-$(dirname "$root")/tuxbox-windows-sdk}"
export DXC="${DXC:-$dxc_root/bin/dxc}"
export DXV="${DXV:-$dxc_root/bin/dxv}"
export PATH="$root/.venv/bin:$dxc_root/bin:$PATH"
export LD_LIBRARY_PATH="$dxc_root/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"

require_file() {
    if [[ ! -f "$1" ]]; then
        printf 'Missing %s\n' "$1" >&2
        exit 1
    fi
}
require_exec() {
    if [[ ! -x "$1" || ! -f "$1" ]]; then
        printf 'Missing executable %s\n' "$1" >&2
        exit 1
    fi
}

require_file "$engine/.wormhole-local-manifest.json"
require_file "$engine/build.py"
require_file "$XWIN_SDK_ROOT/sdk/include/um/windows.h"
require_exec "$root/.venv/bin/python"
require_exec "$DXC"
require_exec "$DXV"
cd -- "$engine"
if [[ "${1:-}" == "--doctor" ]]; then
    [[ "$#" == 1 ]] || { echo "Usage: $0 --doctor" >&2; exit 2; }
    printf 'Engine: %s\nSDK: %s\nDXC: %s\nDXV: %s\n' "$engine" "$XWIN_SDK_ROOT" "$DXC" "$DXV"
    "$root/.venv/bin/python" -c 'import pefile; print("pefile:", pefile.__version__)'
    "$DXC" --version
    rustc --version
    cargo --version
    for tool in clang-cl lld-link; do command -v "$tool"; done
    printf 'PASS: local environment preflight (DXV presence only)\n'
    exit 0
fi
if [[ "$#" == 0 ]]; then
    echo "Usage: $0 --doctor | COMMAND [ARGS...]" >&2
    exit 2
fi
if [[ "$1" == python || "$1" == python3 ]]; then
    shift
    exec "$root/.venv/bin/python" "$@"
fi
exec "$@"
