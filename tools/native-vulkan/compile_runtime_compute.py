#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Trusted local runtime compiler bridge for the currently supported compute ABI.

stdin: checked RDNA2 code. stdout: validated SPIR-V bytes only.
No game data is published; temporary input and outputs are removed.
"""
import argparse
import hashlib
import json
import pathlib
import subprocess
import sys
import tempfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from qualify_leonida_compiler import PIN, TREE, require

MAX = 1024 * 1024

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", type=pathlib.Path, required=True)
    p.add_argument("--software-integer", action="store_true")
    a = p.parse_args()
    raw = sys.stdin.buffer.read(MAX + 1)
    require(0 < len(raw) <= MAX and len(raw) % 4 == 0, "invalid runtime input size")
    with tempfile.TemporaryDirectory(prefix="wormhole-runtime-compile-") as tmp:
        t = pathlib.Path(tmp)
        code, out = t / "code.bin", t / "package"
        code.write_bytes(raw)
        command = [sys.executable, "-I", str(pathlib.Path(__file__).with_name("compile_rdna2.py")),
                   "--source", str(a.source.resolve()), "--code", str(code), "--wave", "64",
                   "--threads", "64", "1", "1", "--user-sgprs", "2", "--abi", "tail", "--out", str(out)]
        # compile_rdna2 imports its sibling modules; isolated mode requires
        # inserting the trusted script directory explicitly.
        script = pathlib.Path(__file__).with_name("compile_rdna2.py").resolve()
        command = [sys.executable, "-I", "-c",
                   "import runpy,sys; from pathlib import Path; p=Path(sys.argv.pop(1)); sys.path.insert(0,str(p.parent)); sys.argv[0]=str(p); runpy.run_path(str(p),run_name='__main__')",
                   str(script)] + command[3:]
        if a.software_integer:
            command.append("--software-integer")
        result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=240, check=False)
        if result.returncode:
            sys.stderr.buffer.write(result.stdout[-4096:])
            raise RuntimeError("runtime compiler failed")
        receipt = json.loads((out / "receipt.json").read_text())
        module = (out / "shader.spv").read_bytes()
        meta, key = receipt["metadata"], receipt["key"]
        require(key["pin"] == PIN and key["tree"] == TREE and key["code_sha256"] == hashlib.sha256(raw).hexdigest(), "compiler identity mismatch")
        require(20 <= len(module) <= MAX and receipt["module_sha256"] == hashlib.sha256(module).hexdigest(), "module identity mismatch")
        require(meta["wave64"] and meta["local_size"] == [64, 1, 1] and meta["user_sgprs"] == 2 and
                meta["pc_tail"] == {"set": 1, "binding": 0, "bytes": 16} and meta["bindings"] == [], "unsupported runtime binding ABI")
        require(key["profile"] == ("software-integer-compute-gfx1030" if a.software_integer else "strict-compute-gfx1030"), "float profile mismatch")
        sys.stdout.buffer.write(module)

if __name__ == "__main__":
    main()
