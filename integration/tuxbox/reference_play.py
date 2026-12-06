#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Run the intact local TuxBox reference backend, separately from native Vulkan.

Only pre-existing local inputs are used. Optional recovery stages provider
binaries in a private copy-on-write view, never in the original package.
A run is never proof of gameplay.
"""
import argparse
from collections import Counter
from contextlib import contextmanager, nullcontext
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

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
def resource_inventory(package):
    """Check archive presence and readability, not authenticity or completeness."""
    count=0
    size=0
    empty=[]
    entries={}
    for base,dirs,files in os.walk(package,followlinks=False,
                                   onerror=lambda exc: (_ for _ in ()).throw(exc)):
        dirs.sort()
        for name in sorted(files):
            if Path(name).suffix.lower()!=".rpf":
                continue
            path=Path(base)/name
            relative=str(path.relative_to(package))
            require(regular(path),"non-regular resource archive: "+relative)
            length=path.stat().st_size
            count+=1
            size+=length
            entries[relative]=length
            if length==0:
                empty.append(relative)
                continue
            with path.open("rb") as stream:
                require(bool(stream.read(1)),"unreadable resource archive: "+relative)
    require(count>0,"no resource archives found")
    require(not empty,f"empty resource archives ({len(empty)}/{count}): "+", ".join(empty[:12]))
    return dict(archive_count=count,archive_bytes=size,empty_archives=0,
                completeness_verified=False,archive_sizes=entries)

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
            resource_inventory(p)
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

def recovery_inputs(source, package, original, expected_revision):
    require(source is not None and package is not None,
            "--recover requires explicit --source and --package")
    require(package!=original and not package.is_relative_to(original)
            and not original.is_relative_to(package),
            "recovery requires a separate staged package")
    revision=source_revision(source)
    require(not expected_revision or revision==expected_revision,
            "source revision differs from requested revision")
    inventory(source/"build",PROVIDERS)
    require(regular(package/EXE),"staged executable missing")
    resource_inventory(package)
    inventory(package,{n:n for n in PROVIDERS})
    return source,package,revision

def original_view_inputs(source, original, expected_revision):
    require(source is not None,"--original-view requires explicit --source")
    require(original.is_dir(),"original package directory missing")
    require(not source.is_relative_to(original) and not original.is_relative_to(source),
            "source and original package must be separate")
    revision=source_revision(source)
    require(not expected_revision or revision==expected_revision,
            "source revision differs from requested revision")
    inventory(source/"build",PROVIDERS)
    require(regular(original/EXE),"original executable missing")
    resource_inventory(original)
    return source,original,revision

def recover_providers(source, view, allow_missing=False):
    # Replace directory entries rather than modifying lower files or hardlinks.
    expected=inventory(source/"build",PROVIDERS)
    before={}
    for name in PROVIDERS:
        path=view/name
        if allow_missing and not path.exists() and not path.is_symlink():
            continue
        require(regular(path),"non-regular or missing provider: "+str(path))
        before[name]=sha(path)
    changed=[]
    for name,relative in PROVIDERS.items():
        if before.get(name)==expected[name]:
            continue
        fd,tmp=tempfile.mkstemp(prefix=".wormhole-provider-",dir=view)
        os.close(fd)
        try:
            shutil.copy2(source/"build"/relative,tmp)
            require(sha(Path(tmp))==expected[name],"provider changed during staging: "+name)
            os.replace(tmp,view/name)
            changed.append(name)
        finally:
            Path(tmp).unlink(missing_ok=True)
    require(matching(source,view),"recovered provider inventory mismatch")
    return changed

@contextmanager
def recovery_view(package, run):
    fuse=shutil.which("fuse-overlayfs")
    unmount=shutil.which("fusermount3") or shutil.which("fusermount")
    require(fuse and unmount and Path("/dev/fuse").exists(),
            "copy-on-write recovery requires fuse-overlayfs, fusermount and /dev/fuse")
    upper,work,view=(run/n for n in ("upper","work","stage"))
    for p in (package,upper,work,view):
        require(not any(c in str(p) for c in ",:\\\n"),
                "overlay paths must not contain commas, colons, backslashes or newlines")
    for p in (upper,work,view):
        p.mkdir(mode=0o700)
    options=f"lowerdir={package},upperdir={upper},workdir={work}"
    with (run/"overlay.log").open("w") as log:
        proc=subprocess.Popen([fuse,"-f","-o",options,str(view)],
                              stdout=log,stderr=subprocess.STDOUT)
        try:
            deadline=time.monotonic()+15
            while not os.path.ismount(view):
                require(proc.poll() is None and time.monotonic()<deadline,
                        "overlay mount failed; see "+str(run/"overlay.log"))
                time.sleep(0.1)
            yield view
        finally:
            if os.path.ismount(view):
                result=subprocess.run([unmount,"-u",str(view)],capture_output=True,text=True)
                if result.returncode:
                    # Do not terminate an active filesystem server.
                    print("REFERENCE_OVERLAY_STILL_MOUNTED",view,file=sys.stderr,flush=True)
                    raise RuntimeError("overlay busy; unmount after all title processes exit: "+str(view))
            if proc.poll() is None:
                proc.terminate()
                try:proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()

REQUIRED_RUN_OPTIONS = frozenset({"--backend","--proton","--prefix","--offline","--log-file"})
OPTIONAL_RUN_OPTIONS = frozenset({"--require-current-provider","--overlay","--prepare-only"})

def parse_run_help(help_text):
    # Read declared argparse option rows, not prose mentioning flags.
    options=set()
    for line in help_text.splitlines():
        if not re.match(r"^\s+-(?:-|[A-Za-z](?:,|\s))",line):
            continue
        declaration=re.split(r"\s{2,}",line.strip(),maxsplit=1)[0]
        options.update(re.findall(r"(?<![\w-])--[A-Za-z0-9][A-Za-z0-9-]*(?=[\s=,]|$)",declaration))
    return options

def select_python(explicit, source, root):
    # The executable's invocation path determines pyvenv.cfg discovery.
    # Resolving the final symlink silently switches venvs to system Python.
    if explicit is not None:
        candidates=[explicit.expanduser().absolute()]
    else:
        candidates=[source/".venv/bin/python",root/"TuxBox/.venv/bin/python"]
    for path in candidates:
        if path.is_file() and os.access(path,os.X_OK):
            return path
    raise ValueError("existing TuxBox Python environment required; specify --python")

def launcher_capabilities(python,source,env):
    result=subprocess.run([str(python),str(source/"tuxbox.py"),"run","--help"],
                          cwd=source,env=env,capture_output=True,text=True,timeout=30)
    require(result.returncode==0,"launcher capability probe failed: "+result.stderr[-2000:])
    return parse_run_help(result.stdout)

def command(python,source,package,proton,prefix,log,prepare,capabilities):
    missing=REQUIRED_RUN_OPTIONS-capabilities
    require(not missing,"launcher missing required options: "+", ".join(sorted(missing)))
    argv=[str(python),str(source/"tuxbox.py"),"run","--backend","proton",
          "--proton",str(proton),"--prefix",str(prefix),"--offline","--log-file",str(log)]
    if "--require-current-provider" in capabilities:
        argv.append("--require-current-provider")
    if prepare:
        require("--prepare-only" in capabilities,"launcher has no prepare-only operation")
        argv.append("--prepare-only")
    elif "--overlay" in capabilities:
        argv.append("--overlay")
    return argv+[str(package/EXE)]
def verified_compiler(path,expected):
    require((path is None)==(expected is None),
            "--xshader and --xshader-sha256 must be supplied together")
    if path is None:return None
    require(len(expected)==64 and all(c in "0123456789abcdef" for c in expected),
            "invalid compiler SHA-256")
    path=path.expanduser().resolve(strict=True)
    require(regular(path) and os.access(path,os.X_OK),"compiler is not a regular executable")
    require(sha(path)==expected,"compiler identity mismatch")
    return dict(path=str(path),sha256=expected,selection="explicit",runtime_use_verified=False)

def environment(home):
    # Never carry native Vulkan provider configuration into a D3D12 session.
    env={k:v for k,v in os.environ.items() if not k.startswith("WORMHOLE_NATIVE_")
         and k not in ("TUXBOX_XSHADER","WINEPREFIX","WINEDLLOVERRIDES","PROTONPATH","VKD3D_CONFIG","VK_INSTANCE_LAYERS","VK_LAYER_PATH")}
    # Handled illegal instructions can emit millions of SEH warnings. Keep
    # provider milestones and errors, and allow explicit diagnostic overrides.
    env.setdefault("WINEDEBUG","-all,err+all,warn+debugstr")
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
    p.add_argument("--recover",action="store_true",help="stage providers in an isolated copy-on-write view")
    p.add_argument("--original-view",action="store_true",help="use explicit original local package as copy-on-write lower layer")
    p.add_argument("--xshader",type=Path,help="explicit previously qualified local reference compiler")
    p.add_argument("--xshader-sha256",help="required SHA-256 of selected compiler")
    p.add_argument("--expected-revision")
    p.add_argument("--expected-exe-sha256",default=EXE_SHA)
    mode=p.add_mutually_exclusive_group()
    mode.add_argument("--launch",action="store_true")
    mode.add_argument("--prepare-only",action="store_true")
    a=p.parse_args()
    compiler=verified_compiler(a.xshader,a.xshader_sha256)
    require(compiler is None or a.launch or a.prepare_only,"compiler override requires a launch mode")
    root=a.root.expanduser().resolve(strict=True)
    original=a.original.expanduser().resolve()
    get=lambda n:getattr(a,n).expanduser().resolve(strict=True) if getattr(a,n) else None
    if a.original_view:
        require(a.recover and (a.launch or a.prepare_only),
                "--original-view requires --recover and a launch mode")
        require(a.package is None,"--original-view cannot be combined with --package")
        require(not root.is_relative_to(original) and not original.is_relative_to(root),
                "run root and original package must be separate")
        source,package,revision=original_view_inputs(get("source"),original,a.expected_revision)
    elif a.recover:
        require(a.launch or a.prepare_only,"--recover requires --launch or --prepare-only")
        source,package,revision=recovery_inputs(get("source"),get("package"),original,a.expected_revision)
    else:
        diagnostics={}
        pairs=locate(root,original,get("source"),get("package"),diagnostics)
        print("REFERENCE_DISCOVERY",json.dumps(diagnostics),flush=True)
        if a.expected_revision:pairs=[row for row in pairs if row[2]==a.expected_revision]
        for s,pkg,rev in pairs:print("REFERENCE_PAIR",json.dumps(dict(source=str(s),package=str(pkg),revision=rev)),flush=True)
        require(pairs,"no matching local checkout and staged package; provide --source and --package")
        if not (a.launch or a.prepare_only):return 0
        pinned=[row for row in pairs if row[2]==PIN]
        selected=pinned or pairs
        require(len(selected)==1,"multiple matched pairs; select --source and --package from the inventory")
        source,package,revision=selected[0]
    resources=resource_inventory(package)
    print("REFERENCE_RESOURCE_PREFLIGHT",json.dumps(resources),flush=True)
    require(sha(package/EXE)==a.expected_exe_sha256,"game executable hash differs from requested build")
    proton=get("proton") or home/".local/share/Steam/compatibilitytools.d/GE-Proton11-14-x86_64"
    prefix=get("prefix") or (package.parent/"prefix" if (package.parent/"prefix").is_dir()
                            else root/"arch-round105c-r1.VVPmtqtn/prefix")
    require(prefix.is_dir() and not prefix.is_relative_to(package) and not prefix.is_relative_to(original),
            "existing reference prefix required; specify --prefix")
    require(os.access(proton/"proton",os.X_OK),"existing GE-Proton required; specify --proton")
    python=select_python(a.python,source,root)
    print("REFERENCE_PYTHON",str(python),flush=True)
    require(shutil.disk_usage(prefix).free>=8*1024**3,"less than 8 GiB free in reference prefix filesystem")
    require(subprocess.run(["unshare","-Urn","true"],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL).returncode==0,
            "offline namespace unavailable")
    env=environment(home)
    if compiler is not None:
        env["TUXBOX_XSHADER"]=compiler["path"]
        print("REFERENCE_COMPILER",json.dumps(compiler),flush=True)
    capabilities=launcher_capabilities(python,source,env)
    # Validate the full command before allocating or mounting a recovery view.
    command(python,source,package,proton,prefix,Path("runtime.log"),a.prepare_only,capabilities)
    print("REFERENCE_LAUNCHER_CAPABILITIES",json.dumps(dict(
        supported=sorted(capabilities),optional_missing=sorted(OPTIONAL_RUN_OPTIONS-capabilities))),flush=True)
    os.umask(0o077)
    run=Path(tempfile.mkdtemp(prefix="wormhole-reference.",dir=root))
    report=dict(backend="tuxbox_d3d12_vkd3d",reference_revision=revision,documented_pin=revision==PIN,
        providers=inventory(source/"build",PROVIDERS),exe_sha256=a.expected_exe_sha256,
        source=str(source),package=str(package),prefix=str(prefix),proton=str(proton),python=str(python),
        recovery=a.recover,original_view=a.original_view,offline_requested=True,prepare_only=a.prepare_only,gameplay_verified=False,
        resource_preflight=resources,compiler_override=compiler,
        launcher_capabilities=sorted(capabilities),
        launcher_provider_guard="--require-current-provider" in capabilities,
        wrapper_provider_inventory_verified=False)
    receipt=run/"reference-receipt.json"
    def save():
        receipt.write_text(json.dumps(report,indent=2)+"\n")
    save()
    print("REFERENCE_RUN",run,flush=True)
    try:
        with (recovery_view(package,run) if a.recover else nullcontext(package)) as stage:
            if a.recover:
                report["recovered_providers"]=recover_providers(source,stage,allow_missing=a.original_view)
                print("REFERENCE_RECOVERED",json.dumps(report["recovered_providers"]),flush=True)
            require(sha(stage/EXE)==a.expected_exe_sha256,"executable changed before launch")
            require(resource_inventory(stage)==resources,"resource inventory changed before launch")
            require(matching(source,stage),"provider inventory changed before launch")
            if compiler is not None:
                require(verified_compiler(Path(compiler["path"]),compiler["sha256"])==compiler,
                        "compiler changed before launch")
            report["stage"]=str(stage)
            report["wrapper_provider_inventory_verified"]=True
            save()
            result=subprocess.run(command(python,source,stage,proton,prefix,run/"runtime.log",a.prepare_only,capabilities),
                                  cwd=source,env=env)
            report["exit"]=result.returncode
    except BaseException as exc:
        report["error"]=str(exc)
        raise
    finally:
        save()
        print("REFERENCE_RECEIPT",receipt,flush=True)
    return result.returncode
if __name__=="__main__":
    try:sys.exit(main())
    except (OSError,ValueError,RuntimeError,subprocess.SubprocessError) as exc:
        sys.exit("REFERENCE_BLOCKED: "+str(exc))
