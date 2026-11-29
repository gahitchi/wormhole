#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Execute the candidate's actual interval index and alias predicate on the host."""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("engine", type=Path)
a = p.parse_args()
src = a.engine / "runtime/d3d12/src/device/placement/pending.rs"
text = src.read_text()
anchor = '#[cfg(test)]\n#[path = "../../tests/device/placement/pending.rs"]\nmod tests;'
if text.count(anchor) != 1 or "pub(super) fn any_write_alias" not in text:
    raise ValueError("expected 0012 candidate")
with tempfile.TemporaryDirectory(prefix="wormhole-alias-") as tmp:
    root = Path(tmp)
    (root / "pending.rs").write_text(text.replace(anchor, ""))
    shutil.copyfile(Path(__file__).with_name("alias-index.rs"), root / "harness.rs")
    exe = root / "alias-test"
    subprocess.run(["rustc", "--edition=2024", "-O", "--test",
                    str(root / "harness.rs"), "-o", str(exe)], check=True)
    subprocess.run([str(exe), "--nocapture", "--test-threads=1"], check=True)
