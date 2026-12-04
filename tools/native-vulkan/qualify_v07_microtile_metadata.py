#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Local RTX 4050 qualification of layout-258 metadata, not image execution."""
import argparse
import collections
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

REV="b02f25de9e01b4d4455162490c489636f31e96e2"
PRIOR_REV="515cda94a62e6dcdb645532375f46d0f7623a379"
PRIOR_HOST="d853589a3682fc51ff92d31bb6a7462a056f56b9b379f99323d85bed94cf8e25"
PRIOR_PROVIDER="be8d358cde0be392ba74ac22cfa2f3b2e7c1fdac7a5246d630e9d546852647a7"
MICRO="V07 MICROTILE CONTROL PASS size=3686400 alignment=256 info2=2 invalid=8 creation_rejected=2"
SRV="V07 NATIVE_COLOR_SRV CONTROL PASS formats=2 addressed=2 views=4 reuse=2"
ADDR="V07 ADDRESSED_COLOR CONTROL PASS exact=2 srv=2 uav=1 invalid=7 reuse=2"
BASE="V07 NATIVE_COLOR CONTROL PASS exact=2 readback=32 invalid=2"
REGRESSION=(
    BASE,
    "V07 GPU AUTO VIRTUAL PASS explicit_enable=0 queues=2",
    "V07 VIRTUAL DWORD GPU PASS type=0 writes=4 lists=2 busy=2 guards=1 unknown=1 released=1",
    "V07 VIRTUAL DWORD GPU PASS type=2 writes=4 lists=2 busy=2 guards=1 unknown=1 released=1",
    "V07 VIRTUAL DWORD DEFERRED PASS list_released=1 busy=1 ordered=3 guards=1 released=1",
    "V07 BARRIER146 CONTROL PASS invalid=5 mixed_dword=1 wait64=1 pixels=32 unified=1 no_wait=1",
    "V07 WAIT64 ORDERED CONTROL PASS type=0 prefix=1 suffix=1 unsigned=1 invalid=5 deferred=1 release=1",
    "V07 WAIT64 ORDERED CONTROL PASS type=2 prefix=1 suffix=1 unsigned=1 invalid=5 deferred=1 release=1",
)
def need(ok,message):
    if not ok: raise RuntimeError(message)
def digest(p):
    need(p.is_file() and not p.is_symlink(),"invalid evidence file: "+str(p))
    with p.open("rb") as f: return hashlib.file_digest(f,"sha256").hexdigest()
def run(cmd,**kw):
    return subprocess.run(cmd,check=True,**kw)
def logged(cmd,log,**kw):
    with log.open("w") as f:
        p=subprocess.run(cmd,stdout=f,stderr=subprocess.STDOUT,**kw)
    if p.returncode:
        print("\n".join(log.read_text(errors="replace").splitlines()[-80:]),flush=True)
        raise RuntimeError(f"failed {cmd[0]} rc={p.returncode}; log={log}")
def exact(text,marker):
    need(text.splitlines().count(marker)==1,"missing/repeated marker: "+marker)
