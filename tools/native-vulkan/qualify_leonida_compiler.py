#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Pinned external compiler acquisition and bounded V03 ABI qualification.

Only independent synthetic shader listings; no game data. Run in a fresh
receipt directory. The pinned public upstream source is executed locally.
"""
import argparse
import hashlib
import io
import json
import pathlib
import shutil
import subprocess
import sys
import tarfile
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
    return hashlib.sha256(path.read_bytes()).hexdigest()


def export(repo, target, *, deadline=None):
    def checked_git(*args):
        timeout = None if deadline is None else deadline - time.monotonic()
        require(timeout is None or timeout > 0, "compiler export deadline exceeded")
        return git(repo, *args, timeout=timeout)
    require(checked_git("rev-parse", PIN + "^{tree}").decode().strip() == TREE,
            "upstream tree mismatch")
    require(checked_git("rev-parse", PIN + ":tools/rdna2spirv.py").decode().strip() == TRANSLATOR,
            "translator blob mismatch")
    data = checked_git("archive", "--format=tar", PIN, "tools", "LICENSE")
    require(len(data) <= 64 * 1024 * 1024, "upstream source export too large")
    target.mkdir()
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        for member in archive.getmembers():
            p = pathlib.PurePosixPath(member.name)
            require(not p.is_absolute() and ".." not in p.parts and
                    (p.parts[0] == "tools" or p.parts == ("LICENSE",)) and
                    (member.isfile() or member.isdir()), "unexpected archive entry")
        archive.extractall(target, filter="data")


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
