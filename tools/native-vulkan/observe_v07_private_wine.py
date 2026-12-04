#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Separate bounded private-Wine initialization observer.
Reuses the original observer's accepted inputs and read-only mounts.
Does not authorize production use, modify application files or enable
unqualified runtime services. Unsupported interfaces remain fail-closed.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PureWindowsPath
import re
import shutil
import subprocess
import sys

ROOT=Path(__file__).resolve().parents[2]
RECEIPTS=ROOT/"qualification/rtx4050-integration"
OBS_REV="cffd13fc9827ec60edcbd553b682033ff638d0d9"
SUMMARY="97bfa4a7ac801b49c0611daf1c9cee0e1a1947dc5a4ebf8546c359d3f665c031"
MANIFEST="a5a895cea8c9c36c481ab6b85ebe9c33751a7ac95a6771e05860f09591fd0227"
RUNTIME_FILES=("runtime/bin/wine","runtime/bin/wineserver",
               "runtime/lib/wine/x86_64-unix/ntdll.so",
               "runtime/lib/wine/x86_64-unix/wine",
               "runtime/lib/wine/x86_64-windows/ntdll.dll")
AUTO_FILES=("guest/d3d12_xs.dll","guest/tuxbox_xhttp.dll",
            "guest/wh_actual_xmem.dll","guest/xmem.dll","guest/control.exe",
            "result/guest.log","result/host.log")

def require(ok,msg):
    if not ok: raise RuntimeError(msg)

def load(p):
    return json.loads(p.read_text())

def digest(p):
    with p.open("rb") as f: return hashlib.file_digest(f,"sha256").hexdigest()

def verified(p,sha):
    require(p.is_file() and not p.is_symlink() and digest(p)==sha,"identity mismatch: "+str(p))
    return p

def modules(checkout):
    require(subprocess.check_output(["git","-C",str(checkout),"rev-parse","HEAD"],text=True).strip()==OBS_REV,
            "original observer revision mismatch")
    require(not subprocess.check_output(["git","-C",str(checkout),"status","--porcelain"],text=True),
            "original observer checkout not clean")
    sys.path.insert(0,str(checkout/"tools/native-vulkan"))
    import observe_v07_slot71 as old
    return old

def replace_graphics(records,hashes,auto,expected,bundle,old):
    # The previous observer verified the original sealed bundle. This is a
    # separately qualified PE provider, not a byte-identical bundle member.
    name="d3d12_xs.dll"
    matches=[i for i,r in enumerate(records) if r["name"].casefold()==name]
    require(len(matches)==1,"missing or duplicate original graphics provider")
    index=matches[0]
    row=records[index]
    require(row["name"]==name and row["kind"]=="provider","invalid original graphics record")
    manifest=load(bundle/"manifest.json")
    original=verified(Path(row["source"]),hashes[name])
    require(hashes[name]==manifest["files"]["d3d12_xs_native.dll"],
            "original graphics provider does not match verified bundle")
    candidate=verified(auto/"guest"/name,expected["guest/"+name])
    abi=manifest.get("provider_abi",old.production.overlay.LEGACY_ABI)
    check=old.production.overlay.native_exports
    require(check(original,abi=abi)==check(candidate,abi=abi),
            "candidate graphics export ABI mismatch")
    st=candidate.stat()
    result=[dict(r) for r in records]
    result[index]=dict(row,source=str(candidate),device=st.st_dev,inode=st.st_ino,
                       size=st.st_size,mtime_ns=st.st_mtime_ns)
    return result,dict(hashes,**{name:expected["guest/"+name]})

def replace_xmem(records,hashes,auto,expected):
    result=[dict(r) for r in records]
    names={r["name"].casefold():i for i,r in enumerate(result)}
    require(len(names)==len(result),"duplicate case-insensitive mount names")
    require("xmem.dll" in names and result[names["xmem.dll"]]["kind"]=="provider",
            "original provider record missing")
    for name in ("xmem.dll","wh_actual_xmem.dll","tuxbox_xhttp.dll"):
        p=verified(auto/"guest"/name,expected["guest/"+name])
        if name in names and name!="xmem.dll":
            r=result[names[name]]
            # Do not silently substitute an unrelated baseline HTTP dependency.
            require(hashes.get(r["name"])==expected["guest/"+name]
                    and digest(Path(r["source"]))==expected["guest/"+name],
                    "baseline dependency conflict: "+name)
            continue
        st=p.stat()
        row=dict(name=name,kind="provider",source=str(p),device=st.st_dev,inode=st.st_ino,
                 size=st.st_size,mtime_ns=st.st_mtime_ns)
        if name in names: result[names[name]]=row
        else: result.append(row)
        hashes[name]=expected["guest/"+name]
    return result,hashes

