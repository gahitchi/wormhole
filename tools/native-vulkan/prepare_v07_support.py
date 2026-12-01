#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""V07B: reconcile the six explicitly selected local support providers.

Reuse the accepted native bundle and V07A receipt; do not execute any PE.
The support providers are never uploaded, copied into the installation,
or selected by modification time. A clean static closure is not runtime proof.
"""
import argparse
import json
import pathlib
import tempfile

import mvp_runtime as mvp
import prepare_v07 as v07
import production_launch as production
import launch_supervisor as supervisor
from check_mvp_exports import exports

PREPARATION="3eff1c9008ea227838e7f6f6024168bbb65871ff"
SUPPORT={
    "acphal.dll":("acphal/AcpHal.dll","dd145ad8d2d1b5c608c9ad62ac5383f637d42fdee2639846606516be41675076"),
    "chad.dll":("xapu/chad.dll","d3de772d327a5acb91cd34b73735629ca5063380d812f7a87f5cab705d294a5c"),
    "gameinput.dll":("gameinput/GameInput.dll","13fa79365f9c3729c7470822f12f7cd9a69e1bca11c85537854f824fd7f4abc2"),
    "xapu.dll":("xapu/xapu.dll","c41255fbcd78a4b5f20138497e6bcc45488cc5d2b7e86208540a13eea42d0822"),
    "xcrdapi.dll":("xcrdapi/xcrdapi.dll","b4296d6468c0f4a4cbb1e60076b6487375ea864c3b3b1cec3cd81967838dd5ae"),
    "xg_xs.dll":("xg-provider/xg_xs.dll","7fb3a68a7b99ec3445fd06c00828d101b208574c0061d4d190e342e2d044a078"),
}
FORMAT="wormhole-v07-support-v1"

def select_support(root,records):
    """Return additional mount records and reviewed export maps."""
    names={r["name"].casefold() for r in records}
    additions=[];maps={};hashes={}
    for name,(relative,expected) in sorted(SUPPORT.items()):
        mvp.require(name not in names,"support provider collides with existing entry: "+name)
        p=production.resolved_file(root/relative)
        mvp.require(root in p.parents,"support provider escaped selected root")
        mvp.require(0<p.stat().st_size<=64*1024*1024,"support DLL size outside reviewed range")
        v07.require_hash(p,expected)
        data=p.read_bytes()
        import hashlib
        mvp.require(hashlib.sha256(data).hexdigest()==expected,"support DLL changed during read")
        maps[name]=exports(data,reference=True)
        s=p.stat()
        additions.append({"name":name,"source":str(p),"kind":"provider","device":s.st_dev,
                          "inode":s.st_ino,"size":s.st_size,"mtime_ns":s.st_mtime_ns})
        hashes[name]=expected
    return additions,maps,hashes

def accepted_preparation(path,run):
    p=json.loads(path.read_text())
    mvp.require(p.get("format")==v07.FORMAT and p.get("revision")==PREPARATION
                and p.get("passed") is True and p.get("phase")=="complete"
                and p.get("accepted_bundle_revision")==v07.ACCEPTED
                and p.get("device")==v07.DEVICE and p.get("dynamic_present") is True
                and p.get("title_execution_authorized") is False
                and p.get("title_execution_verified") is False
                and p.get("actual_xmem_transfer_verified") is False,"V07A receipt mismatch")
    plan,bundle,compiler,providers=v07.verify_baseline(run)
    entry=production.resolved_file(p["entry"])
    mvp.require(any(x["path"]==str(entry) and x["sha256"]==p["entry_sha256"]
                    for x in plan["modules"]),"entry not in accepted inventory")
    records,replaced=v07.build_layout(entry.parent,entry,providers)
    mvp.require(records==p["layout"] and replaced==p["replaced_names"],"accepted layout changed")
    hashes=p["dependencies"]["module_hashes"]
    mvp.require(set(hashes)<=set(r["name"] for r in records),"invalid prior module inventory")
    for r in records:
        if r["name"] in hashes:
            v07.require_hash(pathlib.Path(r["source"]),hashes[r["name"]])
    for name,expected in p["provider_hashes"].items():
        v07.require_hash(providers/name,expected)
    cap=p["capacity_profile"]
    expected=mvp.capacity_profile(4096,3072,2048,512,False)
    mvp.require(cap==expected,"unexpected V07A capacity")
    return p,entry,records,providers,bundle,compiler

def prepare(a):
    mvp.check_revision(a.revision)
    run=a.accepted_run.resolve(strict=True)
    prior=production.resolved_file(a.preparation)
    root=a.support_root.resolve(strict=True)
    out=a.out.resolve()
    p,entry,records,providers,bundle,compiler=accepted_preparation(prior,run)
    for path in (root,run,entry.parent,bundle,compiler,mvp.ROOT,prior.parent):
        mvp.require(out!=path and path not in out.parents and out not in path.parents,"output overlaps input")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    report={"format":FORMAT,"revision":a.revision,"passed":False,"phase":"support_selection",
            "preparation_sha256":supervisor.digest(prior),"accepted_bundle_revision":v07.ACCEPTED,
            "device":v07.DEVICE,"capacity_profile":p["capacity_profile"],
            "title_execution_authorized":False,"title_execution_verified":False,
            "actual_xmem_transfer_verified":False}
    try:
        extra,maps,hashes=select_support(root,records)
        records=records+extra
        report.update(layout=records,support_hashes=hashes)
        report["phase"]="dependency_closure"
        deps=v07.dependency_inventory(records,entry,providers,support_exports=maps)
        report["dependencies"]=deps
        mvp.require(set(SUPPORT)<=set(deps["module_hashes"]),"not all selected support providers reached")
        mvp.require(not set(SUPPORT).intersection(deps["external_unresolved_at_static_stage"]),
                    "selected support provider remained external")
        for name,expected in hashes.items():
            mvp.require(deps["module_hashes"].get(name)==expected,"support module identity changed")
        for name,expected in p["dependencies"]["module_hashes"].items():
            mvp.require(deps["module_hashes"].get(name)==expected,"accepted module identity changed")
        report["phase"]="private_mount"
        with tempfile.TemporaryDirectory(prefix="mount-",dir=out) as tmp:
            v07.verify_mount(pathlib.Path(tmp),records,entry,p["entry_sha256"],
                             p["provider_hashes"]|hashes,deps["module_hashes"])
        report["phase"]="postcheck"
        for r in records:
            if r["name"] in deps["module_hashes"]:
                v07.require_hash(pathlib.Path(r["source"]),deps["module_hashes"][r["name"]])
        mvp.require(supervisor.digest(prior)==report["preparation_sha256"],"prior receipt changed")
        report["passed"]=True;report["phase"]="complete"
    except (Exception,KeyboardInterrupt) as exc:
        report["failure"]=str(exc)[:1024];raise
    finally:
        supervisor.atomic_json(out/"support.json",report)
    print(json.dumps({"passed":True,"support_providers":len(hashes),"staged_entries":len(records),
                      "reachable_modules":len(deps["modules"]),
                      "external_unresolved_at_static_stage":deps["external_unresolved_at_static_stage"],
                      "title_execution_verified":False},indent=2))
    print("V07 SUPPORT PASS providers=6 application_execution=0")

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for key in ("accepted-run","preparation","support-root","out"):
        parser.add_argument("--"+key,type=pathlib.Path,required=True)
    parser.add_argument("--revision",required=True)
    prepare(parser.parse_args())

if __name__=="__main__":
    main()
