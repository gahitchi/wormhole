#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""V07 read-only initialization preparation using the accepted Step 4 bundle.

No application is executed. A disposable mount namespace verifies the
actual provider overlay and asset paths without copying the installation.
"""
import argparse
import json
import mmap
import os
import pathlib
import re
import shutil
import stat
import subprocess
import sys
import tempfile

import mvp_runtime as mvp
import production_launch as production
import production_overlay as overlay
import launch_supervisor as supervisor
from audit_mvp_imports import imports

ACCEPTED="c49e1a11d5f6ca932eb9b8d6bbe31e0b909404a3"
INTEGRATED="6c345e8d602e1c1c0c8d30d3bbe8edcab0d8829ef765371002923b5b86eeab21"
SUPERVISION="c85ca164695f8b4fc01ffc2ed8d2d0ad7d4eb8cd12d5320e229b0b56b94ba2d2"
PROBE="829e06277e9f0bdadf4145aff767407374d2cc8365da0da8ef4439535dfb010e"
PLAN="3cb3fa594583f84f55963c0853b0b3844df6b6f21d22365c615ab8c32f7200f8"
DEVICE="10de:28e1"
CONFLICTS={"d3d12_xs_native.dll","d3d12.dll","dxgi.dll"}
FORMAT="wormhole-v07-preparation-v1"

def require_hash(path,expected):
    mvp.require(path.is_file() and not path.is_symlink() and supervisor.digest(path)==expected,
                "accepted receipt identity mismatch: "+path.name)

def verify_baseline(run):
    summary=json.loads((run/"summary.json").read_text())
    mvp.require(summary.get("passed") is True and summary.get("scope")=="consolidated_launch_qualification"
                and summary.get("revision")==ACCEPTED and summary.get("device")==DEVICE
                and summary.get("software") is False and summary.get("dynamic_present") is True
                and summary.get("receipt_sha256")==INTEGRATED and summary.get("supervision_sha256")==SUPERVISION
                and summary.get("production_probe_sha256")==PROBE
                and summary.get("title_execution_authorized") is False
                and summary.get("title_execution_verified") is False
                and summary.get("actual_xmem_transfer_verified") is False,"Step 4 acceptance summary mismatch")
    integrated=run/"execution/receipt.json"
    supervised=run/"execution/execution/supervision.json"
    probe=run/"production-probe/receipt.json"
    plan_dir=run/"production-plan"
    for path,sha in ((integrated,INTEGRATED),(supervised,SUPERVISION),(probe,PROBE),(plan_dir/"plan.json",PLAN)):
        require_hash(path,sha)
    ir=json.loads(integrated.read_text());pr=json.loads(probe.read_text())
    mvp.require(ir.get("passed") is True and ir.get("revision")==ACCEPTED and
                ir.get("supervision_sha256")==SUPERVISION and ir.get("synthetic_xmem_sha256")
                and pr.get("passed") is True and pr.get("actual_xmem_loaded") is True
                and pr.get("actual_xmem_transfer_verified") is False
                and pr.get("plan_sha256")==PLAN,"accepted receipt contract mismatch")
    require_hash(run/"production-probe/execution/supervision.json",pr["supervision_sha256"])
    plan,bundle,source=production.verify_plan(plan_dir,accepted_revision=ACCEPTED)
    mvp.require(bundle==run/"bundle" and plan["device"]==DEVICE and not plan["software"],
                "accepted bundle location or device mismatch")
    mvp.require(ir.get("manifest_sha256")==mvp.sha(bundle/"manifest.json"),"accepted bundle manifest mismatch")
    return plan,bundle,source,plan_dir/"providers"

def build_layout(root,entry,providers):
    """Top-level mount plan. No recursive copy, no executable invocation."""
    root=root.resolve(strict=True)
    mvp.require(root.is_dir() and entry.parent==root and entry.is_file() and not entry.is_symlink(),
                "entry must be a regular file directly in the application root")
    records=[];seen=set();replaced=[]
    children=sorted(root.iterdir(),key=lambda p:p.name.casefold())
    mvp.require(len(children)<=1024,"top-level layout exceeds bounded mount inventory")
    for p in children:
        n=p.name;key=n.casefold()
        mvp.require(key not in seen,"case-insensitive layout collision")
        seen.add(key)
        mvp.require(not any(ord(c)<32 or c in '\\:' for c in n),"unsupported application filename")
        mvp.require(not p.is_symlink(),"top-level symlink needs explicit review")
        if key in CONFLICTS:
            raise RuntimeError("unreviewed graphics provider collision: "+key)
        if key in overlay.FILES:
            mvp.require(p.is_file(),"provider collision is not a regular file")
            replaced.append(n);continue
        s=p.stat()
        mvp.require(stat.S_ISREG(s.st_mode) or stat.S_ISDIR(s.st_mode),"unsupported application entry")
        records.append({"name":n,"source":str(p),"kind":"directory" if p.is_dir() else "file",
                        "device":s.st_dev,"inode":s.st_ino,"size":s.st_size,"mtime_ns":s.st_mtime_ns})
    for n in sorted(overlay.FILES):
        p=providers/n
        mvp.require(p.is_file() and not p.is_symlink(),"verified provider missing")
        s=p.stat()
        records.append({"name":n,"source":str(p),"kind":"provider","device":s.st_dev,
                        "inode":s.st_ino,"size":s.st_size,"mtime_ns":s.st_mtime_ns})
    mvp.require(any(r["name"]==entry.name and r["kind"]=="file" for r in records),"entry absent from layout")
    return records,replaced

def dependency_inventory(records,entry,providers,*,support_exports=None):
    """Bounded AMD64 PE static closure through staged top-level DLLs.
    External imports are not declared missing: Wine/system resolution,
    forwarders, delayed loading and dynamic lookups need runtime evidence.
    """
    lookup={r["name"].casefold():r for r in records}
    queue=[entry.name.casefold()];visited=set();modules=[];hashes={};external=set()
    native=overlay.native_exports(providers/"d3d12_xs.dll")
    memory=overlay.xmem_exports(providers/"xmem.dll")
    provider_exports={"d3d12_xs.dll":native,"xmem.dll":memory}
    if support_exports:
        mvp.require(not set(provider_exports).intersection(support_exports),"support cannot replace core providers")
        provider_exports.update(support_exports)
    while queue:
        key=queue.pop(0)
        if key in visited:continue
        mvp.require(len(visited)<64,"local PE dependency closure exceeds bound")
        visited.add(key)
        rec=lookup[key]
        mvp.require(rec["kind"] in ("file","provider"),"imported module is not a file")
        path=pathlib.Path(rec["source"])
        hashes[rec["name"]]=supervisor.digest(path)
        with path.open("rb") as f,mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ) as data:
            entries=imports(data,targets=None)
        grouped={}
        for r in entries:
            dll=r["dll"]
            mvp.require(not any(c in dll for c in "/\\:") and dll not in (".",".."),
                        "non-basename DLL import needs explicit review")
            if dll in provider_exports:
                exports=provider_exports[dll]
                if "ordinal" in r:
                    present=r["ordinal"] in exports.values()
                else:
                    present=r["name"] in exports
                mvp.require(present,"missing staged provider export: "+dll)
            elif dll=="d3d12_xs_native.dll":
                raise RuntimeError("unqualified native alias import")
            if dll in lookup:
                if dll not in visited and dll not in queue:queue.append(dll)
            else:external.add(dll)
            counts=grouped.setdefault(dll,{"normal":0,"delay":0,"staged":dll in lookup})
            counts["delay" if r["delay"] else "normal"]+=1
        modules.append({"name":rec["name"],"imports":grouped})
    return {"modules":modules,"external_unresolved_at_static_stage":sorted(external),
            "module_hashes":hashes,"dynamic_lookup_verified":False}
def headroom(out,capacity):
    # This first initialization budget is deliberately a candidate, not an
    # estimate of title needs. Preserve headroom outside Store accounting.
    free=shutil.disk_usage(out).free//(1024**2)
    ram=None
    for line in pathlib.Path("/proc/meminfo").read_text().splitlines():
        if line.startswith("MemAvailable:"):
            ram=int(line.split()[1])//1024
    mvp.require(ram is not None and ram>=6144,"need at least 6144 MiB available RAM")
    mvp.require(free>=4096,"need at least 4096 MiB free storage")
    query=subprocess.check_output(["nvidia-smi","--query-gpu=pci.device_id,memory.free,temperature.gpu",
                                   "--format=csv,noheader,nounits"],text=True,timeout=10)
    matches=[]
    for line in query.splitlines():
        fields=[s.strip() for s in line.split(",")]
        if len(fields)==3 and fields[0].lower()=="0x28e110de":
            matches.append((int(fields[1]),float(fields[2])))
    mvp.require(len(matches)==1,"exact RTX 4050 identity unavailable")
    vram,temp=matches[0]
    required=int(capacity["WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB"])+int(capacity["WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB"])+256
    mvp.require(vram>=required,"insufficient free VRAM for candidate cap plus reserve")
    return {"available_ram_mib":ram,"free_disk_mib":free,"free_vram_mib":vram,
            "required_free_vram_mib":required,"gpu_temperature_c":temp}

# The child executes only this fixed verifier, not any staged PE.
MOUNT_CHECK=r"""
import hashlib,json,os,pathlib,sys
stage=pathlib.Path(sys.argv[1])
expected=json.loads(sys.argv[2])
def digest(p):
    h=hashlib.sha256()
    with p.open('rb') as f:
        for chunk in iter(lambda:f.read(1024*1024),b''):h.update(chunk)
    return h.hexdigest()
