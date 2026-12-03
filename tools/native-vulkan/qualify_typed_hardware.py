#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Run public V07 fixtures on an explicitly selected physical GPU. No title files."""
import argparse
import os
import pathlib
import re
import shutil
import subprocess
import sys
import time
import typed_candidate as candidate
import launch_supervisor as sup

MODES=("compute","texture","raw-line","raw-plane","tiled-plane","tiled-array","mixed",
       "mixed-buffer","mixed-depth","mixed-msaa","mixed-raster","mixed-depth-draw",
       "mixed-depth-lequal","mixed-depth-greater","mixed-depth-gequal",
       "mixed-depth-less-read","mixed-depth-greater-read","mixed-present")

def require(ok,message):
    if not ok:
        raise RuntimeError(message)

def command(bundle,out,device,mode):
    require(mode in MODES,"unknown public fixture")
    guest="typed-guest-e2e.exe" if mode=="compute" else "typed-texture-e2e.exe"
    return [sys.executable,"-O",str(bundle/"run-typed-guest-e2e.py"),
            str(bundle/"native-host"),str(bundle/guest),str(out/mode),
            *([] if mode=="compute" else [mode]),"--device",device]

def verify_log(text,device,mode):
    marker=f"V07 FIXTURE_DEVICE_PASS mode={mode} selector={device}"
    require(text.splitlines().count(marker)==1,"missing or duplicate fixture completion")
    vendor,product=device.split(":")
    identities=[line for line in text.splitlines() if line.startswith("selected_identity ")]
    require(len(identities)==1 and identities[0].startswith(f"selected_identity vendor={vendor} device={product} ")
            and "type=CPU " not in identities[0],"physical device identity mismatch")
    require("Vulkan validation ERROR" not in text,"Vulkan validation failure")
    return identities[0]

def qualify(a):
    require(re.fullmatch(r"[0-9a-f]{4}:[0-9a-f]{4}",a.device) is not None,"exact physical device required")
    require(a.authorize_public_controls,"explicit public fixture execution authorization required")
    bundle=a.bundle.absolute()
    build=candidate.verify_bundle(bundle,a.revision,a.ci_run)
    require(os.access(bundle/"native-host",os.X_OK),"native host is not executable")
    out=a.out.resolve()
    root=bundle.resolve()
    require(out!=root and root not in out.parents and out not in root.parents,"output overlaps candidate")
    require(not out.exists(),"output already exists")
    require(bool(os.environ.get("DISPLAY")),"X11/Xwayland display required for public presentation fixture")
    for tool in ("wine","wineboot","wineserver","glslc"):
        require(shutil.which(tool),tool+" unavailable")
    env={k:v for k,v in os.environ.items() if not k.startswith(("WORMHOLE_","WH_PUBLIC_","WH_TEST_"))
         and k not in ("WINEPREFIX","WINEARCH","WINEDLLOVERRIDES","WINEDLLPATH","PYTHONPATH","PYTHONHOME")}
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    env.update(WINEPREFIX=str(out/"wine-prefix"),WINEARCH="win64",WINEDEBUG="-all",
               WINEDLLOVERRIDES="mscoree=d;mshtml=d")
    started=time.monotonic()
    report={"scope":"public_physical_vulkan_fixtures","revision":a.revision,"ci_run":a.ci_run,
            "device":a.device,"candidate_checksums_sha256":build["checksums_sha256"],
            "passed":False,"title_execution_verified":False,"actual_xmem_transfer_verified":False,
            "title_execution_authorized":False,"fixtures":{}}
    def run(args,name,timeout):
        with (out/name).open("wb") as stream:
            subprocess.run(args,env=env,stdout=stream,stderr=subprocess.STDOUT,check=True,timeout=timeout)
    try:
        run(["wineboot","--init"],"wineboot.log",120)
        run(["wineserver","-w"],"wineboot-wait.log",60)
        for mode in MODES:
            name=mode+".log"
            run(command(bundle,out,a.device,mode),name,150)
            identity=verify_log((out/name).read_text(errors="replace"),a.device,mode)
            report["fixtures"][mode]={"log_sha256":sup.digest(out/name),"device_identity":identity}
        run(["wineserver","-w"],"wine-wait.log",60)
        require(candidate.verify_bundle(bundle,a.revision,a.ci_run)==build,"candidate changed during execution")
        report["passed"]=True
    except (Exception,KeyboardInterrupt) as exc:
        report["failure"]=type(exc).__name__
        raise
    finally:
        if not report["passed"]:
            try: run(["wineserver","-k"],"wine-stop.log",15)
            except (OSError,subprocess.SubprocessError): pass
        report["seconds"]=round(time.monotonic()-started,3)
        sup.atomic_json(out/"physical-public-controls.json",report)
    print("V07 PHYSICAL PUBLIC CONTROLS PASS fixtures="+str(len(MODES))+" title_execution=0")
    return report

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--bundle",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    for name in ("revision","ci-run","device"):
        p.add_argument("--"+name,required=True)
    p.add_argument("--authorize-public-controls",action="store_true")
    qualify(p.parse_args())

if __name__=="__main__":
    main()
