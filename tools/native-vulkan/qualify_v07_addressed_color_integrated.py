#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Local-only V07 Addressed color retail regression and bounded initialization.
Requires the previously qualified graphical observer and local hardware artifacts.
Never publishes title assets or treats this control as production authorization.
"""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path, PureWindowsPath
import shutil
import subprocess
import sys
import tempfile

REV = "515cda94a62e6dcdb645532375f46d0f7623a379"
PRIOR_PROVIDER = "250382f1a96d3955f1e9a6e419666d893250192639dd15eb810e307c87ea5451"
PRIOR_HOST = "d853589a3682fc51ff92d31bb6a7462a056f56b9b379f99323d85bed94cf8e25"
PRIOR_RECEIPT = "753dc5059ab48337f2a8f88b346fcb486bbb8eda749c102c2796b4d45cce7afe"
MARKERS = (
    "V07 GPU AUTO VIRTUAL PASS explicit_enable=0 queues=2",
    "V07 VIRTUAL DWORD GPU PASS type=0 writes=4 lists=2 busy=2 guards=1 unknown=1 released=1",
    "V07 VIRTUAL DWORD GPU PASS type=2 writes=4 lists=2 busy=2 guards=1 unknown=1 released=1",
    "V07 VIRTUAL DWORD DEFERRED PASS list_released=1 busy=1 ordered=3 guards=1 released=1",
)
RETAIL_MARKERS = (
    "V07 retail addressed raw SRV and UAV passed",
    "V07_MVP_LINEAR_1D_CONTROL=PASS requested=0,4096 payload_each=1024",
    "V07_LINEAR_1D_ADDRESS_SRV=PASS kind=8 bytes=32 requested=0,4096",
    "V07_STRUCTURED_SRV_CONTROL=PASS slots=70,18 stride=2048,12 records=1,3",
)
def require(ok, message):
    if not ok:
        raise RuntimeError(message)
def digest(p):
    require(p.is_file() and not p.is_symlink(), "invalid evidence file: "+str(p))
    with p.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()
def load(p):
    return json.loads(p.read_text())
def exact(p, marker):
    require(p.read_text(errors="replace").splitlines().count(marker)==1,
            "missing or repeated marker: "+marker)
def run(argv, **kwargs):
    return subprocess.run(argv, check=True, **kwargs)
def reclaim_control_prefix(directory):
    # Only prefixes created by this invocation, after successful supervisor
    # completion (including wineserver -w), are disposable. Preserve logs,
    # receipts, input binaries, caches and every existing title prefix.
    supervision=load(directory/"supervision.json")
    require(supervision["passed"] is True and supervision["phase"]=="complete" and
            supervision["guest_exit"]==0 and supervision["host_exit"]==0,
            "cannot reclaim failed control prefix")
    for log,sha in supervision["logs"].items():
        require(digest(directory/log)==sha,"control log changed")
    prefix=directory/"wine-prefix"
    if prefix.exists():
        require(prefix.is_dir() and not prefix.is_symlink() and prefix.resolve()==prefix,
                "unexpected control prefix path")
        require(not os.path.ismount(prefix),"control prefix is mounted")
        for line in Path("/proc/self/mountinfo").read_text().splitlines():
            mount=line.split()[4].replace(r"\040"," ").replace(r"\134","\\")
            require(not (mount==str(prefix) or mount.startswith(str(prefix)+"/")),"mounted control subtree")
        shutil.rmtree(prefix)
        print("RECLAIMED_COMPLETED_CONTROL_PREFIX "+str(prefix),flush=True)
def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ("candidate","observer","prior","out"):
        parser.add_argument("--"+name, type=Path, required=True)
    parser.add_argument("--authorize-initialization",action="store_true")
    args=parser.parse_args()
    require(args.authorize_initialization,"explicit bounded initialization authorization required")
    c=args.candidate.resolve()
    observer=args.observer.resolve()
    prior=args.prior.resolve()
    prior_path=prior/"native-color-srv-integration-receipt.json"
    require(digest(prior_path)==PRIOR_RECEIPT,"prior integration receipt mismatch")
    prior_receipt=load(prior_path)
    require(prior_receipt["native_host_sha256"]==PRIOR_HOST and prior_receipt["provider_sha256"]==PRIOR_PROVIDER,
            "prior host/provider identity mismatch")
    prior_hosts=[Path(p) for p,h in prior_receipt["sha256"].items()
                 if Path(p).name=="native-host" and h==PRIOR_HOST]
    require(len(prior_hosts)==1,"prior host inventory mismatch")
    prior_host=prior_hosts[0]
    require(digest(prior_host)==PRIOR_HOST,"prior native host changed")
    cfg0=load(prior/"title/private-config.json")
    out=args.out.resolve()
    require(not out.exists(),"output already exists")
    require(shutil.disk_usage(out.parent).free>=8*1024**3,"less than 8 GiB available")
    require(subprocess.check_output(["git","-C",str(c/"source"),"rev-parse","HEAD"],text=True).strip()==REV,
            "candidate revision mismatch")
    require(not subprocess.check_output(["git","-C",str(c/"source"),"status","--porcelain"],text=True).strip(),
            "candidate source dirty")
    run(["sha256sum","-c",str(c/"qualification-hashes.txt")],stdout=subprocess.DEVNULL)
    provider=c/"guest/d3d12_xs.dll"
    provider_sha=digest(provider)
    require(provider_sha!=PRIOR_PROVIDER,"expected new addressed color provider")
    native_host=c/"native-host"
    native_sha=digest(native_host)
    require(native_sha==PRIOR_HOST,"host must remain unchanged")
    require(os.access(native_host,os.X_OK),"candidate host not executable")
    positive=c/"regression/guest.log"
    host=c/"regression/host.log"
    srv_guest=c/"srv/guest.log"
    srv_host=c/"srv/host.log"
    addressed_guest=c/"addressed/guest.log"
    addressed_host=c/"addressed/host.log"
    manifest={}
    for line in (c/"qualification-hashes.txt").read_text().splitlines():
        sha,path=line.split("  ",1)
        require(path not in manifest,"duplicate qualification path")
        manifest[path]=sha
    for p in (native_host,provider,c/"guest/control.exe",positive,host,srv_guest,srv_host,addressed_guest,addressed_host):
        require(manifest.get(str(p))==digest(p),"unbound qualification evidence: "+str(p))
    exact(srv_guest,"V07 NATIVE_COLOR_SRV CONTROL PASS formats=2 addressed=2 views=4 reuse=2")
    completed_srv=[line for line in srv_host.read_text().splitlines() if line.startswith("V06E HOST PASS requests=")]
    require(len(completed_srv)==1 and int(completed_srv[0].split("=")[1])>0,"SRV regression completion missing")
    exact(srv_host,"V07 MAINTENANCE5 enabled=true")
    for fmt in (65,10):
        exact(srv_guest,f"V07 NATIVE_COLOR_SRV PASS format={fmt} addressed=1 default=1 custom=1 reuse=1")
        require(srv_host.read_text().count(f"V07 NATIVE_VIEW_REGISTER format={fmt} kind=9 access=1")==2,
                "SRV registration count mismatch")
    exact(srv_host,"V07 A8_SRV_REGISTER physical=[0, 0, 0, 4] vulkan=[0, 0, 0, 7]")
    exact(srv_host,"V07 A8_SRV_REGISTER physical=[4, 0, 1, 4] vulkan=[7, 0, 1, 7]")
    require("WORMHOLE_NATIVE_VIEW_REJECT" not in srv_guest.read_text(),"SRV rejected")
    require("selected_identity vendor=10de device=28e1 " in srv_host.read_text(),"wrong SRV GPU")
    require("Vulkan validation ERROR" not in srv_host.read_text(),"SRV validation failure")
    exact(addressed_guest,"V07 ADDRESSED_COLOR CONTROL PASS exact=2 srv=2 uav=1 invalid=7 reuse=2")
    exact(addressed_host,"V06E HOST PASS requests=24")
    exact(addressed_host,"V07 MAINTENANCE5 enabled=true")
    for fmt,w,h,size,layout,uav,flags,state in (
        (87,2048,2048,16777216,6,0,"00300001",192),
        (10,2560,1440,31457280,3,1,"00300005",8)):
        exact(addressed_guest,f"V07 ADDRESSED_COLOR CONTROL format={fmt} width={w} height={h} size={size} alignment=65536 layout={layout} srv=1 uav={uav} reuse=1")
        require(addressed_guest.read_text().splitlines().count(
            f"V07 ADDRESSED_COLOR_CREATED format={fmt} flags={flags} state={state} bytes={size} alignment=65536")==2,
            "addressed creation/retirement count")
        for access,count in ((1,1),(2,uav)):
            require(addressed_host.read_text().count(f"V07 NATIVE_VIEW_REGISTER format={fmt} kind=9 access={access}")==count,
                    "addressed view registration count")
        require(f"V07 IMAGE_REQUIREMENTS width={w} height={h} format={fmt} bytes={size} alignment=65536 " in addressed_host.read_text(),
                "addressed requirements marker")
    require("WORMHOLE_NATIVE_VIEW_REJECT" not in addressed_guest.read_text(),"addressed view rejected")
    require("selected_identity vendor=10de device=28e1 " in addressed_host.read_text(),"wrong addressed GPU")
    require("Vulkan validation ERROR" not in addressed_host.read_text(),"addressed validation failure")
    for marker in MARKERS:
        exact(positive,marker)
    for t in (0,2):
        exact(positive,f"V07 WAIT64 ORDERED CONTROL PASS type={t} prefix=1 suffix=1 unsigned=1 invalid=5 deferred=1 release=1")
    completed=[line for line in host.read_text().splitlines() if line.startswith("V06E HOST PASS requests=")]
    require(len(completed)==1 and int(completed[0].split("=")[1])>0,"regression completion missing")
    exact(host,"V07 MAINTENANCE5 enabled=true")
    exact(positive,"V07 NATIVE_COLOR CONTROL PASS exact=2 readback=32 invalid=2")
    for fmt,w,h,size in ((65,3840,2160,8388608),(10,1280,720,7864320)):
        exact(positive,f"V07 NATIVE_COLOR_EXACT PASS format={fmt} width={w} height={h} size={size} alignment=65536")
        exact(positive,f"V07 NATIVE_COLOR_READBACK PASS format={fmt} pixels=16")
        exact(host,f"V07 NATIVE_COLOR_REQUIREMENTS format={fmt} bytes={size} alignment=65536")
        require(any(line.startswith(f"V07 NATIVE_COLOR_CREATE format={fmt} width={w} height={h} placed=false id=") for line in host.read_text().splitlines()),"native color creation marker")
    exact(positive,"V07 BARRIER146 CONTROL PASS invalid=5 mixed_dword=1 wait64=1 pixels=32 unified=1 no_wait=1")
    require(positive.read_text().splitlines().count("V07 BARRIER146_COMPLETED count=1 segmented=1")==2,"segmented barrier count")
    exact(positive,"V07 BARRIER146_COMPLETED count=1 segmented=0")
    require("WAIT64_UNSATISFIED" not in positive.read_text(errors="replace"),"positive wait rejected")
    require("selected_identity vendor=10de device=28e1 " in host.read_text(),"wrong GPU")
    require("Vulkan validation ERROR" not in host.read_text(),"validation failure")
    spec=importlib.util.spec_from_file_location("integrated_observer",observer)
    mod=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    from types import SimpleNamespace
    a=SimpleNamespace(**{key:Path(cfg0[key]) for key in ("observer","run","baseline","control","runtime","auto")})
    old=mod.modules(a.observer)
    cfg,records,hashes,bundle,compiler=mod.inputs(a,old)
    require(hashes["d3d12_xs.dll"]==PRIOR_PROVIDER,"prior native color provider identity")
    for p in (a.auto/"guest").iterdir():
        if p.is_file() and p.name not in ("d3d12_xs.dll","control.exe"):
            require(digest(p)==digest(c/"guest"/p.name),"changed bridge dependency: "+p.name)
    out.mkdir()
    print("CANDIDATE_EVIDENCE_VERIFIED provider_sha256="+provider_sha+" native_host_sha256="+native_sha,flush=True)
    wine=a.runtime/"runtime/bin/wine"
    server=a.runtime/"runtime/bin/wineserver"
    env=old.mvp.environment(os.environ,out,bundle,compiler,False,old.v07.DEVICE)
    env.update(cfg["capacity_profile"])
    env.update(
        WINELOADER=str(wine),WINESERVER=str(server),
        PATH=str(wine.parent)+os.pathsep+os.environ["PATH"],
        VK_DRIVER_FILES="/usr/share/vulkan/icd.d/nvidia_icd.json",
        WORMHOLE_NATIVE_DYNAMIC_PRESENT="1",
        WORMHOLE_NATIVE_MVP_XMEM="1",
        WORMHOLE_NATIVE_XMEM_ACCESS="1",
        WORMHOLE_NATIVE_XMEM_WRITEBACK="1",
        WORMHOLE_NATIVE_RAYTRACE="1",
        WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS="1",
        XDG_CACHE_HOME=str(out/"cache"),XDG_CONFIG_HOME=str(out/"config"),
        WINEDLLOVERRIDES="d3d12_xs=n;xmem=n;wh_actual_xmem=n;tuxbox_xhttp=n;d3d12=b;mscoree=d;mshtml=d;winemenubuilder.exe=d")
    old.build_timestamp_control(out,bundle)
    timestamp=out/"timestamp-input"
    # Preserve the previously verified original fixture stage.
    ts=out/"addressed-color-timestamp-input"
    shutil.copytree(timestamp,ts)
    shutil.copy2(provider,ts/"d3d12_xs.dll")
    require(digest(ts/"d3d12_xs.dll")==provider_sha,"timestamp provider mismatch")
    print("=== RETAIL TIMESTAMP REGRESSION ===",flush=True)
    old.sup.run_peer(native_host,ts/"xbox-queue-timestamp-guest.exe",
        bundle,out/"timestamp-control",env,str(wine),str(server),
        marker=old.TIMESTAMP_MARKER,
        guest_markers=old.TIMESTAMP_GUEST_MARKERS+old.ALLOCATOR_MARKERS+
            old.ALLOCATOR_PROVIDER_MARKERS+old.POOL_MARKERS+old.DWORD_MARKERS+
            ("V07 CPU_CLZERO_COMPAT installed",),
        host_markers=(old.GPU,old.BACKEND,"V07 MAINTENANCE5 enabled=true","V07 QUEUE_TIMESTAMP_FREQUENCY","V07 ORDERED_TIMESTAMP_COMPLETED"),
        guard=old.sample,timeout=300)
    result=old.verify_timestamp_results(out/"timestamp-control")
    (out/"timestamp-result.json").write_text(json.dumps(result,indent=2)+"\n")
    print("ADDRESSED COLOR RETAIL TIMESTAMP PASS",flush=True)
    reclaim_control_prefix(out/"timestamp-control")
    retail=out/"addressed-color-retail-input"
    retail.mkdir()
    for p in (c/"guest").glob("*.dll"):
        shutil.copy2(p,retail/p.name)
    shutil.copy2(a.control/"retail-device.exe",retail/"retail-device.exe")
    control_env=dict(env,WORMHOLE_NATIVE_XG_CONTROL="1",WORMHOLE_WINE_VM_ACTIVATE="1",
        WORMHOLE_RETAIL_CONTROL_XMEM="Z:"+str(PureWindowsPath(retail/"xmem.dll")))
    host_markers=[old.GPU,old.BACKEND,"V07 MAINTENANCE5 enabled=true"]
    for alignment in (0,4096):
        for direction in ("UPLOAD","READBACK"):
            host_markers.append(f"V07 MVP_LINEAR_1D_{direction} format=29 requested={alignment} storage=1024")
    print("=== RETAIL DEVICE REGRESSION ===",flush=True)
    old.sup.run_peer(native_host,retail/"retail-device.exe",
        bundle,out/"retail-control",control_env,str(wine),str(server),
        marker=RETAIL_MARKERS[0],guest_markers=RETAIL_MARKERS[1:],
        host_markers=host_markers,guard=old.sample,timeout=600)
    for marker in RETAIL_MARKERS:
        exact(out/"retail-control/guest.log",marker)
    print("ADDRESSED COLOR RETAIL DEVICE PASS",flush=True)
    reclaim_control_prefix(out/"retail-control")
    evidence=[native_host,provider,positive,host,srv_guest,srv_host,addressed_guest,addressed_host,c/"guest/control.exe",prior_path,
        c/"qualification-hashes.txt",ts/"d3d12_xs.dll",retail/"d3d12_xs.dll"]
    for name in ("timestamp-control","retail-control"):
        directory=out/name
        supervision=load(directory/"supervision.json")
        require(supervision["passed"] is True and supervision["phase"]=="complete" and
            supervision["guest_exit"]==0 and supervision["host_exit"]==0,"failed supervision: "+name)
        for log,sha in supervision["logs"].items():
            require(digest(directory/log)==sha,"supervision log mismatch: "+log)
            evidence.append(directory/log)
        evidence.append(directory/"supervision.json")
    run(["sha256sum","-c",str(c/"qualification-hashes.txt")],stdout=subprocess.DEVNULL)
    mod.inputs(a,old)
    require(digest(native_host)==native_sha,"native host changed during test")
    require(digest(provider)==digest(ts/"d3d12_xs.dll")==digest(retail/"d3d12_xs.dll")==provider_sha,
            "provider changed during test")
    receipt={"scope":"local_addressed_color_retail_regression","revision":REV,
        "provider_sha256":provider_sha,"prior_provider_sha256":hashes["d3d12_xs.dll"],
        "prior_native_host_sha256":digest(prior_host),
        "original_bundle_host_sha256":digest(bundle/"native-host"),
        "native_host_sha256":native_sha,
        "production_authorized":False,"title_started":False,
        "sha256":{str(p):digest(p) for p in evidence}}
    receipt_path=out/"addressed-color-integration-receipt.json"
    receipt_path.write_text(json.dumps(receipt,indent=2)+"\n")
    print("ADDRESSED COLOR INTEGRATION RECEIPT "+digest(receipt_path),flush=True)
    # Derive a separate observer. Original input admission is still checked,
    # including the previous local integrated provider controls.
    source=observer.read_text()
    anchor="    return cfg,records,hashes,bundle,compiler"
    require(source.count(anchor)==1,"observer return anchor not unique")
    addition=f'''
    addressed_color_receipt=load(verified(Path({str(receipt_path)!r}),{digest(receipt_path)!r}))
    require(addressed_color_receipt["scope"]=="local_addressed_color_retail_regression"
        and addressed_color_receipt["revision"]=={REV!r}
        and addressed_color_receipt["production_authorized"] is False
        and addressed_color_receipt["prior_provider_sha256"]==hashes["d3d12_xs.dll"]
        and addressed_color_receipt["prior_native_host_sha256"]=={PRIOR_HOST!r}
        and addressed_color_receipt["prior_native_host_sha256"]==digest(Path({str(prior_host)!r}))
        and addressed_color_receipt["original_bundle_host_sha256"]==digest(bundle/"native-host")
        and addressed_color_receipt["native_host_sha256"]=={native_sha!r},
        "addressed color integration scope or identity mismatch")
    for name,sha in addressed_color_receipt["sha256"].items():
        verified(Path(name),sha)
    candidate=verified(Path({str(provider)!r}),addressed_color_receipt["provider_sha256"])
    indices=[i for i,row in enumerate(records) if row["name"].casefold()=="d3d12_xs.dll"]
    require(len(indices)==1 and records[indices[0]]["kind"]=="provider",
            "native color provider inventory mismatch")
    st=candidate.stat()
    records[indices[0]]=dict(name="d3d12_xs.dll",kind="provider",
        source=str(candidate),device=st.st_dev,inode=st.st_ino,
        size=st.st_size,mtime_ns=st.st_mtime_ns)
    hashes["d3d12_xs.dll"]=addressed_color_receipt["provider_sha256"]
'''
    script=source.replace(anchor,addition+"\n"+anchor,1)
    # Keep the original bundle/manifest admission unchanged. Substitute only
    # the executable argument, with an explicit identity check on each run.
    host_anchor=f'old.sup.run_peer(verified(Path({str(prior_host)!r}),{PRIOR_HOST!r}),stage/cfg["entry"]'
    require(script.count(host_anchor)==1,"title host invocation anchor changed")
    script=script.replace(host_anchor,f'old.sup.run_peer(verified(Path({str(native_host)!r}),{native_sha!r}),stage/cfg["entry"]',1)
    target=observer.with_name("observe_v07_addressed_color_"+out.name.replace(".","_")+".py")
    compile(script,str(target),"exec")
    with target.open("x") as f:
        f.write(script)
    argv=["python3","-B",str(target)]
    for key in ("observer","run","baseline","control","runtime","auto"):
        argv+=["--"+key,cfg0[key]]
    argv+=["--timeout","120"]
    run(argv+["--check-inputs"])
    print("ADDRESSED COLOR TITLE PREFLIGHT PASS",flush=True)
    require(shutil.disk_usage(out).free>=8*1024**3,"insufficient disk headroom for title")
    title=out/"title"
    with (out/"launch.log").open("w") as log:
        proc=subprocess.run(argv+["--out",str(title),"--authorize-initialization"],
            stdout=log,stderr=subprocess.STDOUT)
    print("TITLE_OBSERVATION_EXIT="+str(proc.returncode),flush=True)
    print("TITLE_RECEIPTS="+str(title),flush=True)
    if (title/"initialization.json").is_file():
        print((title/"initialization.json").read_text())
    else:
        print((out/"launch.log").read_text(errors="replace").splitlines()[-20:])
    # Propagate the bounded observation result, not a gameplay claim.
    return proc.returncode
if __name__=="__main__":
    sys.exit(main())
