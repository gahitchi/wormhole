#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Run the intact local TuxBox reference backend, separately from native Vulkan.

No source acquisition, package staging, DLL replacement or cache deletion.
Only pre-existing local inputs are used. A run is never proof of gameplay.
"""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

PIN = "6e2c5dab406139014ed3f710151de023519c4265"
EXE = "game_scarlett_master.exe"
EXE_SHA = "e95020b2fa4a721db3df59fdecf75621730ac559d8835252f6c3b658d5a08993"
PROVIDERS = {
    "xmem.dll": "xmem-smoke/xmem.dll",
    "tuxbox_xhttp.dll": "xmem-smoke/tuxbox_xhttp.dll",
    "d3d12_xs.dll": "d3d12-smoke/d3d12_xs.dll",
    "xg_xs.dll": "xg-provider/xg_xs.dll",
    "xapu.dll": "xapu/xapu.dll",
    "chad.dll": "xapu/chad.dll",
    "AcpHal.dll": "acphal/AcpHal.dll",
    "xcrdapi.dll": "xcrdapi/xcrdapi.dll",
    "GameInput.dll": "gameinput/GameInput.dll",
    "xgameruntime.dll": "xgameruntime/xgameruntime.dll",
    "XboxBvhBuilder.dll": "bvh/XboxBvhBuilder.dll",
}
def require(ok, message):
    if not ok: raise ValueError(message)
def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()
def regular(path):
    return path.is_file() and not path.is_symlink()
def run_git(source, *args):
    return subprocess.check_output(["git","-C",str(source),*args], text=True,
        env={**os.environ,"GIT_OPTIONAL_LOCKS":"0"},stderr=subprocess.PIPE,timeout=30).strip()
def source_revision(source):
    require(regular(source/"tuxbox.py"),"local TuxBox launcher missing")
    require(Path(run_git(source,"rev-parse","--show-toplevel")).resolve()==source,
            "reference must be a standalone Git checkout")
    revision=run_git(source,"rev-parse","HEAD")
    require(not run_git(source,"status","--porcelain","--untracked-files=no"),
            "reference tracked source has local changes")
    return revision
def inventory(root, paths):
    result={}
    for name,relative in paths.items():
        path=root/relative
        require(regular(path),"missing regular provider: "+str(path))
        result[name]=sha(path)
    return result
def matching(source, package):
    return inventory(source/"build",PROVIDERS)==inventory(package,{n:n for n in PROVIDERS})
# Bound filesystem discovery without assuming a particular integration layout.
# Do not traverse build products, game contents, caches, or Wine prefixes.
SKIP_DIRS = {".git", ".venv", "target", "build", "node_modules", "__pycache__",
             "drive_c", "dosdevices", "prefix", "pfx", "shader-cache", "GLCache",
             ".cache", "candidate-target", "execution"}
def directories(root, original, max_depth=7, max_dirs=30000):
    pending=[(root,0)]
    visited=0
    while pending:
        p,depth=pending.pop()
        if p==original or p.is_relative_to(original):
            continue
        visited+=1
        require(visited<=max_dirs,"discovery directory limit reached; specify --source and --package")
        yield p
        if depth>=max_depth or regular(p/EXE):
            continue
        try:
            children=sorted(p.iterdir(),reverse=True)
        except OSError:
            continue
        for q in children:
            if q.name not in SKIP_DIRS and not q.is_symlink() and q.is_dir():
                pending.append((q,depth+1))

def locate(root, original, source=None, package=None, diagnostics=None):
    counts=Counter()
    details=[]
    mismatches=[]
    def reject(kind,p,exc):
        counts[kind+"_rejected"]+=1
        if sum(row[0]==kind for row in details)<40:
            message=str(exc)
            if isinstance(exc,subprocess.CalledProcessError):
                message=(exc.stderr or message).strip()
            details.append((kind,str(p),message))
    candidates=list(directories(root,original)) if not (source and package) else []
    sources=[source] if source else candidates
    packages=[package] if package else candidates
    src=[];pkgs=[];pairs=[]
    for p in dict.fromkeys(sources):
        if not source and not regular(p/"tuxbox.py"):
            continue
        counts["source_candidates"]+=1
        try:
            rev=source_revision(p)
            src.append((p,rev,inventory(p/"build",PROVIDERS)))
            counts["source_qualified"]+=1
        except (OSError,ValueError,subprocess.SubprocessError) as exc:
            reject("source",p,exc)
    for p in dict.fromkeys(packages):
        if p==original or p.is_relative_to(original):
            if package:reject("package",p,ValueError("original game directory is not a staged package"))
            continue
        if not package and not regular(p/EXE):
            continue
        counts["package_candidates"]+=1
        try:
            require(regular(p/EXE),"game executable missing")
            pkgs.append((p,inventory(p,{n:n for n in PROVIDERS})))
            counts["package_qualified"]+=1
        except (OSError,ValueError) as exc:
            reject("package",p,exc)
    for s,rev,providers in src:
        for p,staged in pkgs:
            if providers==staged:
                pairs.append((s,p,rev))
            else:
                counts["provider_mismatch_pairs"]+=1
                if len(mismatches)<100:
                    mismatches.append(dict(source=str(s),package=str(p),revision=rev,
                        differing_providers=sorted(n for n in PROVIDERS if providers[n]!=staged[n])))
    counts["matched_pairs"]=len(pairs)
    if diagnostics is not None:
        diagnostics.update(counts=counts,details=details,provider_mismatches=mismatches,
            sources=[(str(p),rev) for p,rev,_ in src],
            packages=[str(p) for p,_ in pkgs])
    return sorted(pairs,key=lambda row:(row[2]!=PIN,str(row[0]),str(row[1])))

def command(python,source,package,proton,prefix,log,prepare):
    argv=[str(python),str(source/"tuxbox.py"),"run","--backend","proton",
          "--proton",str(proton),"--prefix",str(prefix),"--offline",
          "--require-current-provider","--log-file",str(log)]
    argv+=["--prepare-only"] if prepare else ["--overlay"]
    return argv+[str(package/EXE)]
def environment(home):
    # Never carry native Vulkan provider configuration into a D3D12 session.
    env={k:v for k,v in os.environ.items() if not k.startswith("WORMHOLE_NATIVE_")
         and k not in ("TUXBOX_XSHADER","WINEPREFIX","WINEDLLOVERRIDES","PROTONPATH","VKD3D_CONFIG","VK_INSTANCE_LAYERS","VK_LAYER_PATH")}
    env["TUXBOX_LARGE_COMPILES"]="1"
    env["TUXBOX_RUNTIME_SHADER_JOBS"]="2"
    env["TUXBOX_SHADER_PREP_JOBS"]="2"
    # Preserve the installed official compiler, rather than changing namespaces.
    dxc=home/".local/opt/dxc-1.9.2609/bin"
    if all(os.access(dxc/n,os.X_OK) for n in ("dxc","dxv")):
        env["DXC"]=str(dxc/"dxc");env["DXV"]=str(dxc/"dxv")
        env["PATH"]=str(dxc)+os.pathsep+env.get("PATH","")
    return env
def main():
    home=Path.home()
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root",type=Path,default=home/"leonida-lab")
    p.add_argument("--original",type=Path,default=home/"Downloads/GTA6.Xbox.v1.0.2.1")
    for name in ("source","package","proton","prefix","python"):
        p.add_argument("--"+name,type=Path)
    p.add_argument("--expected-revision")
    p.add_argument("--expected-exe-sha256",default=EXE_SHA)
    mode=p.add_mutually_exclusive_group()
    mode.add_argument("--launch",action="store_true")
    mode.add_argument("--prepare-only",action="store_true")
    a=p.parse_args()
    root=a.root.expanduser().resolve(strict=True)
    original=a.original.expanduser().resolve()
    get=lambda n:getattr(a,n).expanduser().resolve(strict=True) if getattr(a,n) else None
    diagnostics={}
    pairs=locate(root,original,get("source"),get("package"),diagnostics)
    print("REFERENCE_DISCOVERY",json.dumps(diagnostics),flush=True)
    if a.expected_revision:pairs=[row for row in pairs if row[2]==a.expected_revision]
    for s,pkg,rev in pairs:print("REFERENCE_PAIR",json.dumps(dict(source=str(s),package=str(pkg),revision=rev)),flush=True)
    require(pairs,"no matching local checkout and staged package; provide --source and --package")
    if not (a.launch or a.prepare_only):return 0
    # Prefer the documented exact reference. Otherwise use the sole
    # compatible local pair; ambiguous local candidates require selection.
    pinned=[row for row in pairs if row[2]==PIN]
    selected=pinned or pairs
    require(len(selected)==1,"multiple matched pairs; select --source and --package from the inventory")
    source,package,revision=selected[0]
    require(sha(package/EXE)==a.expected_exe_sha256,"game executable hash differs from requested build")
    proton=get("proton") or home/".local/share/Steam/compatibilitytools.d/GE-Proton11-14-x86_64"
    prefix=get("prefix") or root/"arch-round105c-r1.VVPmtqtn/prefix"
    require(prefix.is_dir() and not prefix.is_relative_to(package) and not prefix.is_relative_to(original),
            "existing reference prefix required; specify --prefix")
    require(os.access(proton/"proton",os.X_OK),"existing GE-Proton required; specify --proton")
    python=get("python") or source/".venv/bin/python"
    if not os.access(python,os.X_OK):python=root/"TuxBox/.venv/bin/python"
    require(os.access(python,os.X_OK),"existing TuxBox Python environment required; specify --python")
    require(shutil.disk_usage(prefix).free>=8*1024**3,"less than 8 GiB free in reference prefix filesystem")
    require(subprocess.run(["unshare","-Urn","true"],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL).returncode==0,
            "offline namespace unavailable")
    os.umask(0o077)
    run=Path(tempfile.mkdtemp(prefix="wormhole-reference.",dir=root))
    report=dict(backend="tuxbox_d3d12_vkd3d",reference_revision=revision,documented_pin=revision==PIN,
        providers=inventory(package,{n:n for n in PROVIDERS}),exe_sha256=a.expected_exe_sha256,
        source=str(source),package=str(package),prefix=str(prefix),proton=str(proton),
        offline_requested=True,prepare_only=a.prepare_only,gameplay_verified=False)
    receipt=run/"reference-receipt.json"
    receipt.write_text(json.dumps(report,indent=2)+"\n")
    print("REFERENCE_RUN",run,flush=True)
    result=subprocess.run(command(python,source,package,proton,prefix,run/"runtime.log",a.prepare_only),
                          cwd=source,env=environment(home))
    report["exit"]=result.returncode
    receipt.write_text(json.dumps(report,indent=2)+"\n")
    print("REFERENCE_RECEIPT",receipt,flush=True)
    return result.returncode
if __name__=="__main__":
    try:sys.exit(main())
    except (OSError,ValueError,subprocess.SubprocessError) as exc:
        sys.exit("REFERENCE_BLOCKED: "+str(exc))
