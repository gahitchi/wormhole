#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Inspect and privately stage the observed XMem HTTP forwarder dependency.
Metadata and hashes only; no runtime qualification or production activation.
"""
import argparse
import hashlib
import json
import pathlib
import shutil
from check_mvp_exports import exports
from audit_mvp_imports import imports
from production_overlay import xmem_exports
from reconcile_mvp_dependencies import ACCEPTED_XMEM

TARGET="tuxbox_xhttp.XbSetWinHttpHooks"
COOPERATIVE_HTTP_SHA256="e4cde1599338c305ff25979212603e91365fb780896db78b9e2aa090e70ed51d"
def inspect(xmem, http):
    xmem_exports(xmem)
    original=xmem.read_bytes()
    if hashlib.sha256(original).hexdigest()!=ACCEPTED_XMEM:
        raise ValueError("original XMem changed")
    targets={}
    mapping=exports(original,reference=True,forwarders=targets)
    if mapping.get("XMemSetWinHttpHooks")!=33 or targets!={"XMemSetWinHttpHooks":TARGET}:
        raise ValueError("unexpected XMem forwarding closure")
    if http.name.lower()!="tuxbox_xhttp.dll" or not http.is_file() or http.is_symlink() or not 0<http.stat().st_size<=64*1024*1024:
        raise ValueError("invalid local HTTP dependency")
    data=http.read_bytes()
    forwarded={}
    symbols=exports(data,reference=True,forwarders=forwarded)
    if "XbSetWinHttpHooks" not in symbols or "XbSetWinHttpHooks" in forwarded:
        raise ValueError("HTTP target missing or further forwarded")
    return {"scope":"actual_xmem_http_dependency_metadata_only",
        "xmem_sha256":ACCEPTED_XMEM,"forwarder":TARGET,
        "http_sha256":hashlib.sha256(data).hexdigest(),
        "http_export_ordinal":symbols["XbSetWinHttpHooks"],
        "http_import_dlls":sorted({r["dll"] for r in imports(data,targets=None)}),
        "runtime_verified":False,"production_authorized":False}

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--xmem",type=pathlib.Path,required=True)
    p.add_argument("--http",type=pathlib.Path,required=True)
    p.add_argument("--bridge",type=pathlib.Path,required=True)
    p.add_argument("--require-qualified-http",action="store_true",help="Require the HTTP binary used in the isolated successful RTX control")
    a=p.parse_args()
    receipt=inspect(a.xmem,a.http)
    if a.require_qualified_http and receipt["http_sha256"]!=COOPERATIVE_HTTP_SHA256:
        raise ValueError("HTTP dependency differs from the cooperative hardware receipt")
    if not a.bridge.is_dir() or a.bridge.is_symlink():
        raise ValueError("invalid bridge directory")
    actual=a.bridge/"wh_actual_xmem.dll"
    if not actual.is_file() or actual.is_symlink() or hashlib.sha256(actual.read_bytes()).hexdigest()!=ACCEPTED_XMEM:
        raise ValueError("bridge original XMem mismatch")
    target=a.bridge/"tuxbox_xhttp.dll"
    with a.http.open("rb") as src,target.open("xb") as dst:
        shutil.copyfileobj(src,dst)
    if hashlib.sha256(target.read_bytes()).hexdigest()!=receipt["http_sha256"]:
        raise ValueError("copied dependency changed")
    with (a.bridge/"http-dependency-receipt.json").open("x") as f:
        json.dump(receipt,f,indent=2);f.write("\n")
    print("V07 XMEM HTTP DEPENDENCY METADATA PASS "+json.dumps(receipt,sort_keys=True))

if __name__=="__main__":
    main()
