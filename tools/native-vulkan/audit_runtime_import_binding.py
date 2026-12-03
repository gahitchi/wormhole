#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Read-only static import binding audit of an existing local observation.

Compare named and ordinal imports to the reviewed provider inventories.
No private interface discovery, vendor invocation, remapping, or launch.
Only aggregate counts are emitted; application bytes and paths stay local.
"""
import argparse
import collections
import hashlib
import json
import mmap
from pathlib import Path

from audit_mvp_imports import imports
from v07_runtime_control import EXPORTS, INTEGRATED_SHA256

VENDOR = {"InitializeApiImpl":2,"InitializeApiImplEx":3,"QueryApiImpl":5,
          "UninitializeApiImpl":6,"XErrorReport":7}
NAME = "xgameruntime.dll"
OBSERVATION_REV = "86a97ef69f38dcfbec14d310b74b3c16b2e543a3"
BUNDLE_REV = "4ce3d90e9bdb5516db1c28b7ba73e846a9a1eebe"
SUPERVISION_HASH = "9b6d83a88b767dece19a99d7c07760607a6fb4c8d134dab0e030c13eeb4bb188"

def digest(path):
    h=hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda:f.read(1024*1024),b""):
            h.update(chunk)
    return h.hexdigest()

def classify(records):
    counts=collections.Counter()
    reverse={v:k for k,v in EXPORTS.items()}
    for record in records:
        if record["dll"].casefold()!=NAME: continue
        counts["delay_imports" if record["delay"] else "normal_imports"]+=1
        if "ordinal" in record:
            counts["ordinal_imports"]+=1
            name=reverse.get(record["ordinal"])
            if name is None:
                counts["unreviewed_ordinal_imports"]+=1
            elif VENDOR.get(name)!=record["ordinal"]:
                counts["ordinal_semantic_mismatches"]+=1
            else:
                counts["ordinal_inventory_matches"]+=1
        else:
            counts["named_imports"]+=1
            if record["name"] in EXPORTS and record["name"] in VENDOR:
                counts["named_inventory_matches"]+=1
            else:
                counts["unreviewed_named_imports"]+=1
    return counts

def read_json(path,limit=4*1024*1024):
    if path.is_symlink() or not path.is_file() or not 0<path.stat().st_size<=limit:
        raise ValueError("invalid receipt extent")
    return json.loads(path.read_text(encoding="utf-8"))

def audit(run):
    run=run.resolve(strict=True)
    prior=read_json(run/"initialization.json")
    sup=run/"execution/supervision.json"
    if (prior.get("revision")!=OBSERVATION_REV
            or prior.get("accepted_bundle_revision")!=BUNDLE_REV
            or prior.get("runtime_control_sha256")!=INTEGRATED_SHA256
            or prior.get("supervision_sha256")!=SUPERVISION_HASH
            or prior.get("guest_started") is not True
            or prior.get("runtime_service_emulation") is not False
            or digest(sup)!=SUPERVISION_HASH):
        raise ValueError("unexpected prior observation identity")
    cfg=read_json(run/"private-config.json")
    records=cfg["layout"]
    hashes=cfg["hashes"]
    if not 1<=len(hashes)<=64 or not 1<=len(records)<=256:
        raise ValueError("unexpected accepted module inventory")
    by_name={}
    for rec in records:
        key=rec["name"].casefold()
        if key in by_name or Path(rec["name"]).name!=rec["name"]:
            raise ValueError("ambiguous inventory")
        by_name[key]=rec
    if hashes.get(NAME)!=INTEGRATED_SHA256:
        raise ValueError("unexpected admitted runtime")
    counts=collections.Counter()
    scanned=0
    for name,expected in sorted(hashes.items()):
        rec=by_name.get(name.casefold())
        if rec is None or rec["kind"] not in ("file","provider"):
            raise ValueError("invalid module record")
        path=Path(rec["source"])
        if path.is_symlink() or not path.is_file():
            raise ValueError("module unavailable")
        s=path.stat()
        if ((s.st_dev,s.st_ino,s.st_size,s.st_mtime_ns)!=
                (rec["device"],rec["inode"],rec["size"],rec["mtime_ns"])):
            raise ValueError("accepted module identity changed")
        if not 0<s.st_size<=2*1024**3 or digest(path)!=expected:
            raise ValueError("accepted module extent or digest changed")
        with path.open("rb") as f,mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ) as data:
            # Include delay imports but do not inspect instructions or strings
            # beyond the standard PE import table.
            counts.update(classify(imports(data,targets={NAME})))
        if digest(path)!=expected:
            raise ValueError("module changed during inspection")
        scanned+=1
    keys=("normal_imports","delay_imports","named_imports","ordinal_imports",
          "named_inventory_matches","ordinal_inventory_matches",
          "ordinal_semantic_mismatches","unreviewed_ordinal_imports","unreviewed_named_imports")
    return {"scope":"read_only_runtime_import_binding_audit",
            "modules_scanned":scanned,**{k:counts[k] for k in keys},
            "dynamic_lookup_verified":False,"console_abi_verified":False,
            "service_interoperability_verified":False,
            "title_provider_admitted":False,"title_execution_verified":False}

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--observation",type=Path,required=True)
    args=parser.parse_args()
    print(json.dumps(audit(args.observation),indent=2,sort_keys=True))

if __name__=="__main__": main()