def pipeline_inventory(log,out):
    # PIPELINE_RESULT is capped at 16384. STREAM_RESULT is a separate
    # diagnostic, so do not sum the two inventories as unique calls.
    results=collections.Counter()
    profiles=collections.Counter()
    streams=collections.Counter()
    details=collections.Counter()
    maxseq=0
    with log.open(errors="replace") as f:
        for line in f:
            m=re.search(r"V07 PIPELINE_RESULT seq=(\d+) slot=(\d+) rva=([0-9a-f]+) hr=([0-9a-f]+)",line)
            if m:
                seq,slot,rva,hr=m.groups()
                maxseq=max(maxseq,int(seq))
                results[(slot,hr)]+=1
            m=re.search(r"V07 STREAM_RESULT hr=([0-9a-f]+) object=(\d+)",line)
            if m: streams[m.groups()]+=1
            m=re.search(r"V07 STREAM_PROFILE vs=(\d+) ps=(\d+) cs=(\d+) node=(\d+) flags=(\d+) targets=(\d+) topology=(\d+) depth=(\d+) cull=(\d+)",line)
            if m: profiles[m.groups()]+=1
            m=re.search(r"V07 (?:RETAIL_PSO_ROOT|RETAIL_PSO_STATE|RETAIL_RUNTIME_STATE_REJECT|RETAIL_STATE_DETAIL|RETAIL_RUNTIME_PSO_RESULT|STREAM_REJECT) [A-Za-z0-9_= -]+",line)
            if m: details[m.group().strip()[:350]]+=1
    lines=[f"PIPELINE_RESULT max_sequence={maxseq} cap=16384 saturated={int(maxseq>=16384)}"]
    lines += [f"slot={slot} hr={hr} logged_count={count}" for (slot,hr),count in sorted(results.items())]
    lines += ["STREAM_RESULT independently parsed (not unique pipelines)"]
    lines += [f"hr={hr} object={obj} count={count}" for (hr,obj),count in sorted(streams.items())]
    lines += ["STREAM_PROFILE top 20: vs ps cs node flags targets topology depth cull"]
    lines += [f"count={count} "+ " ".join(profile) for profile,count in profiles.most_common(20)]
    lines += ["BOUNDED ROOT/STATE DIAGNOSTICS"]
    lines += [f"count={count} {key}" for key,count in details.most_common(40)]
    out.write_text("\n".join(lines)+"\n")
    print(out.read_text(),end="",flush=True)

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lab",type=Path,required=True)
    args=parser.parse_args()
    w=args.lab.resolve()
    c=w/"slot133-addressed-color.m1zc7rY8"
    target=w/"slot25-native-color.Q9PayrQg/target"
    bundle=w/"slot71-qualified.P4n3P2Z1/run/bundle"
    rt=w/"wine-vm-graphics.RxkVNFLL/runtime"
    prefix=w/"slot74-qualified-candidate.fO6P6Mjk/prefix"
    prior=w/"addressed-color-integrated.20261204-131609/title/execution/guest.log"
    need(shutil.disk_usage(w).free>=7*1024**3,"less than 7 GiB available")
    need(subprocess.check_output(["git","-C",str(c/"source"),"rev-parse","HEAD"],text=True).strip()==PRIOR_REV,"prior source mismatch")
    run(["sha256sum","-c",str(c/"qualification-hashes.txt")],stdout=subprocess.DEVNULL)
    need(digest(c/"native-host")==PRIOR_HOST and digest(c/"guest/d3d12_xs.dll")==PRIOR_PROVIDER,"prior binaries mismatch")
    need((prefix/"system.reg").is_file(),"qualified prefix missing")
    out=Path(tempfile.mkdtemp(prefix="slot25-microtile.",dir=w))
    print("OUTPUT="+str(out),flush=True)
    pipeline_inventory(prior,out/"pipeline-inventory.txt")
    src=out/"source"
    run(["git","-C",str(c/"source"),"worktree","add","--detach",str(src),REV])
    need(not subprocess.check_output(["git","-C",str(src),"status","--porcelain"],text=True).strip(),"dirty source")
    sys.path.insert(0,str(src/"tools/native-vulkan"))
    import mvp_runtime
    mvp_runtime.verify_bundle(bundle,"f899979bf8ca3be47387e8a993126b3fcf73c25e",False)
    print("ORIGINAL BUNDLE VERIFIED",flush=True)
    build_env=mvp_runtime.native_build_environment(os.environ,target)
    crate=src/"crates/wormhole-vulkan"
    logged(mvp_runtime.native_build_command("release"),out/"native-build.log",cwd=crate,env=build_env)
    shutil.copy2(target/"release/native-host",out/"native-host")
    print("NATIVE_HOST_BUILD: PASS",flush=True)
    logged(["cargo","+1.85.1","test","--locked","--release","--lib","retail_microtile_metadata_contract"],out/"unit-tests.log",cwd=crate,env=build_env)
    need("retail_microtile_metadata_contract ... ok" in (out/"unit-tests.log").read_text(),"microtile test not executed")
    print("MICROTILE_UNIT_TEST: PASS",flush=True)
    shutil.copytree(c/"guest",out/"guest")
    cc=["x86_64-w64-mingw32-gcc","-Wl,--no-insert-timestamp","-std=c11","-O2","-Wall","-Wextra","-Werror"]
    logged(cc+["-Wno-misleading-indentation","-shared","-static-libgcc","guest/xbox-native-provider.c","guest/rpc-client.c",
        "guest/xmem-backing.c","crates/wormhole-vulkan/fixtures/xbox-native-provider.def","-lws2_32","-luuid","-o",str(out/"guest/d3d12_xs.dll")],out/"provider-build.log",cwd=src)
    logged(cc+["-static-libgcc","crates/wormhole-vulkan/fixtures/xbox-queue-timestamp-guest.c","-luuid","-o",str(out/"guest/control.exe")],out/"control-build.log",cwd=src)
    print("PROVIDER_BUILD: PASS\nCONTROL_BUILD: PASS",flush=True)
    env={k:v for k,v in os.environ.items() if not k.startswith("WORMHOLE_") and k not in
         ("WINEDLLPATH","WINELOADER","WINESERVER","VK_ICD_FILENAMES")}
    env.update(WINEPREFIX=str(prefix),WINELOADER=str(rt/"bin/wine"),WINESERVER=str(rt/"bin/wineserver"),
        PATH=str(rt/"bin")+os.pathsep+os.environ["PATH"],WINEARCH="win64",WINEDEBUG="-all",
        WINEDLLOVERRIDES="d3d12_xs=n;xmem=n;wh_actual_xmem=n;tuxbox_xhttp=n;mscoree=d;mshtml=d;winemenubuilder.exe=d",
        VK_DRIVER_FILES="/usr/share/vulkan/icd.d/nvidia_icd.json",
        WORMHOLE_REQUIRE_DEVICE_ID="10de:28e1",WORMHOLE_NATIVE_COMPUTE="1",WORMHOLE_NATIVE_XMEM_ACCESS="1",
        WORMHOLE_NATIVE_XMEM_WRITEBACK="1",WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB="128",WORMHOLE_WINE_VM_ACTIVATE="1")
    cases=[
        ("regression",BASE,dict(WORMHOLE_TEST_TIMESTAMP_BASE="1",WORMHOLE_TEST_TIMESTAMP_FULL_VIRTUAL="1",
            WORMHOLE_TEST_TIMESTAMP_AUTO_VIRTUAL="1",WORMHOLE_TEST_TIMESTAMP_WAIT64="1",WORMHOLE_TEST_BARRIER146="1",WORMHOLE_TEST_NATIVE_COLOR="1")),
        ("srv",SRV,dict(WORMHOLE_TEST_NATIVE_COLOR_SRV="1",WORMHOLE_NATIVE_XG_CONTROL="1")),
        ("addressed",ADDR,dict(WORMHOLE_TEST_ADDRESSED_COLOR="1",WORMHOLE_NATIVE_XG_CONTROL="1")),
        ("microtile",MICRO,dict(WORMHOLE_TEST_MICROTILE="1")),
    ]
    try:
        for name,marker,extra in cases:
            print("=== "+name.upper()+" ===",flush=True)
            case_env=dict(env,**extra)
            logged(["prime-run","python3","-B",str(src/"tools/native-vulkan/test_pe_rpc.py"),
                "--host",str(out/"native-host"),"--guest",str(out/"guest/control.exe"),"--shaders",str(bundle),
                "--out",str(out/name),"--wine",str(rt/"bin/wine"),"--marker",marker,
                "--host-marker","V07 MAINTENANCE5 enabled=true","--require-device","10de:28e1","--guest-timeout","180"],
                out/(name+".log"),cwd=src,env=case_env)
            guest=(out/name/"guest.log").read_text(errors="replace")
            host=(out/name/"host.log").read_text(errors="replace")
            exact(guest,marker)
            need("selected_identity vendor=10de device=28e1 " in host,"wrong GPU")
            need("Vulkan validation ERROR" not in host and "V06E HOST PASS requests=" in host,"host failed")
            if name=="regression":
                for m in REGRESSION: exact(guest,m)
            if name=="microtile":
                need(host.splitlines().count("V07 MICROTILE_REQUIREMENTS format=42 layout=258 width=1280 height=720 bytes=3686400 alignment=256")==2,"exact microtile host count")
                exact(host,"V07 MICROTILE_REQUIREMENTS format=42 layout=258 width=9 height=9 bytes=1024 alignment=256")
                for line in guest.splitlines():
                    if "MICROTILE_" in line or "MICROTILE CONTROL" in line: print(line)
            print(name.upper()+": PASS",flush=True)
    finally:
        subprocess.run([str(rt/"bin/wineserver"),"-k"],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    run(["sha256sum","-c",str(c/"qualification-hashes.txt")],stdout=subprocess.DEVNULL)
    paths=[out/"native-host",*sorted((out/"guest").glob("*.dll")),out/"guest/control.exe",out/"unit-tests.log",out/"pipeline-inventory.txt"]
    for name,_,_ in cases: paths.extend(sorted((out/name).glob("*.log")))
    with (out/"qualification-hashes.txt").open("x") as f:
        for p in paths: f.write(digest(p)+"  "+str(p)+"\n")
    print("REVISION="+REV)
    print("V07 MICROTILE METADATA CANDIDATE QUALIFICATION PASS")
    print("RECEIPTS="+str(out))
    run(["df","-h",str(w)])
if __name__=="__main__":
    main()
