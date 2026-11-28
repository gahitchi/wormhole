#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Compose reviewed patches in a disposable public provider checkout.
Not a reconstruction of the private staged overlays or launcher/compiler mix.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile

PIN = "4907e11072230a2b6256c969dbd00b6180289df6"
TREE = "754dcf6c60cb54ac663c3bc8304ba47c1dc61d69"
STEPS = [
    ("pipeline_admission", None), ("borrowed_shader", None),
    ("pipeline_bytes", None), ("pipeline_wait", None),
    ("pipeline_telemetry", None), ("pipeline_classes", None),
    ("memory_observation", None), ("render_heap_publication", None),
    ("lazy_textures", "8fce45f0e7bfd96af7639f82e18322195e9f2903"),
    ("recovery_lookup", None),
    ("texture_digests", "cba382c4545575dc23e296e70c0e4a3de5608026"),
    ("phase1_memory", "8aa4339b24d3d8cef641acfb80a72cb93183e71f"),
    ("xmem_accounting", None),
    ("bounded_readback", None),
    ("saved_pages", None),
]

def git(root,*args):
    return subprocess.check_output(["git","-C",str(root),*args]).decode().strip()

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def apply_candidate(engine, candidate):
    manifest=json.loads((candidate/"manifest.json").read_text())
    rows=manifest.get("files",manifest)
    actual={p.relative_to(candidate/"after").as_posix()
            for p in (candidate/"after").rglob("*") if p.is_file()}
    if actual!=set(rows):
        raise ValueError("candidate file set mismatch")
    for name,row in rows.items():
        path=Path(name)
        if path.is_absolute() or not path.parts or ".." in path.parts:
            raise ValueError("unsafe candidate path")
        dst=engine/path
        if dst.is_symlink() or any(parent.is_symlink() for parent in dst.parents if parent!=engine and engine in parent.parents):
            raise ValueError(f"symlink in destination {name}")
        before=row["before"]
        if before is None:
            if dst.exists():
                raise ValueError(f"unexpected preexisting {name}")
        elif not dst.is_file() or sha(dst)!=before or sha(candidate/"before"/path)!=before:
            raise ValueError(f"before hash mismatch {name}")
        if sha(candidate/"after"/path)!=row["after"]:
            raise ValueError(f"after hash mismatch {name}")
    for name in sorted(rows):
        dst=engine/name
        dst.parent.mkdir(parents=True,exist_ok=True)
        shutil.copyfile(candidate/"after"/name,dst)
    return rows

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("public_source",type=Path)
    p.add_argument("receipts",type=Path)
    a=p.parse_args()
    source=a.public_source.resolve()
    receipts=a.receipts.resolve()
    repo=Path(__file__).resolve().parents[2]
    engine=repo/"engine"
    if engine.exists() or engine.is_symlink() or receipts.exists() or source==engine or engine in receipts.parents:
        p.error("requires a fresh disposable engine and receipts directory")
    if git(source,"rev-parse","HEAD")!=PIN or git(source,"rev-parse","HEAD^{tree}")!=TREE:
        raise ValueError("provider pin/tree mismatch")
    if git(source,"status","--porcelain","--untracked-files=all"):
        raise ValueError("public source not clean")
    for _,pin in STEPS:
        if pin:
            git(source,"cat-file","-e",pin+"^{commit}")
    receipts.mkdir(mode=0o700,parents=True)
    tar=receipts/"source.tar"
    with tar.open("wb") as stream:
        subprocess.run(["git","-C",str(source),"archive","--format=tar",PIN],stdout=stream,check=True)
    engine.mkdir()
    with tarfile.open(tar) as stream:
        stream.extractall(engine,filter="data")
    tar.unlink()
    report={"scope":"public provider pin with sequential reviewed ports; excludes private staged files and private launcher/compiler composition","base":PIN,"steps":[]}
    for name,pin in STEPS:
        out=receipts/name
        cmd=[sys.executable,str(repo/"integration/tuxbox"/f"prepare_{name}.py"),str(engine),str(out)]
        if pin:
            cmd+=["--upstream",str(source)]
        subprocess.run(cmd,check=True)
        rows=apply_candidate(engine,out)
        report["steps"].append({"name":name,"files":rows})
    (receipts/"composition.json").write_text(json.dumps(report,indent=2)+"\n")
    print("PASS: composed",len(STEPS),"public patch stages; not private runtime reproduction")

if __name__=="__main__":
    main()
