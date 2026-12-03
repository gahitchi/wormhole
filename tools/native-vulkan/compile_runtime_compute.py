#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Trusted local runtime compiler bridge for the currently supported compute ABI.

stdin: checked RDNA2 code. stdout: validated SPIR-V bytes only.
No game data is published; temporary input and outputs are removed.
"""
import argparse
import hashlib
import json
import os
import stat
import fcntl
import contextlib
import pathlib
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from qualify_leonida_compiler import PIN, TREE, require, acquire_cache_lock

MAX = 1024 * 1024
CACHE_SCHEMA = 1

@contextlib.contextmanager
def cache_package(raw, software, temporary, source, user_sgprs, *, deadline):
    configured = os.environ.get("WORMHOLE_NATIVE_SHADER_CACHE")
    if not configured:
        yield temporary / "package", False, None
        return
    root = pathlib.Path(configured)
    require(root.is_absolute(), "shader cache must be absolute")
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    metadata = root.lstat()
    require(stat.S_ISDIR(metadata.st_mode) and metadata.st_uid == os.getuid() and
            not metadata.st_mode & 0o077, "shader cache must be a private owned directory")
    # Include the exact tool implementation and compiler/validator identity.
    # The existing compile_rdna2 cache independently rechecks its receipt.
    from qualify_leonida_compiler import git, TRANSLATOR
    from compile_rdna2 import remaining
    identities = git(source, "rev-parse", PIN + "^{tree}", PIN + ":tools/rdna2spirv.py",
                     timeout=remaining(deadline, 15)).decode().splitlines()
    require(identities == [TREE, TRANSLATOR], "compiler source identity mismatch")
    tool_dir = pathlib.Path(__file__).resolve().parent
    validator = subprocess.check_output(["spirv-val", "--version"], text=True,
                                        timeout=remaining(deadline, 15))
    key = {
        "schema": CACHE_SCHEMA,
        "pin": PIN, "tree": TREE,
        "code": hashlib.sha256(raw).hexdigest(),
        "software": software, "user_sgprs": user_sgprs,
        "python": sys.version,
        "validator": validator,
        "bridge": {name: hashlib.sha256((tool_dir / name).read_bytes()).hexdigest()
                   for name in ("compile_runtime_compute.py", "compile_rdna2.py", "binary_input.py",
                                "qualify_leonida_compiler.py")},
    }
    identity = hashlib.sha256(json.dumps(key, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    package = root / identity
    lock_path = root / (identity + ".lock")
    fd = os.open(lock_path, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
    with os.fdopen(fd, "rb+") as lock:
        info = os.fstat(lock.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and
                not info.st_mode & 0o077, "unsafe shader cache lock")
        require(info.st_nlink == 1, "unsafe shader cache lock link count")
        acquire_cache_lock(lock, fcntl.LOCK_EX, deadline)
        hit = package.exists()
        if hit:
            require(package.is_dir() and not package.is_symlink(), "invalid shader cache entry")
            # Refuse symlinks inside cached data. A hit is never used without
            # the compiler receipt, module hash and SPIR-V validator checks.
            for name in ("receipt.json", "shader.spv", "shader.s"):
                p = package / name
                require(p.is_file() and not p.is_symlink(), "invalid shader cache file")
        yield package, hit, validator

# Older pinned compiler revisions omit uses_code_base. Never interpret
# absence as false for arbitrary code. This bounded, straight-line opcode
# subset has no implicit program-counter or code-base operand.
PC_FREE_OPS = frozenset({
    "v_lshlrev_b32", "v_lshrrev_b32", "v_ashrrev_i32",
    "v_mov_b32", "v_add_u32", "v_sub_u32", "v_and_b32", "v_or_b32", "v_xor_b32",
    "s_mov_b32", "s_mov_b64", "s_add_u32", "s_sub_u32",
    "s_and_b32", "s_or_b32", "s_xor_b32", "s_nop", "s_waitcnt",
    "global_load_dword", "global_store_dword", "s_endpgm",
    "s_load_dwordx4", "buffer_store_dword",
})

def validate_pc_free_legacy(meta, listing, raw):
    require(hashlib.sha256(listing).hexdigest() == meta.get("src_sha256"),
            "decoded listing identity mismatch")
    decoded = bytearray()
    for line in listing.decode("utf-8").splitlines():
        if "encoding:" not in line:
            continue
        before, after = line.split("encoding:", 1)
        # Match the single decoded mnemonic, not register names, addresses,
        # or trailing comments. Unknown encodings/instructions reject.
        ops = re.findall(r"\b(?:[sv]_|global_|flat_|buffer_|image_|ds_)[a-z0-9_]+\b", before)
        # LLVM-style encodings are explicit variants of the same mnemonic,
        # not additional opcode families. Never strip arbitrary suffixes.
        canonical = re.sub(r"_(?:e32|e64)$", "", ops[0]) if len(ops) == 1 else ""
        require(canonical in PC_FREE_OPS,
                "legacy reflection: opcode not reviewed for PC-free execution: " +
                (ops[0] if len(ops) == 1 else "ambiguous mnemonic"))
        match = re.match(r"\s*\[([^]]+)\]", after)
        require(match is not None, "missing decoded instruction encoding")
        tokens = [x.strip() for x in match.group(1).split(",")]
        require(len(tokens) in (4, 8, 12, 16) and all(re.fullmatch(r"0x[0-9a-fA-F]{2}", x) for x in tokens),
                "invalid decoded instruction encoding")
        decoded.extend(int(x, 16) for x in tokens)
    require(bool(decoded) and decoded == raw, "decoded instruction extent mismatch")

def validate_root_reads(meta, kinds, listing, raw):
    """Match reflected user reads against the implemented inline ABI.

    No driver-prefix or spill reads, code-base access, descriptor tables,
    image/sampler descriptors, or unclassified SGPR uses are authorized.
    """
    if "uses_code_base" in meta:
        require(meta["uses_code_base"] is False, "shader code-base access unsupported")
    else:
        validate_pc_free_legacy(meta, listing, raw)
    reads = meta.get("user_sgpr_reads")
    require(isinstance(reads, list), "compiler lacks root-read reflection")
    accepted = {"c": {"const32"}, "l": {"ptr64_lo", "ptr32_lo"}, "h": {"ptr64_hi"},
                "t": {"const32", "ptr32_lo"}}
    for read in reads:
        require(isinstance(read, dict) and type(read.get("sgpr")) is int and
                isinstance(read.get("kind"), str), "malformed root-read metadata")
        index, kind = read["sgpr"], read["kind"]
        require(4 <= index < len(kinds) and kind in accepted.get(kinds[index], set()),
                f"unsupported root read s{index} ({kind})")
        if kind in ("ptr64_lo", "ptr64_hi"):
            # Upstream reports the two source registers in low/high order.
            low = index if kind == "ptr64_lo" else index - 1
            require(read.get("pair") == [low, low + 1] and kinds[low:low+2] == "lh",
                    "root address pair crosses parameter boundary")

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", type=pathlib.Path, required=True)
    p.add_argument("--software-integer", action="store_true")
    p.add_argument("--xdat-helper", type=pathlib.Path)
    p.add_argument("--user-sgprs", type=int, default=2)
    p.add_argument("--root-kinds")
    a = p.parse_args()
    require(2 <= a.user_sgprs <= 31, "unsupported user-data size")
    if a.root_kinds is not None:
        require(len(a.root_kinds) == a.user_sgprs and a.root_kinds.startswith("----") and
                all(c in "clht" for c in a.root_kinds[4:]), "invalid inline root layout")
    else:
        require(a.user_sgprs == 2, "nonlegacy layout requires reflection contract")
    os.umask(0o077)
    started = time.monotonic()
    deadline = started + 240
    from compile_rdna2 import remaining
    profile = os.environ.get("WORMHOLE_NATIVE_COMPILER_TIMINGS") == "1"
    def timing(stage, begin):
        if profile:
            print(f"V06 COMPILER_TIMING stage={stage} elapsed_us={round((time.monotonic()-begin)*1000000)}",
                  file=sys.stderr, flush=True)
    raw = sys.stdin.buffer.read(MAX + 1)
    require(0 < len(raw) <= MAX, "invalid runtime input size")
    with tempfile.TemporaryDirectory(prefix="wormhole-runtime-compile-") as tmp:
        t = pathlib.Path(tmp)
        if a.xdat_helper:
            from build_xdat_helper import PIN as XDAT_PIN, TREE as XDAT_TREE, DXBC, sha
            helper = a.xdat_helper.resolve()
            receipt = json.loads((helper.parent / "build-receipt.json").read_text())
            require(receipt["pin"] == XDAT_PIN and receipt["tree"] == XDAT_TREE and receipt["dxbc_tree"] == DXBC and
                    receipt["binary_sha256"] == sha(helper), "XDAT decoder identity mismatch")
            container, decoded = t / "input.dxbc", t / "decoded"
            container.write_bytes(raw)
            subprocess.run([str(helper), str(container), str(decoded)], check=True, stdout=sys.stderr, timeout=remaining(deadline, 30))
            manifest = json.loads((decoded / "manifest.json").read_text())
            variants = manifest["variants"]
            require(manifest["stage"] == 5 and len(variants) == 1, "ambiguous XDAT program")
            v = variants[0]
            require(v["layout"] == 6 and v["slot"] == 11 and v["threads"] == [64, 1, 1] and
                    v["lds_bytes"] == 0 and v["isa_bytes"] == v["data_bytes"], "unsupported XDAT dispatch profile")
            raw = (decoded / "0.isa.bin").read_bytes()
            require(len(raw) == v["isa_bytes"], "XDAT decoded extent mismatch")
        require(0 < len(raw) <= MAX and len(raw) % 4 == 0, "invalid runtime ISA size")
        timing("input", started)
        begin = time.monotonic()
        with cache_package(raw, a.software_integer, t, a.source.resolve(), a.user_sgprs,
                           deadline=deadline) as (out, hit, validator):
            timing("cache_identity_and_lock", begin)
            begin = time.monotonic()
            if hit:
                # The trusted sibling implements the very same key and
                # validation used by its CLI. No secondary Python startup,
                # duplicate validator version query or temporary ISA file.
                from compile_rdna2 import package_key, validate_cached_package
                key = package_key(hashlib.sha256(raw).hexdigest(), 64, [64, 1, 1],
                                  a.user_sgprs, "tail", a.software_integer, validator)
                with contextlib.redirect_stdout(sys.stderr):
                    receipt, module = validate_cached_package(out, key, deadline=deadline, module_limit=MAX)
            else:
                # The bridge is already an isolated Python process. Invoke
                # the trusted package builder directly rather than spawning
                # another interpreter and writing a second copy of the ISA.
                from compile_rdna2 import compile_package
                with contextlib.redirect_stdout(sys.stderr):
                    receipt = compile_package(a.source, raw, out, wave=64,
                                              threads=[64, 1, 1], user_sgprs=a.user_sgprs,
                                              abi="tail", software_integer=a.software_integer,
                                              validator=validator, deadline=deadline,
                                              source_cache=out.parent if validator is not None else None)
            timing("package_hit" if hit else "package_cold", begin)
            begin = time.monotonic()
            meta, key = receipt["metadata"], receipt["key"]
            require(key["pin"] == PIN and key["tree"] == TREE and key["code_sha256"] == hashlib.sha256(raw).hexdigest(), "compiler identity mismatch")
            if not hit:
                from compile_rdna2 import read_bounded
                module = read_bounded(out / "shader.spv", MAX)
                require(20 <= len(module) <= MAX and len(module) % 4 == 0 and
                        receipt["module_sha256"] == hashlib.sha256(module).hexdigest(), "module identity mismatch")
            # Warm modules are the same bounded byte snapshot whose digest
            # was checked before the independent SPIR-V validator ran.
            require(meta["wave64"] and meta["local_size"] == [64, 1, 1] and meta["user_sgprs"] == a.user_sgprs and
                    meta["pc_tail"] == {"set": 1, "binding": 0, "bytes": 16} and meta["bindings"] == [], "unsupported runtime binding ABI")
            require(key["profile"] == ("software-integer-compute-gfx1030" if a.software_integer else "strict-compute-gfx1030"), "float profile mismatch")
            if a.root_kinds is not None:
                validate_root_reads(meta, a.root_kinds, (out / "shader.s").read_bytes(), raw)
            if os.environ.get("WORMHOLE_NATIVE_SHADER_CACHE"):
                print(f"V06 COMPUTE_DISK_CACHE hit={int(hit)}", file=sys.stderr, flush=True)
            remaining(deadline, 1)
            timing("final_validation", begin)
            timing("total", started)
            sys.stdout.buffer.write(module)

if __name__ == "__main__":
    main()
