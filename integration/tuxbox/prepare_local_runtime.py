#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Assemble an ignored, private engine tree from exact local Git sources."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tarfile
import tempfile

PINS = {
    "provider": ("4907e11072230a2b6256c969dbd00b6180289df6",
                 "754dcf6c60cb54ac663c3bc8304ba47c1dc61d69"),
    "compiler": ("1f86cb9c200946df2b80c696c892da1fea18a0ec",
                 "4be272adc95273eae15e859db1f027f898dbad95"),
    "launcher": ("d35d3bb374fa0d225eb057c69a221a376574c2bb",
                 "698fd54d821aa4133bd77bd1e1a6b697bc54bc0e"),
}
EXPECTED = {
    "runtime/d3d12/src/big_stack.rs",
    "runtime/d3d12/src/commands/depth.rs",
    "runtime/d3d12/src/device.rs",
    "runtime/d3d12/src/device/allocation.rs",
    "runtime/d3d12/src/device/compute.rs",
    "runtime/d3d12/src/device/compute_scene.rs",
    "runtime/d3d12/src/device/descriptor_paging.rs",
    "runtime/d3d12/src/device/descriptor_paging/lookup.rs",
    "runtime/d3d12/src/device/native_capture.rs",
    "runtime/d3d12/src/device/placement.rs",
    "runtime/d3d12/src/device/placement/upload.rs",
    "runtime/d3d12/src/tests/big_stack.rs",
    "runtime/d3d12/src/tests/device/placement/contents.rs",
    "runtime/dxbc/src/image_writes.rs",
    "runtime/dxbc/src/tests/image_writes.rs",
    "runtime/xmem/src/shared_pages.rs",
}

def git(root, *args):
    return subprocess.check_output(["git", "-C", str(root), *args],
                                   env={**os.environ, "GIT_OPTIONAL_LOCKS": "0"})

def check(ok, message):
    if not ok:
        raise RuntimeError(message)

def entries(raw, *, index=False):
    result = {}
    for item in raw.split(b"\0"):
        if not item:
            continue
        meta, name = item.split(b"\t", 1)
        fields = meta.decode("ascii").split()
        if index:
            mode, sha, stage = fields
            check(stage == "0", "unmerged index")
        else:
            mode, typ, sha = fields
            check(typ == "blob", "unsupported submodule or non-blob entry")
        path = name.decode("utf-8")
        check(not path.startswith("/") and all(p not in ("", ".", "..")
              for p in path.split("/")), "unsafe path")
        result[path] = (mode, sha)
    return result

def source_state(root, role):
    head, tree = PINS[role]
    check(git(root, "rev-parse", "HEAD").decode().strip() == head, role + " HEAD changed")
    check(git(root, "rev-parse", "HEAD^{tree}").decode().strip() == tree, role + " tree changed")
    check(not git(root, "diff", "--name-only", "-z"), role + " has unstaged modifications")
    check(not git(root, "ls-files", "--others", "--exclude-standard", "-z"),
          role + " has untracked files")
    base = entries(git(root, "ls-tree", "-r", "-z", "HEAD"))
    index = entries(git(root, "ls-files", "--stage", "-z"), index=True)
    changed = {p for p in base.keys() | index.keys() if base.get(p) != index.get(p)}
    check(changed == (EXPECTED if role == "provider" else set()),
          role + " staged path set changed; review before migration")
    return base, index

def blob_hash(path, mode):
    if mode == "120000":
        check(path.is_symlink(), "expected symlink: " + str(path))
        data = os.fsencode(os.readlink(path))
        return hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest()
    check(mode in ("100644", "100755"), "unsupported mode " + mode)
    check(path.is_file() and not path.is_symlink(), "not a regular file: " + str(path))
    st = path.stat()
    check(bool(st.st_mode & stat.S_IXUSR) == (mode == "100755"),
          "executable bit mismatch: " + str(path))
    digest = hashlib.sha1(b"blob " + str(st.st_size).encode() + b"\0")
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()