assert os.statvfs(stage).f_flag & os.ST_RDONLY, 'stage is writable'
assert set(p.name for p in stage.iterdir())==set(expected), 'stage inventory mismatch'
for name,r in expected.items():
    p=stage/name;s=p.stat()
    assert not p.is_symlink()
    assert os.statvfs(p).f_flag & os.ST_RDONLY, 'staged entry is writable'
    assert (s.st_dev,s.st_ino,s.st_size,s.st_mtime_ns)==tuple(r['identity']), 'mount identity mismatch'
    if 'sha256' in r:assert digest(p)==r['sha256'], 'staged executable/provider hash mismatch'
print('V07 PRIVATE MOUNT PASS entries='+str(len(expected))+' application_execution=0')
"""

def verify_mount(stage,records,entry,entry_hash,provider_hashes,module_hashes=None):
    bwrap=shutil.which("bwrap")
    mvp.require(bwrap,"bubblewrap required for private mount verification")
    args=[bwrap,"--die-with-parent","--new-session","--unshare-net","--ro-bind","/","/","--tmpfs",str(stage)]
    expected={}
    for r in records:
        n=r["name"];p=pathlib.Path(r["source"])
        args.extend(["--ro-bind",str(p),str(stage/n)])
        record={"identity":[r["device"],r["inode"],r["size"],r["mtime_ns"]]}
        if module_hashes and n in module_hashes:record["sha256"]=module_hashes[n]
        if n==entry.name:record["sha256"]=entry_hash
        if n in provider_hashes:record["sha256"]=provider_hashes[n]
        expected[n]=record
    args.extend(["--remount-ro",str(stage),"--",sys.executable,"-I","-B","-c",MOUNT_CHECK,str(stage),json.dumps(expected,separators=(",",":"))])
    result=subprocess.run(args,text=True,capture_output=True,timeout=60)
    if result.returncode:
        # Keep diagnostics local; never execute outside the mount as fallback.
        raise RuntimeError("private mount verification failed: "+result.stderr.strip()[:1024])
    marker="V07 PRIVATE MOUNT PASS entries="+str(len(expected))+" application_execution=0"
    mvp.require(result.stdout.strip()==marker,"unexpected mount verifier output")
    print(marker,flush=True)

def prepare(a):
    run=a.accepted_run.resolve(strict=True);out=a.out.resolve()
    mvp.check_revision(a.revision)
    plan,bundle,source,providers=verify_baseline(run)
    entry=production.resolved_file(a.entry)
    # This explicit executable must be the same module inspected in Step 4.
    matched=[r for r in plan["modules"] if pathlib.Path(r["path"])==entry]
    mvp.require(len(matched)==1,"entry is not the accepted main module")
    root=entry.parent
    for p in (root,run,bundle,source,mvp.ROOT):
        mvp.require(out!=p and p not in out.parents and out not in p.parents,"output overlaps input")
    capacity=mvp.capacity_profile(a.logical_mib,a.physical_mib,a.arena_mib,a.reserve_mib,False)
    records,replaced=build_layout(root,entry,providers)
    entry_hash=matched[0]["sha256"]
    provider_hashes={n:supervisor.digest(providers/n) for n in overlay.FILES}
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    report={"passed":False,"phase":"headroom","format":FORMAT,"revision":a.revision,
            "accepted_bundle_revision":ACCEPTED,"device":DEVICE,"capacity_profile":capacity,
            "dynamic_present":True,"entry":str(entry),"entry_sha256":entry_hash,
            "provider_hashes":provider_hashes,"layout":records,"replaced_names":replaced,
            "title_execution_authorized":False,"title_execution_verified":False,
            "actual_xmem_transfer_verified":False,"scope":"read_only_mount_preparation"}
    try:
        report["headroom"]=headroom(out,capacity)
        report["phase"]="static_dependencies"
        deps=dependency_inventory(records,entry,providers)
        mvp.require(deps["module_hashes"].get(entry.name)==entry_hash,"entry changed")
        report["dependencies"]=deps
        report["phase"]="private_mount"
        with tempfile.TemporaryDirectory(prefix="mount-",dir=out) as tmp:
            verify_mount(pathlib.Path(tmp),records,entry,entry_hash,provider_hashes,deps["module_hashes"])
        report["phase"]="postcheck"
        after,_,_,_=verify_baseline(run)
        mvp.require(after==plan and build_layout(root,entry,providers)==(records,replaced),
                    "input layout changed during preparation")
        mvp.require(all(supervisor.digest(pathlib.Path(r["source"]))==deps["module_hashes"][r["name"]]
                        for r in records if r["name"] in deps["module_hashes"]),"local PE dependency changed")
        report["passed"]=True;report["phase"]="complete"
    except (Exception,KeyboardInterrupt) as exc:
        report["failure"]=str(exc)[:1024]
        raise
    finally:
        supervisor.atomic_json(out/"preparation.json",report)
    print("V07 PREPARATION PASS application_execution=0")

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--accepted-run",type=pathlib.Path,required=True)
    p.add_argument("--revision",required=True)
    p.add_argument("--entry",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    for k in ("logical","physical","arena","reserve"):
        p.add_argument("--"+k+"-mib",type=int,required=True)
    prepare(p.parse_args())

if __name__=="__main__":
    main()
