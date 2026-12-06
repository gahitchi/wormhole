#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Reuse reference archive checks and rebind native asset roots without copying.
No provider, executable, receipt or original package is modified.
"""
import hashlib
from pathlib import Path
import runpy

REFERENCE = Path(__file__).resolve().parents[2]/"integration/tuxbox/reference_play.py"
ENTRY = "game_scarlett_master.exe"

def require(ok, message):
    if not ok:
        raise ValueError(message)

def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream,"sha256").hexdigest()

def inventory(original):
    # The reference launcher remains a standalone downloadable script.
    # Load its pure archive validator without running its CLI.
    return runpy.run_path(str(REFERENCE))["resource_inventory"](original)

def record(path):
    require(not path.is_symlink() and (path.is_dir() or path.is_file()),
            "invalid original asset root: "+path.name)
    s=path.stat()
    return dict(name=path.name,source=str(path),kind="directory" if path.is_dir() else "file",
                device=s.st_dev,inode=s.st_ino,size=s.st_size,mtime_ns=s.st_mtime_ns)

def rebind(records, hashes, original, expected=None):
    original=Path(original).resolve(strict=True)
    require(original.is_dir(),"original resource root must be a directory")
    entries=[r for r in records if r["name"].casefold()==ENTRY]
    require(len(entries)==1 and entries[0]["kind"]=="file","expected native title entry")
    entry=entries[0]["name"]
    exe=original/entry
    require(exe.is_file() and not exe.is_symlink() and entry in hashes
            and sha(exe)==hashes[entry],"original executable identity differs from accepted native entry")
    observed=inventory(original)
    if expected is not None:
        require(observed==expected,"original archive inventory changed")
    roots={Path(n).parts[0] for n in observed["archive_sizes"]}
    require(len({n.casefold() for n in roots})==len(roots),"case-insensitive archive root collision")
    by_name={r["name"].casefold():r for r in records}
    require(len(by_name)==len(records),"case-insensitive native layout collision")
    protected={n.casefold() for n in hashes}
    for name in sorted(roots):
        key=name.casefold()
        old=by_name.get(key)
        new=record(original/name)
        require(key not in protected and (old is None or old["kind"]==new["kind"]),
                "archive root would replace a protected or incompatible entry: "+name)
        if old is not None:
            require(old["name"]==name,"archive root case mismatch")
        by_name[key]=new
    for key,row in by_name.items():
        if key.endswith(".rpf"):
            require(row["name"] in roots,"native layout contains an archive absent from original")
    result=list(by_name.values())
    require(all(r in result for r in records if r["name"].casefold() in protected
                or r["kind"]=="provider"),"native module identity changed")
    return result, observed

def validate(records):
    # Check every archive through its actual source root (not placeholder
    # paths or directory sizes). Reuse the reference validator on directories
    # with archives; plain non-archive directories need not contain any.
    import os
    roots={}
    for row in records:
        p=Path(row["source"])
        if row["kind"]=="directory":
            require(p.is_dir() and not p.is_symlink(),"invalid resource directory")
            has_archive=False
            for base,dirs,files in os.walk(p,followlinks=False,
                    onerror=lambda e: (_ for _ in ()).throw(e)):
                if any(Path(n).suffix.lower()==".rpf" for n in files):
                    has_archive=True
                    break
            if has_archive:
                for name,length in inventory(p)["archive_sizes"].items():
                    roots[row["name"]+"/"+name]=length
        elif row["name"].lower().endswith(".rpf"):
            require(p.is_file() and not p.is_symlink() and p.stat().st_size>0,
                    "empty or invalid native resource archive: "+row["name"])
            with p.open("rb") as stream:
                require(bool(stream.read(1)),"unreadable native resource archive")
            roots[row["name"]]=p.stat().st_size
    require(roots,"no native resource archives")
    return dict(archive_count=len(roots),archive_bytes=sum(roots.values()),
                empty_archives=0,completeness_verified=False,archive_sizes=roots)