def inputs(a,old):
    r=load(RECEIPTS/"64dbacd-private-wine-hardware.json")
    q=load(RECEIPTS/"b3a6afe0-private-wine-auto-gpu.json")
    require(r["passed"] and q["passed"] and q["explicit_enable_calls"]==0 and
            r["production_authorized"] is False and q["production_authorized"] is False,
            "invalid qualification scope")
    for name in RUNTIME_FILES: verified(a.runtime/name,r["sha256"][name])
    for name in AUTO_FILES: verified(a.auto/name,q["sha256"][name])
    guest=(a.auto/"result/guest.log").read_text(errors="replace").splitlines()
    for marker in ("V07 GPU AUTO VIRTUAL PASS explicit_enable=0 queues=2",
        "V07 VIRTUAL DWORD GPU PASS type=0 writes=4 lists=2 busy=2 guards=1 unknown=1 released=1",
        "V07 VIRTUAL DWORD GPU PASS type=2 writes=4 lists=2 busy=2 guards=1 unknown=1 released=1",
        "V07 VIRTUAL DWORD DEFERRED PASS list_released=1 busy=1 ordered=3 guards=1 released=1"):
        require(guest.count(marker)==1,"missing GPU qualification marker")
    cfg,records,hashes,bundle,compiler=old.verified_inputs(
        a.run,a.baseline,a.control,SUMMARY,MANIFEST)
    # Pin the independently tested newer guest to the same host revision.
    full=load(RECEIPTS/"2b3c4bc-full-xmem-hardware.json")
    require(full["passed"] is True and full["production_authorized"] is False
            and full["guest_revision"]=="2b3c4bc04cfb97472f0705bb87989a9ff2293576"
            and full["native_host_revision"]==q["native_host_revision"]==old.REVISION
            and full["sha256"]["forwarder/d3d12_xs.dll"]==q["sha256"]["guest/d3d12_xs.dll"],
            "candidate graphics provenance mismatch")
    records,hashes=replace_graphics(records,hashes,a.auto,q["sha256"],bundle,old)
    require(hashes["xmem.dll"]==q["sha256"]["guest/wh_actual_xmem.dll"],
            "actual XMem differs from accepted title inputs")
    records,hashes=replace_xmem(records,dict(hashes),a.auto,q["sha256"])
    return cfg,records,hashes,bundle,compiler

RETAIL_DLLS=("d3d12_xs.dll","xmem.dll","wh_actual_xmem.dll","tuxbox_xhttp.dll")

def verify_retail_inputs(directory,hashes,control_sha):
    expected={"retail-device.exe":control_sha,
              **{name:hashes[name] for name in RETAIL_DLLS}}
    require({p.name for p in directory.iterdir()}==set(expected),
            "retail input inventory mismatch")
    for name,sha in expected.items(): verified(directory/name,sha)

def stage_retail_inputs(directory,stage,control,hashes,control_sha):
    directory.mkdir(mode=0o700,exist_ok=False)
    shutil.copyfile(verified(control/"retail-device.exe",control_sha),
                    directory/"retail-device.exe")
    for name in RETAIL_DLLS:
        shutil.copyfile(verified(stage/name,hashes[name]),directory/name)
    verify_retail_inputs(directory,hashes,control_sha)

