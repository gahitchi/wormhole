#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Visible independent graphics demo using the accepted Step 4 hardware bundle.

Build only the new independent PE guest. No title inputs or new engine build.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import mvp_runtime as mvp
import launch_supervisor as sup

REV="c49e1a11d5f6ca932eb9b8d6bbe31e0b909404a3"
DEVICE="10de:28e1"
RECEIPT="6c345e8d602e1c0c8d30d3bbe8edcab0d8829ef765371002923b5b86eeab21"
MARKER="WORMHOLE VISIBLE DEMO PASS frames=180 draws=540 extent=640x360"

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--accepted-run",type=Path,required=True)
    parser.add_argument("--out",type=Path,required=True)
    a=parser.parse_args()
    run=a.accepted_run.resolve(strict=True)
    out=a.out.resolve()
    mvp.require(out!=run and run not in out.parents and out not in run.parents,
                "demo output must be separate from accepted run")
    mvp.require(bool(os.environ.get("DISPLAY")),"X11/Xwayland display required")
    receipt=run/"execution/receipt.json"
    mvp.require(sup.digest(receipt)==RECEIPT,"accepted hardware receipt mismatch")
    r=json.loads(receipt.read_text())
    mvp.require(r["passed"] is True and r["revision"]==REV,"invalid hardware receipt")
    bundle=run/"bundle"
    mvp.verify_bundle(bundle,REV,False)
    mvp.require(r["manifest_sha256"]==sup.digest(bundle/"manifest.json"),"accepted manifest mismatch")
    for cmd in ("wine","wineserver","x86_64-w64-mingw32-gcc"):
        mvp.require(shutil.which(cmd),"missing executable: "+cmd)
    wine=shutil.which("wine")
    server=Path(wine).parent/"wineserver"
    mvp.require(server.is_file() and os.access(server,os.X_OK),"matching wineserver unavailable")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    stage=out/"pe"
    stage.mkdir(mode=0o700)
    for name in ("d3d12_xs_native.dll","vs.guest","ps.guest"):
        mvp.copy_file(bundle/name,stage/name)
    mvp.copy_file(bundle/"graphics-root.guest",stage/"root.guest")
    guest=stage/"visible-native-demo.exe"
    src=mvp.ROOT/"crates/wormhole-vulkan/fixtures/visible-native-demo.c"
    subprocess.run(["x86_64-w64-mingw32-gcc","-std=c11","-O2","-Wall","-Wextra","-Werror",
                    str(src),"-luuid","-o",str(guest)],check=True)
    env={k:v for k,v in os.environ.items() if not k.startswith(("WORMHOLE_","TUXBOX_"))
         and k not in ("WINEDLLOVERRIDES","WINEDLLPATH","WINEPREFIX","WINEARCH","WINEDEBUG")}
    env.update(WORMHOLE_REQUIRE_DEVICE_ID=DEVICE,WORMHOLE_NATIVE_GRAPHICS="1",
               WORMHOLE_NATIVE_PRESENT="1",WORMHOLE_NATIVE_DYNAMIC_PRESENT="1",
               WORMHOLE_BUFFER_PLACEMENT="staged",WINEDLLOVERRIDES="mscoree=d;mshtml=d",
               VK_LAYER_ENABLES="VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT")
    obs=sup.run_peer(bundle/"native-host",guest,bundle,out/"execution",env,wine,str(server),
                     marker=MARKER,host_markers=("V06I PIPELINE_CREATE",
                     "V06S PRESENT PASS frame=180 token=190"),timeout=120)
    host=(out/"execution/host.log").read_text()
    mvp.require("selected_identity vendor=10de device=28e1 " in host and
                "type=CPU" not in host,"unexpected hardware")
    mvp.require(sum(line.startswith("V06S PRESENT PASS ") for line in host.splitlines())==180,
                "presentation count mismatch")
    mvp.verify_bundle(bundle,REV,False)
    sup.atomic_json(out/"demo.json",{"scope":"independent_visible_demo","passed":obs["passed"],
        "accepted_bundle_revision":REV,"device":DEVICE,"frames":180,"draws":540,
        "guest_sha256":sup.digest(guest),"supervision_sha256":sup.digest(out/"execution/supervision.json"),
        "title_execution_verified":False,"gameplay_verified":False})
    print(MARKER)
    print("RUN_DIRECTORY="+str(out))

if __name__=="__main__":
    main()
