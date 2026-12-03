#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Plan an exact XMem export-forwarding contract without loading any PE.
The plan is metadata only, not a production DLL or a lifetime guarantee.
"""
import argparse
import hashlib
import json
import pathlib
import re
from production_overlay import xmem_exports
from reconcile_mvp_dependencies import ACCEPTED_XMEM
from check_mvp_exports import exports

EXTENSIONS = {
    "WormholeAcquireVirtualDwordLeaseV1":4096,
    "WormholeReleaseVirtualDwordLeaseV1":4097,
    "WormholePublishVirtualDwordV1":4098,
}
MODULE = "wh_actual_xmem"
NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")

def plan(mapping):
    if not mapping or mapping.get("XMemVirtualAlloc") != 35:
        raise ValueError("unreviewed allocation export")
    if len(set(mapping.values())) != len(mapping):
        raise ValueError("aliased ordinal requires explicit linker qualification")
    if any(not NAME.fullmatch(name) or type(ordinal) is not int or
           not 1 <= ordinal <= 65535 for name, ordinal in mapping.items()):
        raise ValueError("unsupported export name or ordinal")
    if mapping.keys() & EXTENSIONS.keys() or set(mapping.values()) & set(EXTENSIONS.values()):
        raise ValueError("extension collision")
    # Keep every original named and ordinal entry. Only the exact allocator
    # entry is a prospective wrapper; all others are transparent forwarders.
    rows = []
    for name, ordinal in sorted(mapping.items(), key=lambda item:item[1]):
        rows.append({"name":name,"ordinal":ordinal,
                     "kind":"reviewed_wrapper" if name=="XMemVirtualAlloc" else "forward",
                     "target":name if name=="XMemVirtualAlloc" else MODULE+"."+name})
    rows.extend({"name":n,"ordinal":o,"kind":"optional_lease","target":n}
                for n,o in EXTENSIONS.items())
    return {"scope":"export_contract_plan_only",
            "source_sha256":ACCEPTED_XMEM,"original_exports":len(mapping),
            "entries":rows,"mutation_coverage_verified":False,
            "production_authorized":False}

def verify_map(mapping, candidate):
    expected = {**mapping,**EXTENSIONS}
    if candidate != expected:
        raise ValueError("candidate named/ordinal export mismatch")

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--xmem",type=pathlib.Path,required=True)
    p.add_argument("--candidate",type=pathlib.Path,
                   help="Optional separately built candidate; checks export map only")
    p.add_argument("--out",type=pathlib.Path,required=True)
    a=p.parse_args()
    mapping=xmem_exports(a.xmem)
    result=plan(mapping)
    if a.candidate:
        if not a.candidate.is_file() or a.candidate.is_symlink() or not 0<a.candidate.stat().st_size<=64*1024*1024:
            raise ValueError("invalid candidate")
        data=a.candidate.read_bytes()
        verify_map(mapping,exports(data,reference=True))
        result["candidate_export_map_verified"]=True
        result["candidate_sha256"]=hashlib.sha256(data).hexdigest()
    else:
        result["candidate_export_map_verified"]=False
    with a.out.open("x",encoding="utf-8") as f:
        json.dump(result,f,indent=2)
        f.write("\n")
    print("V07 XMEM EXPORT PLAN PASS original={} optional={} production_authorized=0".format(len(mapping),len(EXTENSIONS)))
    for row in result["entries"]:
        print("{ordinal:5} {name} {kind}".format(**row))

if __name__=="__main__":
    main()
