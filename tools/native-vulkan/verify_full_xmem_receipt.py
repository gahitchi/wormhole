#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Verify the exact isolated full-bridge hardware receipt; never launch a PE."""
import argparse
import hashlib
import json
import pathlib
from stage_xmem_http_dependency import inspect,COOPERATIVE_HTTP_SHA256
from check_mvp_exports import exports
from build_cooperative_xmem_bridge import render

ROOT=pathlib.Path(__file__).resolve().parents[2]
RECEIPT=ROOT/"qualification/rtx4050-integration/2b3c4bc-full-xmem-hardware.json"
EXPECTED_REV="2b3c4bc04cfb97472f0705bb87989a9ff2293576"
FILES={
    "forwarder/xmem.dll","forwarder/wh_actual_xmem.dll","forwarder/tuxbox_xhttp.dll",
    "forwarder/bridge.def","forwarder/bridge-original-exports.h","forwarder/bridge-probe.exe",
    "forwarder-probe.log","import-thunks-probe.log","qualification.log","result/guest.log","result/host.log",
    "forwarder/d3d12_xs.dll","forwarder/control.exe",
}

def digest(p):
    if not p.is_file() or p.is_symlink() or not 0<p.stat().st_size<=64*1024*1024:
        raise ValueError("invalid receipt artifact: "+str(p))
    with p.open("rb") as f:
        return hashlib.file_digest(f,"sha256").hexdigest()

def verify_hashes(root, hashes):
    if set(hashes)!=FILES:
        raise ValueError("receipt inventory mismatch")
    if not root.is_dir() or root.is_symlink():
        raise ValueError("invalid receipt directory")
    for name in sorted(FILES):
        p=root/name
        if any(parent.is_symlink() for parent in p.parents if parent!=root and root in parent.parents):
            raise ValueError("symlinked receipt directory")
        if digest(p)!=hashes[name]:
            raise ValueError("receipt artifact changed: "+name)

def verify(root):
    r=json.loads(RECEIPT.read_text())
    if (r.get("guest_revision")!=EXPECTED_REV or r.get("passed") is not True or
        r.get("production_authorized") is not False or r.get("title_started") is not False or
        r.get("production_mutation_coverage_verified") is not False or
        r.get("selected_gpu_transport")!="forwarder"):
        raise ValueError("unexpected hardware receipt scope")
    verify_hashes(root,r["sha256"])
    stage=root/"forwarder"
    original=stage/"wh_actual_xmem.dll"
    http=stage/"tuxbox_xhttp.dll"
    # inspect() accepts the original bytes under their renamed local filename.
    info=inspect(original,http)
    if info["http_sha256"]!=COOPERATIVE_HTTP_SHA256 or info["http_export_ordinal"]!=8:
        raise ValueError("HTTP dependency identity changed")
    mapping=exports(original.read_bytes(),reference=True)
    _,_,expected=render(mapping)
    targets={}
    if exports((stage/"xmem.dll").read_bytes(),reference=True,forwarders=targets)!=expected:
        raise ValueError("bridge export contract changed")
    if targets!={n:"wh_actual_xmem."+n for n in mapping if n!="XMemVirtualAlloc"}:
        raise ValueError("bridge forwarding contract changed")
    # Bind the original logs and subsequently recorded fixture binary identities.
    # This is not a new execution or independent build provenance proof.
    return {"scope":"isolated_hardware_receipt_reverified",
        "guest_revision":EXPECTED_REV,"transport":"forwarder","exports":len(expected),
        "verified_artifacts":len(FILES),"gpu_fixture_binary_identity_recorded":True,
        "production_authorized":False,"mutation_coverage_verified":False}

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--run",type=pathlib.Path,required=True)
    a=p.parse_args()
    print("V07 FULL XMEM RECEIPT PASS "+json.dumps(verify(a.run.absolute()),sort_keys=True))

if __name__=="__main__":
    main()
