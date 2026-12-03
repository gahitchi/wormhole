#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Private production-provider preparation and synthetic loader qualification.

Private title modules are inspected as metadata only. The only executable
guest constructed and launched by this CLI is the repository's own probe.
"""
import argparse
import json
import os
import pathlib
import re
import shutil
import tempfile

import mvp_runtime as mvp
import production_overlay as overlay
import launch_supervisor as supervisor
from audit_mvp_imports import imports

FORMAT="wormhole-production-launch-plan-v1"
MARKER="MVP PRODUCTION LOADER PASS direct_imports=3 ordinals=3 native_device=1"
XMEM_MARKER="MVP ACTUAL XMEM LOADER PASS named_exports=12"
FIXTURE="crates/wormhole-vulkan/fixtures/production-loader.c"

def resolved_file(p):
    p=pathlib.Path(p)
    mvp.require(p.is_file() and not p.is_symlink(),"missing or symlinked input file")
    return p.resolve(strict=True)

def build_probe(out):
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="probe-build-") as tmp:
        tmp=pathlib.Path(tmp)
        defs=tmp/"imports.def"
        defs.write_text("LIBRARY d3d12_xs.dll\nEXPORTS\nD3D12ConfigureVirtualMemoryX @5\nD3D12SerializeVersionedRootSignature @11\nD3D12XboxCreateDevice @13\n")
        lib=tmp/"libproduction.a"
        mvp.run(["x86_64-w64-mingw32-dlltool","-D","d3d12_xs.dll","-d",defs,"-l",lib])
        guest=out/"production-loader.exe"
        mvp.run(["x86_64-w64-mingw32-gcc","-std=c11","-O2","-Wall","-Wextra","-Werror",
                 mvp.ROOT/FIXTURE,lib,"-luuid","-o",guest])
    records=imports(guest.read_bytes())
    mvp.require(len(records)==3 and all(r["dll"]=="d3d12_xs.dll" and not r["delay"] for r in records)
                and {r.get("name") for r in records}==overlay.D3D12,"unexpected probe imports")
    return guest

def inputs(a):
    bundle=a.bundle.resolve(strict=True);source=a.source.resolve(strict=True)
    mvp.check_revision(a.revision)
    mvp.verify_bundle(bundle,a.revision,a.software)
    mvp.compiler_identity(source)
    mvp.require(a.software or re.fullmatch(r"[0-9a-fA-F]{4}:[0-9a-fA-F]{4}",a.device or ""),
                "explicit hardware identity required")
    capacity=mvp.capacity_profile(a.logical_mib,a.physical_mib,a.arena_mib,a.reserve_mib,a.software)
    return bundle,source,capacity

def prepare(a):
    bundle,source,capacity=inputs(a)
    out=a.out.resolve()
    modules=[resolved_file(x) for x in a.module]
    mvp.require(len(modules)==len(set(modules)),"duplicate private module")
    xmem=resolved_file(a.xmem)
    for p in (bundle,source,mvp.ROOT,*modules,xmem):
        mvp.require(out!=p and p not in out.parents and out not in p.parents,"output overlaps input")
    mvp.require(not out.exists(),"output already exists")
    hashes=[{"path":str(p),"sha256":supervisor.digest(p)} for p in modules]
    out.parent.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".launch-plan-",dir=out.parent) as tmp:
        stage=pathlib.Path(tmp)/"plan";stage.mkdir(mode=0o700)
        overlay.prepare(bundle,a.revision,a.software,xmem,modules,stage/"providers")
        mvp.require(all(supervisor.digest(p)==r["sha256"] for p,r in zip(modules,hashes)),"module changed during preparation")
        plan={"format":FORMAT,"revision":a.revision,"backend":"native-vulkan",
              "bundle":str(bundle),"source":str(source),"software":a.software,
              "device":None if a.software else a.device.lower(),
              "capacity_profile":capacity,"dynamic_present":True,
              "modules":hashes,"overlay_manifest_sha256":mvp.sha(stage/"providers/manifest.json"),
              "bundle_manifest_sha256":mvp.sha(bundle/"manifest.json"),
              "title_execution_authorized":False,"title_execution_verified":False}
        (stage/"plan.json").write_text(json.dumps(plan,indent=2)+"\n")
        mvp.require(not out.exists(),"output appeared during preparation")
        stage.rename(out)
    print("MVP PRODUCTION PLAN PASS title_execution=0")

def verify_plan(root, *, accepted_revision=None):
    root=root.resolve(strict=True)
    mvp.require(set(p.name for p in root.iterdir())=={"providers","plan.json"},"unexpected plan contents")
    path=resolved_file(root/"plan.json")
    mvp.require(path.stat().st_size<=1024*1024,"oversized plan")
    p=json.loads(path.read_text())
    mvp.require(p.get("format")==FORMAT and p.get("backend")=="native-vulkan" and
                p.get("title_execution_authorized") is False and p.get("title_execution_verified") is False
                and p.get("dynamic_present") is True and type(p.get("software")) is bool,
                "invalid plan identity")
    if accepted_revision is None:
        mvp.check_revision(p["revision"])
    else:
        # A later preparation tool can explicitly reuse already-qualified
        # binaries. Never silently reinterpret a bundle as the current HEAD.
        mvp.require(re.fullmatch(r"[0-9a-f]{40}",accepted_revision) is not None
                    and p["revision"]==accepted_revision,"accepted plan revision mismatch")
        mvp.require(mvp.git(mvp.ROOT,"cat-file","-t",accepted_revision).decode().strip()=="commit",
                    "accepted revision unavailable")
    bundle=pathlib.Path(p["bundle"]).resolve(strict=True)
    source=pathlib.Path(p["source"]).resolve(strict=True)
    mvp.compiler_identity(source)
    mvp.require(mvp.sha(bundle/"manifest.json")==p["bundle_manifest_sha256"],"bundle manifest changed")
    providers=root/"providers"
    mvp.require(mvp.sha(providers/"manifest.json")==p["overlay_manifest_sha256"],"provider manifest changed")
    r=overlay.verify_overlay(providers,bundle,p["revision"],p["software"])
    mods=[resolved_file(x["path"]) for x in p["modules"]]
    mvp.require(len(mods)==len(set(mods)) and all(supervisor.digest(q)==x["sha256"] for q,x in zip(mods,p["modules"])),
                "private module changed")
    native=overlay.native_exports(providers/"d3d12_xs.dll", abi=r.get("provider_abi", overlay.LEGACY_ABI))
    entries=overlay.audit_modules(mods,native,overlay.xmem_exports(providers/"xmem.dll"))
    mvp.require(entries==r["static_imports"],"provider import inventory changed")
    c=p["capacity_profile"]
    def num(key):
        value=c.get(key)
        return int(value) if value is not None else None
    checked=mvp.capacity_profile(num("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB"),
          num("WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB"),num("WORMHOLE_NATIVE_GPU_ARENA_MIB"),
          num("WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB"),p["software"])
    mvp.require(c==checked,"invalid capacity profile")
    mvp.require((p["software"] and p["device"] is None) or
                (not p["software"] and re.fullmatch(r"[0-9a-f]{4}:[0-9a-f]{4}",p["device"] or "")),
                "invalid device selector")
    return p,bundle,source

def qualify(a):
    root=a.plan.resolve(strict=True)
    plan,bundle,source=verify_plan(root)
    out=a.out.resolve()
    for path in (root,bundle,source,mvp.ROOT,*(pathlib.Path(x["path"]) for x in plan["modules"])):
        mvp.require(out!=path and path not in out.parents and out not in path.parents,"qualification overlaps input")
    wine=shutil.which("wine");server=shutil.which("wineserver")
    mvp.require(wine and server,"matching Wine and wineserver installation required")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    guest=build_probe(out/"probe")
    for n in overlay.FILES:
        mvp.copy_file(root/"providers"/n,guest.parent/n)
        mvp.require(mvp.sha(guest.parent/n)==mvp.sha(root/"providers"/n),"probe provider mismatch")
    env=mvp.environment(os.environ,out/"execution",bundle,source,plan["software"],plan["device"])
    env.update(plan["capacity_profile"],WORMHOLE_NATIVE_DYNAMIC_PRESENT="1",
               WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS="1",
               WORMHOLE_NATIVE_MVP_XMEM="1",WORMHOLE_NATIVE_XMEM_ACCESS="1",
               WORMHOLE_NATIVE_XMEM_WRITEBACK="1",WORMHOLE_NATIVE_PROBE_XMEM="1",
               WINEDLLOVERRIDES="d3d12_xs=n;xmem=n;d3d12=b")
    probe_hash=mvp.sha(guest)
    markers=["MVP PROFILE accepted mask=18 backend=native-vulkan",
             "MVP XMEM PROFILE accepted staged_copy_only=1",
             "V06 RUNTIME_BUDGET bytes="+str(int(plan["capacity_profile"]["WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB"])*1024*1024)+" "]
    if plan["device"]:
        vendor,device=plan["device"].split(":")
        markers.append(f"selected_identity vendor={vendor} device={device} ")
    report=supervisor.run_peer(bundle/"native-host",guest,bundle,out/"execution",env,wine,server,
                               marker=MARKER,host_markers=markers,guest_markers=(XMEM_MARKER,),timeout=120)
    after,_,_=verify_plan(root)
    mvp.require(after==plan,"launch plan changed")
    mvp.require(mvp.sha(guest)==probe_hash,"probe changed")
    for n in overlay.FILES:
        mvp.require(mvp.sha(guest.parent/n)==mvp.sha(root/"providers"/n),"provider changed")
    receipt={"passed":True,"scope":"production_provider_loader_probe",
             "revision":plan["revision"],"plan_sha256":mvp.sha(root/"plan.json"),
             "probe_sha256":probe_hash,"supervision_sha256":mvp.sha(out/"execution/supervision.json"),
             "actual_xmem_loaded":True,"actual_xmem_transfer_verified":False,
             "title_execution_authorized":False,"title_execution_verified":False}
    supervisor.atomic_json(out/"receipt.json",receipt)
    print(json.dumps(receipt,indent=2))
    print("MVP PRODUCTION PROBE PASS title_execution=0")

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    sub=parser.add_subparsers(dest="action",required=True)
    p=sub.add_parser("prepare")
    for key in ("bundle","source","xmem","out"):
        p.add_argument("--"+key,type=pathlib.Path,required=True)
    p.add_argument("--revision",required=True)
    p.add_argument("--module",type=pathlib.Path,action="append",required=True)
    for key in ("logical","physical","arena"):
        p.add_argument("--"+key+"-mib",type=int,required=True)
    p.add_argument("--reserve-mib",type=int)
    mode=p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--software",action="store_true");mode.add_argument("--device")
    q=sub.add_parser("qualify")
    q.add_argument("--plan",type=pathlib.Path,required=True)
    q.add_argument("--out",type=pathlib.Path,required=True)
    a=parser.parse_args()
    (prepare if a.action=="prepare" else qualify)(a)

if __name__=="__main__":
    main()
