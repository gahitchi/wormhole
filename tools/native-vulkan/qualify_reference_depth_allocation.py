#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Run the retained independent slot-25 fixture against an authorized local DLL.
No game input, upstream retrieval, live prefix, reference replacement or upload.
The only success claim is a completed metadata observation, not compatibility.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess

ROOT=Path(__file__).resolve().parents[2]
FIXTURE=ROOT/"crates/wormhole-vulkan/fixtures/xbox-depth-allocation-reference.c"
ROW=re.compile(r"^V07 SLOT25_REFERENCE_ROW format=(\d+) flags=([0-9a-f]{8}) width=(\d+) height=(\d+) bytes=(\d+) alignment=(\d+) result=(extent|rejected)$")

def require(condition,message):
    if not condition: raise RuntimeError(message)

def sha(path):
    with path.open("rb") as stream: return hashlib.file_digest(stream,"sha256").hexdigest()

def verified(path,digest):
    require(path.is_file() and not path.is_symlink() and 0<path.stat().st_size<=128*1024**2,"invalid local provider")
    require(re.fullmatch(r"[a-f0-9]{64}",digest) and sha(path)==digest,"local provider identity mismatch")
    return path

def rows_from_log(lines):
    rows=[]
    for line in lines:
        if not (m:=ROW.fullmatch(line.strip())): continue
        f,flags,w,h,size,alignment,result=m.groups()
        row=dict(format=int(f),flags="0x"+flags,width=int(w),height=int(h),
                 bytes=int(size),alignment=int(alignment),result=result)
        a=row["alignment"];n=row["bytes"]
        require(n==2**64-1 if result=="rejected" else 0<n<2**64-1 and a>0 and a&(a-1)==0 and n%a==0,"inconsistent extent")
        rows.append(row)
    keys=[(r["format"],r["flags"],r["width"],r["height"]) for r in rows]
    require(len(keys)<=35 and len(set(keys))==len(keys),"unexpected or duplicated row")
    return rows

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--reference",type=Path,required=True)
    p.add_argument("--sha256",required=True)
    p.add_argument("--proton",type=Path,required=True)
    p.add_argument("--out",type=Path,required=True)
    p.add_argument("--mode",choices=("base","retail"),default="retail")
    p.add_argument("--dependency",action="append",default=[],metavar="PATH=SHA256",
                   help="Explicit hash-pinned local DLL dependency; optional")
    a=p.parse_args()
    provider=verified(a.reference,a.sha256)
    require(a.proton.is_dir() and (a.proton/"proton").is_file(),"invalid local Proton path")
    require(shutil.which("umu-run") and shutil.which("x86_64-w64-mingw32-gcc"),"missing existing umu/MinGW tools")
    files={"d3d12_xs.dll":(provider,a.sha256)}
    for item in a.dependency:
        path,separator,digest=item.rpartition("=")
        require(separator and path,"dependency requires PATH=SHA256")
        source=verified(Path(path),digest)
        name=source.name.lower()
        require(re.fullmatch(r"[a-z0-9_.-]+\.dll",name) and name not in files,"invalid or duplicate dependency")
        files[name]=(source,digest)
    out=a.out.resolve()
    require(not out.exists(),"output directory already exists")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    app=out/"application";app.mkdir(mode=0o700)
    for name,(source,digest) in files.items():
        dest=app/name;shutil.copyfile(source,dest);verified(dest,digest)
    executable=app/"allocation-probe.exe"
    subprocess.run(["x86_64-w64-mingw32-gcc","-std=c11","-O2","-Wall","-Wextra","-Werror",
                    "-Wl,--no-insert-timestamp",str(FIXTURE),"-static-libgcc","-luuid","-o",str(executable)],check=True)
    env={k:v for k,v in os.environ.items() if not k.startswith(("WORMHOLE_","TUXBOX_","LEONIDA_","WINE","PROTON","STEAM_COMPAT_","UMU_","DXVK_","VKD3D_"))}
    env.pop("VK_DRIVER_FILES",None);env.pop("VK_ICD_FILENAMES",None)
    env.update(PROTONPATH=str(a.proton.resolve()),WINEPREFIX=str(out/"prefix"),GAMEID="umu-default",STORE="none",WINEDEBUG="-all")
    log=out/"reference.log"
    status=None
    try:
        with log.open("x") as stream:
            status=subprocess.run(["umu-run",str(executable),a.mode],cwd=app,env=env,
                                  stdout=stream,stderr=subprocess.STDOUT,timeout=180).returncode
    finally:
        lines=log.read_text(errors="replace").splitlines() if log.exists() else []
        rows=rows_from_log(lines)
        marker=f"V07 SLOT25_REFERENCE_COMPLETE mode={a.mode} rows=35 remaining_refs="
        complete=status==0 and len(rows)==35 and sum(line.startswith(marker) for line in lines)==1
        exact=next((r for r in rows if (r["format"],r["flags"],r["width"],r["height"])==(19,"0x80300006",2560,1440)),None)
        receipt=dict(scope="local_reference_allocation_metadata_only",reference_sha256=a.sha256,
                     dependency_sha256={k:v[1] for k,v in files.items()},fixture_sha256=sha(executable),
                     mode=a.mode,exit=status,complete=complete,exact_request=exact,rows=rows,
                     guest_flag_semantics_verified=False,retail_resource_admitted=False,gameplay_verified=False)
        (out/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
        print(json.dumps({k:v for k,v in receipt.items() if k!="rows"},indent=2))
        print("ROW_COUNT="+str(len(rows)))
        print("RECEIPT="+str(out/"receipt.json"))
    require(complete,"incomplete reference observation; inspect retained reference.log")

if __name__=="__main__":
    main()
