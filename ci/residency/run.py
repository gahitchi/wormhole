#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Host-only residency workload; executes extracted production CPU functions.

No D3D12 calls, GPU allocations, game inputs, or claim of physical residency.
"""
import argparse
import hashlib
from pathlib import Path
import shutil
import subprocess
import tempfile


def exactly_once(text, anchor):
    if text.count(anchor) != 1:
        raise ValueError(f"source anchor not unique: {anchor!r}")
    return text.index(anchor)


def section(text, start, stop):
    a = exactly_once(text, start)
    b = exactly_once(text, stop)
    if a >= b:
        raise ValueError("unexpected source order")
    return text[a:b]


def extract(engine, out):
    src = engine / "runtime/d3d12/src/device/placement"
    inputs = {name: (src / name).read_text() for name in (
        "descriptors.rs", "budget.rs", "mips.rs", "residency.rs")}
    for name in inputs:
        print("SOURCE_SHA256", name, hashlib.sha256((src / name).read_bytes()).hexdigest(), flush=True)

    # Same generic host extraction as ci/test-descriptor-gather.sh. Only
    # the COM-only heap constructor and Windows import are removed.
    desc = inputs["descriptors.rs"]
    windows = "use windows::Win32::Graphics::Direct3D12::*;\n"
    exactly_once(desc, windows)
    desc = desc.replace(windows, "")
    omitted = section(desc, "    pub(crate) fn heap(\n", "    pub(crate) fn copy(\n")
    if "GetCPUDescriptorHandleForHeapStart()" not in omitted:
        raise ValueError("unexpected COM-only constructor")
    desc = desc.replace(omitted, "")
    test_decl = '#[cfg(test)]\n#[path = "../../tests/device/placement/descriptors.rs"]\nmod tests;\n'
    exactly_once(desc, test_decl)
    desc = desc.replace(test_decl, "")
    if "D3D12_" in desc or "windows::" in desc:
        raise ValueError("descriptor extraction still depends on Windows")
    (out / "descriptors.rs").write_text(desc)

    # Keep the actual spill decision. The host flags shim in the harness
    # represents only the three bits used by this function, not the ABI.
    room = section(inputs["budget.rs"], "pub(super) struct Room(", "/// One device's view")
    (out / "budget.rs").write_text("use super::flags::*;\n" + room)
    mip = section(inputs["mips.rs"], "pub(super) fn first_held(", "/// The first level of")
    (out / "mips.rs").write_text(mip)

    # Execute the attribution classification from patch 0010 without the
    # logging method. Use the same enum variants and exact add() body.
    s = inputs["residency.rs"]
    a = exactly_once(s, "pub(super) enum Place {")
    b = s.index("\n}", a) + 2
    place = s[a:b]
    attrs = section(s, "#[derive(Default)]\nstruct Attribution {", "    fn report(&self, origin: &str)")
    (out / "attribution.rs").write_text(place + "\n" + attrs + "}\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    parser.add_argument("--rustc", default="rustc")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="wormhole-residency-") as tmp:
        out = Path(tmp)
        extract(args.engine.resolve(), out)
        shutil.copyfile(Path(__file__).with_name("residency-workload.rs"), out / "harness.rs")
        exe = out / "workload"
        subprocess.run([args.rustc, "--edition=2024", "--test", "-O",
                        str(out / "harness.rs"), "-o", str(exe)], check=True)
        subprocess.run([str(exe), "--nocapture", "--test-threads=1"], check=True)


if __name__ == "__main__":
    main()
