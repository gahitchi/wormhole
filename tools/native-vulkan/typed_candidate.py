#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Read-only validation of the typed V07 CI bundle (not hardware acceptance)."""
import argparse
import hashlib
import json
import pathlib
import re
from check_mvp_exports import verify as native_exports

FILES = frozenset(("native-host", "retail-compute-audit", "d3d12_xs.dll",
    "typed-guest-control.exe", "typed-guest-e2e.exe", "typed-texture-e2e.exe",
    "typed-loader-control.exe", "run-typed-guest-e2e.py", "REVISION", "BUILD-INFO"))
LIMIT = 128 * 1024 * 1024

def require(ok, message):
    if not ok:
        raise RuntimeError(message)

def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()

def verify_bundle(bundle, revision, run_id):
    """Check integrity and claimed provenance; caller verifies both CI jobs."""
    require(isinstance(revision,str) and re.fullmatch(r"[0-9a-f]{40}",revision),
            "full commit required")
    require(isinstance(run_id,str) and re.fullmatch(r"[1-9][0-9]{0,19}",run_id),
            "exact CI run ID required")
    require(bundle.is_dir() and not bundle.is_symlink(),"invalid candidate directory")
    entries={p.name:p for p in bundle.iterdir()}
    require(set(entries)==FILES|{"SHA256SUMS"},"typed candidate inventory mismatch")
    require(all(p.is_file() and not p.is_symlink() and 0<p.stat().st_size<=LIMIT
                for p in entries.values()),"invalid candidate file")
    require(all(entries[n].stat().st_size<=16384 for n in ("REVISION","BUILD-INFO","SHA256SUMS")),
            "candidate metadata exceeds limit")
    checks={}
    for line in entries["SHA256SUMS"].read_text(encoding="ascii").splitlines():
        match=re.fullmatch(r"([0-9a-f]{64}) [ *]([A-Za-z0-9_.-]+)",line)
        require(match is not None,"invalid candidate checksum record")
        digest,name=match.groups()
        require(name in FILES and name not in checks,"unexpected or duplicate checksum entry")
        checks[name]=digest
    require(set(checks)==FILES,"incomplete candidate checksums")
    for name in sorted(FILES):
        require(sha(entries[name])==checks[name],"candidate hash mismatch: "+name)
    require(entries["REVISION"].read_text(encoding="ascii")==revision+"\n","candidate revision mismatch")
    lines=entries["BUILD-INFO"].read_text(encoding="utf-8").splitlines()
    require(len(lines)>=6 and lines[0]=="run_id="+run_id and
            re.fullmatch(r"run_attempt=[1-9][0-9]*",lines[1]) and
            lines[2]=="qualification=software-vulkan-only","candidate build identity mismatch")
    require(lines[3].startswith("rustc 1.85.1 "),"candidate compiler mismatch")
    native_exports(entries["d3d12_xs.dll"],bvh_extension=True)
    return {"format":"wormhole-v07-typed-candidate-v1","backend":"native-vulkan",
            "revision":revision,"run_id":run_id,"qualification":"software-vulkan-only",
            "checksums_sha256":sha(entries["SHA256SUMS"]),"files":checks,
            "hardware_verified":False,"title_execution_verified":False}

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--bundle",type=pathlib.Path,required=True)
    p.add_argument("--revision",required=True)
    p.add_argument("--ci-run",required=True)
    a=p.parse_args()
    print(json.dumps(verify_bundle(a.bundle,a.revision,a.ci_run),indent=2))

if __name__=="__main__":
    main()
