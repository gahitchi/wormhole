#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Opt-in ordinary/split-ABI runtime compiler for exact local graphics requests.

Input: three length-prefixed root/VS/PS blobs from native-host.
Output: one WHPSO2 package, or no bytes and nonzero exit.
Use only a pinned local compiler. The native host independently validates
the response and creates the physical pipeline. The split route supplies
only candidates to the existing argument verifier. No retail draw claim,
remote fetch, or persistent proprietary output.
"""
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from captured_graphics_abi import pack_semantic, semantic_map, stage_info
from prepare_captured_graphics_library import bounded, choose, manifest_candidates, sha
from replay_title_pipelines import require

MAX = 1024 * 1024
MAX_REQUEST = 12 + 3 * MAX

def request(data):
    require(12 <= len(data) <= MAX_REQUEST, "graphics request extent")
    sizes = struct.unpack_from("<3I", data)
    require(all(0 < n <= MAX for n in sizes) and 12 + sum(sizes) == len(data),
            "graphics request lengths")
    root, vs, ps = sizes
    return (data[12:12+root], data[12+root:12+root+vs], data[-ps:])

def configured_path(name, *, directory=False, required=True):
    value = os.environ.get(name)
    if not value and not required:
        return None
    require(bool(value), name + " is not configured")
    path = Path(value)
    require(path.is_absolute(), name + " must be absolute")
    path = path.resolve(strict=True)
    require(path.is_dir() if directory else path.is_file(), name + " is unavailable")
    return path

def exact_modules(vs, ps, manifest):
    originals = {("vs", sha(vs)): vs, ("ps", sha(ps)): ps}
    variants = {key: [] for key in originals}
    for key, row in manifest_candidates(manifest, originals):
        # A manifest alone is not sufficient. Require the corresponding
        # exact-decoder, pinned-compiler and validated module receipt.
        if row.get("pinned_register_contract") is True:
            variants[key].append(row)
    result = []
    for key, original in originals.items():
        row, reason = choose(original, variants[key])
        require(row is not None, key[0] + " compiler selection: " + reason)
        module = bounded(Path(row["module"]))
        require(sha(module) == row["module_sha256"], "compiler module changed")
        result.append(module)
    return tuple(result)

def graphics_package(parts, modules, *, split=False):
    root, vs, ps = parts
    vm, fm = modules
    vi, fi = stage_info(vm), stage_info(fm)
    require(vi["model"] == 0 and fi["model"] == 4, "graphics stage mismatch")
    require(bool(vi["push"] or fi["push"]) == split,
            "compiled argument ABI does not match the requested route")
    try:
        wire = semantic_map(vs, vm)
    except RuntimeError:
        # exact_modules has already established the pinned compiler receipt.
        wire = semantic_map(vs, vm, pinned_register_contract=True)
    return pack_semantic((root, vs, ps, vm, fm), wire)

def compile_exact(parts, *, split=False):
    source = configured_path("WORMHOLE_NATIVE_GRAPHICS_JIT_SOURCE", directory=True)
    helper = configured_path("WORMHOLE_NATIVE_GRAPHICS_JIT_XDAT_HELPER", required=False)
    receipt = configured_path("WORMHOLE_NATIVE_GRAPHICS_JIT_XDAT_RECEIPT", required=False)
    require((helper is None) == (receipt is None), "XDAT helper and receipt must be paired")
    with tempfile.TemporaryDirectory(prefix="wormhole-graphics-jit-") as directory:
        work = Path(directory)
        vs, ps = work / "vs.dxbc", work / "ps.dxbc"
        vs.write_bytes(parts[1])
        ps.write_bytes(parts[2])
        out = work / "qualified"
        tool = Path(__file__).resolve().with_name("qualify_title_shader_corpus.py")
        cmd = [sys.executable, "-E", "-B", str(tool), "--source", str(source),
               "--shader", "vs=" + str(vs), "--shader", "ps=" + str(ps),
               "--limit", "2", "--translate", "--retain-candidates",
               "--independent-llvm", "--nop-literal-prefix", "--summary-only",
               "--out", str(out)]
        if helper is not None:
            cmd.extend(["--xdat-helper", str(helper), "--xdat-receipt", str(receipt)])
        # Leave headroom under the host's outer 180-second process deadline.
        status = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                timeout=150, check=False).returncode
        require(status == 0, "exact local graphics translation did not qualify both stages")
        modules = exact_modules(parts[1], parts[2], out / "candidates" / "manifest.json")
        return graphics_package(parts, modules, split=split)

def self_test():
    from unittest.mock import patch
    from captured_graphics_abi import unpack_package
    parts = (b"root", b"vs", b"ps")
    data = struct.pack("<3I", *map(len, parts)) + b"".join(parts)
    assert request(data) == parts
    for bad in (b"", data[:-1], data+b"x", struct.pack("<3I", 0, 2, 2)+b"vsps",
                struct.pack("<3I", MAX+1, 2, 2)+b"vsps"):
        try:
            request(bad)
        except RuntimeError:
            pass
        else:
            raise AssertionError("malformed request accepted")
    modules = (b"module-vs", b"module-ps")
    with patch(__name__+".stage_info", side_effect=[{"model":0,"push":False},{"model":4,"push":False}]), \
         patch(__name__+".semantic_map", return_value=struct.pack("<I",0)):
        assert unpack_package(graphics_package(parts, modules))[:5] == [*parts, *modules]
    for reports in ([{"model":0,"push":True},{"model":4,"push":False}],
                    [{"model":0,"push":False},{"model":0,"push":False}]):
        with patch(__name__+".stage_info", side_effect=reports):
            try:
                graphics_package(parts, modules)
            except RuntimeError:
                pass
            else:
                raise AssertionError("incompatible ABI or stage accepted")
    with patch(__name__+".stage_info", side_effect=[{"model":0,"push":True},{"model":4,"push":False}]), \
         patch(__name__+".semantic_map", return_value=struct.pack("<I",0)):
        assert unpack_package(graphics_package(parts, modules, split=True))[:5] == [*parts, *modules]
    with patch(__name__+".stage_info", side_effect=[{"model":0,"push":False},{"model":4,"push":False}]):
        try:
            graphics_package(parts, modules, split=True)
        except RuntimeError:
            pass
        else:
            raise AssertionError("ordinary pair admitted to split route")
    key = ("vs", sha(parts[1]))
    with patch(__name__+".manifest_candidates", return_value=[(key, {"pinned_register_contract":False})]), \
         patch(__name__+".choose", return_value=(None,"missing_matching_candidate")) as selection:
        try:
            exact_modules(parts[1], parts[2], Path("unused"))
        except RuntimeError:
            assert selection.call_args.args[1] == []
        else:
            raise AssertionError("unproven candidate accepted")
    print("V07 GRAPHICS_JIT SELF_TEST PASS malformed=5 incompatible=3 unproven=1 ordinary=1 split=1 synthetic_only=1")

def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return 0
    require(sys.argv[1:] in ([], ["--split"]), "unexpected compiler arguments")
    os.umask(0o077)
    parts = request(sys.stdin.buffer.read(MAX_REQUEST+1))
    package = compile_exact(parts, split=sys.argv[1:] == ["--split"])
    require(0 < len(package) <= 32 + 6*MAX, "graphics compiler output extent")
    sys.stdout.buffer.write(package)
    sys.stdout.buffer.flush()
    return 0

if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, RuntimeError, ValueError, UnicodeError, KeyError, TypeError,
            struct.error, subprocess.TimeoutExpired) as exc:
        # Do not echo original program bytes or local private paths.
        print("V07 ORDINARY_GRAPHICS_JIT REJECT: " + type(exc).__name__, file=sys.stderr)
        sys.exit(1)
