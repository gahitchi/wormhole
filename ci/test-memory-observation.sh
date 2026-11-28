#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
set -euo pipefail
candidate="${1:?pass candidate output directory}"
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
python3 - "$candidate" "$scratch" <<'PY'
import sys
from pathlib import Path
candidate, scratch = map(Path, sys.argv[1:])
source = (candidate / "after/runtime/d3d12/src/diagnostics.rs").read_text()
start = "// BEGIN WORMHOLE MEMORY OBSERVATION"
end = "// END WORMHOLE MEMORY OBSERVATION"
assert source.count(start) == source.count(end) == 1
body = source.split(start,1)[1].split(end,1)[0]
(scratch/"harness.rs").write_text("mod diagnostics {\nfn log(_: &str) {}\n" + body + "\n}\n")
PY
rustc --edition=2021 --test "$scratch/harness.rs" -o "$scratch/test"
"$scratch/test"