def archive(root, dest, scratch, pin, *paths):
    tar = scratch / "source.tar"
    dest.mkdir()
    with tar.open("wb") as stream:
        subprocess.run(["git", "-C", str(root), "archive", "--format=tar", pin,
                        *paths], stdout=stream, check=True)
    with tarfile.open(tar, "r:") as stream:
        stream.extractall(dest, filter="data")
    tar.unlink()

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for role in PINS:
        parser.add_argument("--"+role, required=True, type=Path)
    args = parser.parse_args()
    roots = {role: getattr(args, role).expanduser().resolve() for role in PINS}
    repo = Path(__file__).resolve().parents[2]
    check(Path(git(repo, "rev-parse", "--show-toplevel").decode().strip()) == repo,
          "run from the Wormhole checkout")
    check(len(set(roots.values())) == 3, "component checkouts must be distinct")
    engine = repo / "engine"
    check(not engine.exists() and not engine.is_symlink(), "engine already exists; refusing overwrite")
    check(not git(repo, "ls-files", "-z", "--", "engine"), "engine already tracked")
    state = {role: source_state(roots[role], role) for role in PINS}
    check(git(roots["provider"], "rev-parse", "HEAD:runtime/dxbc") ==
          git(roots["compiler"], "rev-parse", "HEAD:runtime/dxbc"), "DXBC base mismatch")
    exclude = Path(git(repo, "rev-parse", "--path-format=absolute",
                       "--git-path", "info/exclude").decode().strip())
    exclude.parent.mkdir(parents=True, exist_ok=True)
    with exclude.open("a", encoding="utf-8") as stream:
        stream.write("\n/engine/\n/.migration-*/\n")
    check(subprocess.run(["git", "-C", str(repo), "check-ignore", "-q", "engine/"]).returncode == 0,
          "private engine not ignored")
    with tempfile.TemporaryDirectory(prefix=".migration-", dir=repo) as tmp:
        scratch = Path(tmp)
        candidate = scratch / "engine"
        provider = scratch / "provider"
        compiler = scratch / "compiler"
        archive(roots["launcher"], candidate, scratch, PINS["launcher"][0])
        archive(roots["provider"], provider, scratch, PINS["provider"][0], "runtime")
        archive(roots["compiler"], compiler, scratch, PINS["compiler"][0], "tools/shader-compiler")
        shutil.rmtree(candidate / "runtime")
        shutil.move(provider / "runtime", candidate / "runtime")
        shutil.rmtree(candidate / "tools/shader-compiler")
        shutil.move(compiler / "tools/shader-compiler", candidate / "tools/shader-compiler")
        provider_index = state["provider"][1]
        for path in sorted(EXPECTED):
            mode, sha = provider_index[path]
            check(mode in ("100644", "100755"), "unexpected staged mode: " + path)
            out = candidate / path
            out.parent.mkdir(parents=True, exist_ok=True)
            check(not out.is_symlink(), "unexpected symlink at staged path")
            out.write_bytes(git(roots["provider"], "cat-file", "blob", sha))
            out.chmod(0o755 if mode == "100755" else 0o644)
        manifest = {p: v for p, v in state["launcher"][0].items()
                    if not p.startswith(("runtime/", "tools/shader-compiler/"))}
        manifest.update({p: v for p, v in provider_index.items() if p.startswith("runtime/")})
        manifest.update({p: v for p, v in state["compiler"][0].items()
                         if p.startswith("tools/shader-compiler/")})
        for path, (mode, sha) in manifest.items():
            check(blob_hash(candidate / path, mode) == sha, "blob mismatch: " + path)
        actual = {str(p.relative_to(candidate)) for p in candidate.rglob("*")
                  if p.is_file() or p.is_symlink()}
        check(actual == set(manifest), "unexpected extra or omitted snapshot paths")
        for role in PINS:
            check(source_state(roots[role], role) == state[role], role + " changed during migration")
        provenance = {
            "pins": {role: {"head": head, "tree": tree} for role, (head, tree) in PINS.items()},
            "provider_staged": {p: {"mode": provider_index[p][0], "blob": provider_index[p][1]}
                                for p in sorted(EXPECTED)},
            "files": len(manifest),
            "compiler_dependency_note": "Combined compiler uses provider DXBC with two staged changes; exact compiler reference remains the original clean checkout.",
            "publication": "private candidate only; no source or receipts uploaded",
        }
        (candidate / ".wormhole-local-manifest.json").write_text(json.dumps(provenance, indent=2)+"\n")
        candidate.rename(engine)
    print("PASS: private combined source verified against", len(manifest), "Git blobs")
    print("Provider staged files:", len(EXPECTED))
    for role in PINS:
        print(role + ":", PINS[role][0])
    print("Engine:", engine)
    print("Compiler uses locally modified DXBC; original reference remains untouched.")
    print("No build, game launch, commit or upload performed.")

if __name__ == "__main__":
    main()
