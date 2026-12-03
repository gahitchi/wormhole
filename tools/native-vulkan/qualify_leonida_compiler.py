#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Pinned external compiler acquisition and bounded V03 ABI qualification.

Only independent synthetic shader listings; no game data. Run in a fresh
receipt directory. The pinned public upstream source is executed locally.
"""
import argparse
import hashlib
import json
import pathlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
from binary_input import assemble_fixture, decode_binary

PIN = "05b8a67a96c16eb026177cc0d9278a9fba4d7a39"
TREE = "0f038ae6c6fdb4fd2ef765367a7bd4593e05b997"
TRANSLATOR = "67b697aeca75d300b0c26f508d0e934c0d9d4e78"


def git(repo, *args, timeout=None):
    return subprocess.check_output(["git", "-C", str(repo), *args], timeout=timeout)


def require(condition, msg):
    if not condition:
        raise RuntimeError(msg)


def sha(path):
    digest=hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024*1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def export(repo, target, *, deadline=None, _snapshot=None):
    """Materialize exact Git blobs, not archive or checkout filtered bytes.

    Attributes such as export-subst, export-ignore and EOL conversions
    can make git archive unsuitable for verifying a raw Git inventory.
    Preflight sizes using batch-check, then fetch unfiltered blob bytes
    in one bounded batch. Preserve executable modes from the pinned tree.
    """
    if _snapshot is None:
        modes = {}
        inventory = source_inventory(repo, deadline, modes=modes)
    else:
        # Internal snapshot obtained from the exact pinned Git tree by
        # reusable_export in this same invocation.
        inventory, modes = _snapshot
    names = list(inventory)
    request = "".join(inventory[name] + "\n" for name in names).encode("ascii")

    def batch(option):
        timeout = None if deadline is None else deadline - time.monotonic()
        require(timeout is None or timeout > 0, "compiler export deadline exceeded")
        return subprocess.check_output(["git", "-C", str(repo), "cat-file", option],
                                       input=request, timeout=timeout)

    headers = batch("--batch-check").splitlines()
    require(len(headers) == len(names), "compiler blob header count mismatch")
    sizes = []
    total = 0
    for name, header in zip(names, headers):
        fields = header.split()
        require(len(fields) == 3 and fields[0] == inventory[name].encode("ascii")
                and fields[1] == b"blob" and fields[2].isdigit(),
                "invalid compiler blob header")
        size = int(fields[2])
        total += size
        require(total <= 64 * 1024 * 1024, "upstream source export too large")
        sizes.append(size)
    data = batch("--batch")
    require(len(data) <= total + len(names) * 128, "unexpected compiler blob batch extent")
    target.mkdir(mode=0o700)
    at = 0
    for name, header, size in zip(names, headers, sizes):
        require(deadline is None or time.monotonic() < deadline, "compiler export deadline exceeded")
        prefix = header + b"\n"
        require(data.startswith(prefix, at), "compiler blob batch header mismatch")
        at += len(prefix)
        raw = data[at:at+size]
        at += size
        require(len(raw) == size and data[at:at+1] == b"\n", "truncated compiler blob batch")
        at += 1
        digest = hashlib.sha1(b"blob " + str(size).encode() + b"\0")
        digest.update(raw)
        oid = digest.hexdigest()
        require(oid == inventory[name], "compiler blob mismatch: " + name)
        dest = target / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open("xb") as stream:
            stream.write(raw)
        dest.chmod(0o700 if modes[name] == b"100755" else 0o600)
    require(at == len(data), "unexpected trailing compiler blob bytes")


def source_inventory(repo, deadline, *, modes=None):
    """Get the full regular-file inventory from the pinned Git commit."""
    def checked(*args):
        timeout = None if deadline is None else deadline - time.monotonic()
        require(timeout is None or timeout > 0, "compiler inventory deadline exceeded")
        return git(repo, *args, timeout=timeout)
    require(checked("rev-parse", PIN + "^{tree}").decode().strip() == TREE,
            "upstream tree mismatch")
    data = checked("ls-tree", "-r", "-z", PIN, "--", "tools", "LICENSE")
    require(len(data) <= 4 * 1024 * 1024, "compiler inventory too large")
    result = {}
    for item in data.split(b"\0"):
        if not item:
            continue
        header, name = item.split(b"\t", 1)
        mode, kind, oid = header.split()
        name = name.decode("utf-8")
        p = pathlib.PurePosixPath(name)
        require(not p.is_absolute() and ".." not in p.parts and p.as_posix() == name
                and (p.parts[0] == "tools" or p.parts == ("LICENSE",))
                and mode in (b"100644", b"100755") and kind == b"blob"
                and len(oid) == 40 and all(c in b"0123456789abcdef" for c in oid)
                and name not in result, "unexpected compiler tree entry")
        result[name] = oid.decode("ascii")
        if modes is not None:
            modes[name] = mode
    require(len(result) <= 16384 and "LICENSE" in result
            and result.get("tools/rdna2spirv.py") == TRANSLATOR
            and "tools/rdna2_decode.py" in result, "compiler inventory mismatch")
    return result


def verify_source_export(target, inventory, deadline):
    """Reject missing, extra, linked or altered source before executing it."""
    import os
    import stat
    require(stat.S_ISDIR(target.lstat().st_mode), "invalid compiler export root")
    dirs = {p.as_posix() for name in inventory
            for p in pathlib.PurePosixPath(name).parents if p != pathlib.PurePosixPath(".")}
    observed = set()
    total = 0
    for root, children, files in os.walk(target, followlinks=False):
        root = pathlib.Path(root)
        for name in children:
            p = root / name
            require(stat.S_ISDIR(p.lstat().st_mode)
                    and p.relative_to(target).as_posix() in dirs, "unexpected compiler directory")
        for name in files:
            require(deadline is None or time.monotonic() < deadline, "compiler verification deadline exceeded")
            p = root / name
            relative = p.relative_to(target).as_posix()
            info = p.lstat()
            require(relative in inventory and stat.S_ISREG(info.st_mode)
                    and info.st_nlink == 1, "unexpected compiler file")
            total += info.st_size
            require(total <= 64 * 1024 * 1024, "compiler export size limit")
            digest = hashlib.sha1(b"blob " + str(info.st_size).encode() + b"\0")
            remaining = info.st_size
            with p.open("rb") as stream:
                while remaining:
                    require(deadline is None or time.monotonic() < deadline, "compiler verification deadline exceeded")
                    raw = stream.read(min(remaining, 1024*1024))
                    require(bool(raw), "compiler file size changed")
                    digest.update(raw)
                    remaining -= len(raw)
                require(not stream.read(1), "compiler file size changed")
            blob = digest.hexdigest()
            require(blob == inventory[relative], "compiler blob mismatch: " + relative)
            observed.add(relative)
    require(observed == set(inventory), "compiler export inventory mismatch")


def acquire_cache_lock(stream, mode, deadline):
    """Bound cache contention by the caller's monotonic deadline."""
    import fcntl
    while True:
        require(deadline is None or time.monotonic() < deadline, "compiler cache lock deadline exceeded")
        try:
            fcntl.flock(stream.fileno(), mode | fcntl.LOCK_NB)
            return
        except BlockingIOError:
            time.sleep(0.01 if deadline is None else min(0.01, max(0, deadline - time.monotonic())))


