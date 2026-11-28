#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Materialize only previously refused requests recovered by a pinned candidate."""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import sys

REF = "a6e70a315e90f09bd7280cad437eb5b37b91db76e2e8d9ec7db3b3d1419e8065"
EXPECTED = {"baseline": "21a4a3a914d0c679180693bb70fc2a26d23e226cbdefff7f9e292776751fcb7f",
            "candidate": "e5c380ca1d35baf5276516ad4c7015574d82bc7a3ee0a7a0083187e15baadbd8",
            "dxc": "3dfc856b76291ffc7e45e21fd37ab80e85b34101de76a03253df6608785c92a0",
            "dxv": "33778294d67143d9f81526f4759c66d5a67a95ea9873448ef3595650a643cbd3"}

def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()

def regular(path):
    return stat.S_ISREG(path.lstat().st_mode)

def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("archive", "reference-cache", "selection", "comparison", "compiler", "output"):
        p.add_argument("--"+name, type=Path, required=True)
    a = p.parse_args()
    os.umask(0o077)
    root = Path(__file__).resolve().parents[2] / "engine"
    sys.path.insert(0,str(root))
    from project_tuxbox.runtime_shaders import (
        REQUEST_PATTERNS, snapshot_compiler_cache, compile_request, ShaderRefused
    )
    from project_tuxbox.shader_blob import exact_marker, bounded_shader
    comparison = json.loads(a.comparison.read_text())
    if (comparison.get("tool_sha256") != EXPECTED or comparison.get("requests") != 16
            or comparison.get("recovered") != 3 or comparison.get("inconclusive") != 0
            or comparison.get("before") != {"compiled":0,"refused":16,"failed":0}
            or comparison.get("after") != {"compiled":3,"refused":13,"failed":0}):
        p.error("accepted comparison mismatch")
    selection = json.loads(a.selection.read_text())
    names = selection.get("requests", [])
    if (selection.get("schema") != 1 or len(names) != 16 or len(set(names)) != 16
            or any(not isinstance(n,str) or not any(
                n.endswith(ext) and re.fullmatch(pattern, n[:-len(ext)])
                for ext,pattern in REQUEST_PATTERNS.items()) for n in names)):
        p.error("invalid exact selection")
    reference = a.reference_cache.resolve()
    archive, out = a.archive.resolve(), a.output.resolve()
    if (reference.name != REF or not reference.is_dir() or not archive.is_dir()
            or out.exists() or any(out.is_relative_to(x) for x in (reference,archive,root))
            or sha(a.compiler) != EXPECTED["candidate"]):
        p.error("input identity or output location mismatch")
    for n in names:
        key = Path(n).stem
        if not exact_marker(reference/(key+".unsupported"), key.encode("ascii")):
            p.error("selected request not explicitly refused in reference cache")
    out.mkdir(parents=True, mode=0o700)
    os.environ["TUXBOX_XSHADER"] = str(a.compiler.resolve())
    tools, cache = snapshot_compiler_cache(out/"xshader", out/"compiler-cache")
    expected = [EXPECTED[k] for k in ("candidate","dxc","dxv")]
    if [sha(Path(t)) for t in tools] != expected or cache.name == REF:
        p.error("snapshot toolchain mismatch")
    pack = out/"pack"
    pack.mkdir(mode=0o700)
    counts = Counter()
    private = {}
    for n in sorted(names):
        source = archive/n
        key = source.stem
        try:
            # Compile the exact digest-bound request in a fresh namespace.
            # compile_request verifies all inputs and DXV validates new output.
            compile_request(source,key,tools,cache,None)
        except ShaderRefused:
            counts["refused"] += 1
            continue
        cso, stamp = cache/(key+".cso"), cache/(key+".sha256")
        if not cso.is_file() or not stamp.is_file():
            raise SystemExit("STOP: variant-only or missing exact-key output")
        if not regular(cso) or not regular(stamp):
            raise SystemExit("STOP: non-regular recovery output")
        data = bounded_shader(cso)
        digest = hashlib.sha256(data).hexdigest()
        if not exact_marker(stamp,digest.encode("ascii")):
            raise SystemExit("STOP: output checksum mismatch")
        if exact_marker(cache/(key+".unsupported"),key.encode("ascii")):
            raise SystemExit("STOP: contradictory candidate refusal")
        # No unvalidated variants or refusal markers are exposed to the provider.
        (pack/cso.name).write_bytes(data)
        (pack/stamp.name).write_text(digest,encoding="ascii")
        private[key] = {"sha256":digest,"bytes":len(data)}
        counts["compiled"] += 1
    if counts != {"compiled":3,"refused":13}:
        raise SystemExit("STOP: recovered count differs from accepted comparison")
    if [sha(Path(t)) for t in tools] != expected:
        raise SystemExit("STOP: tools changed during preparation")
    report = {"scope":"CPU-validated exact-key recovery pack; no GPU or title claim",
              "reference_fingerprint":REF,"candidate_fingerprint":cache.name,
              "tool_sha256":dict(zip(("candidate","dxc","dxv"),expected)),
              "requests":16,"compiled":3,"refused":13,"pack_bytes":sum(v["bytes"] for v in private.values()),
              "passed":True}
    (out/"private-manifest.json").write_text(json.dumps(private,indent=2)+"\n")
    (out/"report.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report,indent=2))

if __name__ == "__main__":
    main()