def worker(a,old):
    cfg,records,hashes,bundle,compiler=inputs(a,old)
    out=a.out
    stage=out/"application"
    old.observation.check_stage(stage,records,hashes)
    wine=a.runtime/"runtime/bin/wine"
    server=a.runtime/"runtime/bin/wineserver"
    env=old.mvp.environment(os.environ,out/"execution",bundle,compiler,False,old.v07.DEVICE)
    env.update(cfg["capacity_profile"],WORMHOLE_NATIVE_DYNAMIC_PRESENT="1",
        WORMHOLE_NATIVE_MVP_XMEM="1",WORMHOLE_NATIVE_XMEM_ACCESS="1",
        WORMHOLE_NATIVE_XMEM_WRITEBACK="1",WORMHOLE_NATIVE_RAYTRACE="1",
        WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS="1",WORMHOLE_WINE_VM_ACTIVATE="1",
        WORMHOLE_NATIVE_RETAIL_PSO=str(a.baseline/"retail-pso.private.whpso"),
        WORMHOLE_NATIVE_RETAIL_COMPUTE=str(a.baseline/"retail-compute.private.whcso"),
        WORMHOLE_NATIVE_COMPILER_TIMINGS="1",WORMHOLE_NATIVE_PIPELINE_TIMINGS="1",
        WINEDLLOVERRIDES=";".join(n[:-4]+"=n" for n in sorted(old.support.SUPPORT))+
            ";d3d12_xs=n;xmem=n;wh_actual_xmem=n;tuxbox_xhttp=n;d3d12=b;XboxBvhBuilder=n",
        XDG_CACHE_HOME=str(out/"cache"),XDG_CONFIG_HOME=str(out/"config"),
        WINELOADER=str(wine),WINESERVER=str(server),
        PATH=str(wine.parent)+os.pathsep+os.environ.get("PATH",""))
    old.runtime.configure(env,True)
    old.observation.diagnostic_environment(out,env,True)
    env["TUXBOX_WINE_PACKAGE_DRIVE"]=str(stage)
    # Re-run the previously qualified retail control against precisely the
    # substituted graphics DLL and private runtime before touching the title.
    control_dir=out/"retail-input"
    # The PE forwarder resolver uses the application directory. Keep the
    # complete verified dependency set beside the retail executable, and
    # have both the fixture and provider resolve the same module instance.
    stage_retail_inputs(control_dir,stage,a.control,hashes,old.CONTROL)
    def check_retail():
        verify_retail_inputs(control_dir,hashes,old.CONTROL)
    control_env=dict(env,WORMHOLE_NATIVE_XG_CONTROL="1",
        WORMHOLE_RETAIL_CONTROL_XMEM="Z:"+str(PureWindowsPath(control_dir/"xmem.dll")))
    for name in ("WORMHOLE_WINE_VM_ACTIVATE","WORMHOLE_NATIVE_RETAIL_PSO",
                 "WORMHOLE_NATIVE_RETAIL_COMPUTE","WORMHOLE_NATIVE_COMPILER_TIMINGS",
                 "WORMHOLE_NATIVE_PIPELINE_TIMINGS"):
        control_env.pop(name,None)
    control_env["WINEDLLOVERRIDES"]+=";mscoree=d;mshtml=d"
    host_markers=[old.GPU,old.BACKEND]
    for alignment in (0,4096):
        for direction in ("UPLOAD","READBACK"):
            host_markers.append(f"V07 MVP_LINEAR_1D_{direction} format=29 requested={alignment} storage=1024")
    try:
        check_retail()
        retail=old.sup.run_peer(bundle/"native-host",control_dir/"retail-device.exe",bundle,
            out/"retail-control",control_env,str(wine),str(server),
            marker="V07 retail addressed raw SRV and UAV passed",
            guest_markers=("V07_MVP_LINEAR_1D_CONTROL=PASS requested=0,4096 payload_each=1024",
                "V07_LINEAR_1D_ADDRESS_SRV=PASS kind=8 bytes=32 requested=0,4096",
                "V07_STRUCTURED_SRV_CONTROL=PASS slots=70,18 stride=2048,12 records=1,3"),
            host_markers=host_markers,guard=old.sample,timeout=180)
        require(retail["passed"] is True,"retail provider regression failed")
        check_retail()
        old.observation.check_stage(stage,records,hashes)
        old.sup.run_peer(bundle/"native-host",stage/cfg["entry"],bundle,out/"execution",env,
            str(wine),str(server),marker=None,observe=True,guard=old.sample,
            host_markers=(old.GPU,old.BACKEND),timeout=min(a.timeout,cfg["timeout"]))
    finally:
        old.observation.check_stage(stage,records,hashes)
        inputs(a,old)
        check_retail()