def reusable_export(repo, cache, *, deadline=None):
    """Share one verified source export per pin in a private local cache.

    The cache is not a security boundary against the same operating-system
    user. No source or shader bytes are uploaded. All callers verify against
    the pinned Git inventory; no cached manifest is trusted.
    """
    import fcntl
    import os
    import stat
    cache = pathlib.Path(cache)
    require(cache.is_absolute(), "compiler cache must be absolute")
    info = cache.lstat()
    require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
            and not info.st_mode & 0o077, "compiler cache must be private")
    target = cache / (".compiler-source-" + PIN)
    lock = cache / (".compiler-source-" + PIN + ".lock")
    fd = os.open(lock, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
    with os.fdopen(fd, "rb+") as stream:
        info = os.fstat(stream.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
                and info.st_nlink == 1 and not info.st_mode & 0o077, "invalid compiler cache lock")
        # Git objects are immutable inputs to this operation; inventory
        # construction does not need the publication lock.
        modes = {}
        inventory = source_inventory(repo, deadline, modes=modes)
        acquire_cache_lock(stream, fcntl.LOCK_SH, deadline)
        if os.path.lexists(target):
            verify_source_export(target, inventory, deadline)
            return target, True
        # Release the shared lock before taking exclusive ownership. Another
        # publisher may win in between; repeat the existence/integrity check.
        fcntl.flock(stream.fileno(), fcntl.LOCK_UN)
        acquire_cache_lock(stream, fcntl.LOCK_EX, deadline)
        if os.path.lexists(target):
            verify_source_export(target, inventory, deadline)
            return target, True
        with tempfile.TemporaryDirectory(prefix=".compiler-export-", dir=cache) as tmp:
            stage = pathlib.Path(tmp) / "source"
            export(repo, stage, deadline=deadline, _snapshot=(inventory, modes))
            verify_source_export(stage, inventory, deadline)
            stage.rename(target)
        return target, False


def run(argv, log, timeout=180):
    p = subprocess.run([str(x) for x in argv], stdout=subprocess.PIPE,
                       stderr=subprocess.STDOUT, text=True, timeout=timeout)
    log.write_text(p.stdout)
    print(p.stdout, end="")
    require(p.returncode == 0, f"command failed ({p.returncode}): {argv[0]}")


def fixtures(root, upstream, binary):
    root.mkdir()
    listings = root / "disasm"
    listings.mkdir()
    (root / "fspx").mkdir()
    for wave in (32, 64):
        name = f"cs_wave{wave}"
        lines = ["v_lshlrev_b32 v1, 2, v0"]
        if wave == 64:
            lines += ["v_readlane_b32 s2, v0, 40", "v_mov_b32 v2, s2",
                      "global_store_dword v1, v2, s[0:1]"]
        else:
            lines += ["global_store_dword v1, v0, s[0:1]"]
        lines += ["s_endpgm"]
        listing = listings / (name + ".s")
        if binary:
            code = root / (name + ".bin")
            assemble_fixture(lines, wave, code)
            decode_binary(upstream, code, wave, listing)
        else:
            listing.write_text("; " + name + "\n" + "".join("\t" + line + "\n" for line in lines))
        # Two input SGPRs for a guest VA, x thread ID in v0. Metadata is
        # deliberately synthetic, not a copied FSSM/FSPX program.
        (root / "fspx" / (name + ".json")).write_text(json.dumps(
            {"rsrc2": 4, "threads": [wave, 1, 1], "wave32": wave == 32}))
        (root / (name + ".dxbc")).write_bytes(b"DXBC" + bytes(28))
    return listings


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", type=pathlib.Path, required=True)
    p.add_argument("--out", type=pathlib.Path, required=True)
    p.add_argument("--binary", action="store_true", help="Assemble and decode actual RDNA2 machine words")
    p.add_argument("--software-integer", action="store_true", help="Separate integer-only profile for software Vulkan")
    a = p.parse_args()
    source, out = a.source.resolve(), a.out.resolve()
    require(source != out and source not in out.parents, "output must be outside source checkout")
    for tool in ("git", "spirv-as", "spirv-val", "spirv-dis"):
        require(shutil.which(tool), f"missing prerequisite: {tool}")
    out.mkdir(parents=True, exist_ok=False)
    upstream = out / "upstream"
    export(source, upstream)
    compiler = upstream / "tools/rdna2spirv.py"
    listings = fixtures(out / "inputs", upstream, a.binary)
    records = []
    for mode in ("full", "tail"):
        dest = out / mode
        args = [sys.executable, "-I", compiler, listings, "--out", dest,
                "--wave64-emulate", "--wave64-graphics", "error", "--assembler", "python"]
        if a.software_integer:
            args += ["--no-float-controls"]
        if mode == "tail":
            args += ["--pc-tail-ubo"]
        run(args, out / (mode + "-compile.log"))
        index = json.loads((dest / "index.json").read_text())
        require(set(index) == {"cs_wave32", "cs_wave64"}, f"{mode}: missing or extra module")
        for wave in (32, 64):
            name = f"cs_wave{wave}"
            meta = index[name]
            module = dest / (name + ".spv")
            require(module.is_file() and 20 <= module.stat().st_size <= 16*1024*1024,
                    f"{name}: invalid module size")
            require("error" not in meta and meta.get("stage") == "cs"
                    and meta.get("wave64") is (wave == 64)
                    and meta.get("local_size") == [wave, 1, 1]
                    and meta.get("user_sgprs") == 2, f"{name}: wrong stage/wave/user-data metadata")
            require(meta.get("src_sha256") == sha(listings / (name + ".s")),
                    f"{name}: source identity mismatch")
            require("PhysicalStorageBufferAddresses" in meta.get("capabilities", []),
                    f"{name}: physical addressing not declared")
            require(meta.get("bindings") == [], f"{name}: unexpected set-0 descriptors")
            controls = set(meta.get("float_controls", []))
            require(controls == (set() if a.software_integer else
                    {"shaderSignedZeroInfNanPreserveFloat32", "shaderDenormPreserveFloat16"}),
                    f"{name}: wrong float-control profile")
            require(meta.get("push_constant_bytes") == (144 if mode == "full" else 128),
                    f"{name}: unexpected push constant size")
            if mode == "tail":
                require(meta.get("pc_tail") == {"set": 1, "binding": 0, "bytes": 16},
                        f"{name}: missing UBO tail contract")
            if wave == 64:
                require(meta.get("wave64_exchange") == "workgroup" and
                        meta.get("subgroup_size") is None, "wave64 native-subgroup dependency")
            else:
                require(meta.get("subgroup_size") == 32, "wave32 metadata mismatch")
            run(["spirv-val", "--target-env", "vulkan1.3", module],
                dest / (name + "-validate.log"))
            run(["spirv-dis", module, "-o", dest / (name + ".dis")],
                dest / (name + "-dis.log"))
            records.append({"mode": mode, "shader": name, "sha256": sha(module),
                            "metadata": meta, "code_sha256": sha(out/"inputs"/(name+".bin")) if a.binary else None,
                            "expected_words": list(range(32)) if wave == 32 else [40]*64})
    receipt = {"scope": "synthetic_listing_translation_only", "software_integer": a.software_integer, "input_kind": "rdna2_binary" if a.binary else "listing", "upstream_commit": PIN,
               "upstream_tree": TREE, "translator_sha256": sha(compiler),
               "gpu_execution_verified": False, "records": records}
    (out / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    # Keep upstream source separately, not in the small portable receipt.
    with tarfile.open(out / "compiler-receipt.tar.gz", "w:gz") as archive:
        for name in ("inputs", "full", "tail", "full-compile.log", "tail-compile.log", "receipt.json"):
            archive.add(out / name, arcname=name)
    print("V03 COMPILER CONTRACT PASS modules=4 gpu_execution_verified=false")
    if a.binary: print("V03 BINARY PASS independently_assembled=2 decoded=2 translated=4")
    print("Return", out / "compiler-receipt.tar.gz")


if __name__ == "__main__":
    main()