def summary(out,old,rc):
    result=dict(scope="bounded_private_wine_initialization_observation",
                namespace_exit=rc,title_started=False,gameplay_verified=False,
                production_authorized=False)
    retail=out/"retail-control/supervision.json"
    if retail.is_file():
        r=load(retail)
        result["retail_control"]={k:r.get(k) for k in ("passed","phase","guest_exit","host_exit","failure")}
    d=out/"execution"
    if (d/"supervision.json").is_file():
        s=load(d/"supervision.json")
        result["title_started"]=s.get("guest_started",False)
        result["execution"]={k:s.get(k) for k in ("phase","guest_exit","host_exit","failure")}
    if (d/"guest.log").is_file():
        _,counts,_=old.sup.scan_log(d/"guest.log",fragments=(
            "V07 DWORD_WRITE_RECORDED domain=xmem-virtual",
            "V07 DWORD_WRITE_REJECT domain=unknown",
            "V07 RETAIL_EXECUTE_FRAME_ACCEPT","V07 RETAIL_EXECUTE_FRAME_REJECT",
            "WORMHOLE_NATIVE_UNSUPPORTED"))
        result["guest_markers"]=counts
        callers=[]
        with (d/"guest.log").open(errors="replace") as f:
            for line in f:
                m=re.fullmatch(r"WORMHOLE_NATIVE_RETAIL_CALLER interface=([A-Za-z0-9_]+) slot=([0-9]{1,3}) return_rva=([0-9a-f]{1,16})",line.strip())
                if m: callers.append(dict(interface=m[1],slot=int(m[2]),return_rva="0x"+m[3]))
                if len(callers)>=32:break
        result["callers"]=callers
    if (d/"host.log").is_file():
        _,counts,_=old.sup.scan_log(d/"host.log",fragments=(old.GPU,old.BACKEND,"V06S PRESENT PASS","Vulkan validation ERROR"))
        result["native_rtx_workload_observed"]=bool(counts[old.GPU] and counts[old.BACKEND])
        result["successful_presents"]=counts["V06S PRESENT PASS"]
        result["vulkan_validation_errors"]=counts["Vulkan validation ERROR"]
    old.sup.atomic_json(out/"initialization.json",result)
    print(json.dumps(result,indent=2),flush=True)

def main():
    p=argparse.ArgumentParser(description=__doc__)
    keys=("observer","run","baseline","control","runtime","auto")
    for key in keys:p.add_argument("--"+key,type=Path)
    p.add_argument("--out",type=Path)
    p.add_argument("--timeout",type=int,default=120)
    p.add_argument("--worker",type=Path,help=argparse.SUPPRESS)
    p.add_argument("--check-inputs",action="store_true")
    p.add_argument("--authorize-initialization",action="store_true")
    a=p.parse_args()
    if a.worker:
        require(a.authorize_initialization,"explicit local initialization authorization required")
        d=load(a.worker)
        for k in (*keys,"out"):setattr(a,k,Path(d[k]))
        a.timeout=d["timeout"]
    require(all(getattr(a,k) is not None for k in keys),"explicit input paths required")
    for k in keys:setattr(a,k,getattr(a,k).resolve(strict=True))
    require(10<=a.timeout<=300,"bounded timeout required")
    old=modules(a.observer)
    if a.worker:worker(a,old);return
    cfg,records,hashes,bundle,compiler=inputs(a,old)
    print("V07 PRIVATE WINE TITLE INPUTS VERIFIED production_authorized=0",flush=True)
    if a.check_inputs:return
    require(a.authorize_initialization and a.out,"explicit initialization authorization and output required")
    a.out=a.out.resolve()
    for path in (ROOT,bundle,compiler,Path("/tmp"),*(getattr(a,k) for k in keys),
                 *(Path(r["source"]) for r in records)):
        require(a.out!=path and path not in a.out.parents and a.out not in path.parents,"output overlaps input")
    display=os.environ.get("DISPLAY","")
    m=re.fullmatch(r":([0-9]+)(?:\.[0-9]+)?",display)
    require(m and Path("/tmp/.X11-unix/X"+m[1]).is_socket(),"local display required")
    auth=os.environ.get("XAUTHORITY")
    require(not auth or not Path(auth).resolve().is_relative_to("/tmp"),"isolated Xauthority requires review")
    a.out.mkdir(mode=0o700,parents=True,exist_ok=False)
    (a.out/"application").mkdir()
    old.sup.atomic_json(a.out/"headroom.json",old.v07.headroom(a.out,cfg["capacity_profile"]))
    config=a.out/"private-config.json"
    old.sup.atomic_json(config,{**{k:str(getattr(a,k)) for k in (*keys,"out")},"timeout":a.timeout})
    command=old.observation.mount_command(a.out,records,config,display,worker_script=__file__)
    rc=None
    try:
        with (a.out/"namespace.log").open("wb") as log:
            rc=subprocess.run(command,stdout=log,stderr=subprocess.STDOUT,timeout=a.timeout+600).returncode
    finally:
        summary(a.out,old,rc)
    raise SystemExit(rc)

if __name__=="__main__":main()
