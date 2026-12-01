#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Run the consolidated synthetic MVP gate against an existing local compiler.
No dependency installation, title files, or network fetches of Leonida.
"""
import argparse
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys
import time

from mvp_runtime import ROOT, compiler_identity, check_revision, capacity_profile

def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--revision", required=True)
    p.add_argument("--source", type=pathlib.Path, required=True)
    p.add_argument("--out", type=pathlib.Path, required=True)
    p.add_argument("--graphics", type=pathlib.Path, help="Reuse a matching strict/software compiler receipt")
    p.add_argument("--wine", default="wine")
    p.add_argument("--keep-prefix", action="store_true")
    p.add_argument("--dynamic-present", action="store_true")
    p.add_argument("--xmem-fixture", action="store_true", help="Qualify synthetic cross-queue XMem dataflow")
    for key in ("logical","physical","arena","reserve"):
        p.add_argument("--"+key+"-mib",type=int,help="Explicit capacity qualification; no title execution")
    g = p.add_mutually_exclusive_group(required=True)
    g.add_argument("--device")
    g.add_argument("--software", action="store_true")
    a = p.parse_args()
    requested=(a.logical_mib,a.physical_mib,a.arena_mib,a.reserve_mib)
    capacity=capacity_profile(*requested,a.software) if any(n is not None for n in requested) else None
    check_revision(a.revision)
    source = a.source.resolve(strict=True)
    compiler_identity(source)
    out = a.out.resolve()
    if out == ROOT or ROOT in out.parents or out == source or source in out.parents:
        raise SystemExit("Use a new receipt directory outside the source checkouts")
    if not os.environ.get("DISPLAY"):
        raise SystemExit("An existing X11/Xwayland DISPLAY is required; run from the desktop or explicitly use xvfb-run for software")
    for cmd in ("cargo", "rustc", "llvm-mc", "spirv-val", "x86_64-w64-mingw32-gcc",
                "x86_64-w64-mingw32-objdump", a.wine):
        if not shutil.which(cmd):
            raise SystemExit("Missing required tool: " + cmd)
    out.mkdir(mode=0o700, parents=True, exist_ok=False)
    if shutil.disk_usage(out).free < 4 * 1024**3:
        raise SystemExit("Less than 4 GiB free; build and Wine prefix need headroom")
    print("MVP_RUN_DIRECTORY=" + str(out), flush=True)
    print("REVISION=" + a.revision, flush=True)
    tools = pathlib.Path(__file__).resolve().parent
    mode = ["--software"] if a.software else []
    selector = ["--software"] if a.software else ["--device", a.device]
    if a.xmem_fixture:
        selector.append("--xmem-fixture")
    if a.dynamic_present:
        selector.append("--dynamic-present")
    if capacity:
        for key in ("logical","physical","arena","reserve"):
            value=getattr(a,key+"_mib")
            if value is not None:
                selector.extend(["--"+key+"-mib",str(value)])
    graphics = a.graphics.resolve(strict=True) if a.graphics else out / "graphics"
    def stage(name, args):
        started = time.monotonic()
        with (out / (name + ".log")).open("w") as log:
            proc = subprocess.Popen([str(x) for x in args], cwd=ROOT, stdout=subprocess.PIPE,
                                    stderr=subprocess.STDOUT, text=True, bufsize=1)
            assert proc.stdout is not None
            try:
                for line in proc.stdout:
                    log.write(line)
                    log.flush()
                    print(line, end="", flush=True)
                rc = proc.wait()
            except BaseException:
                proc.terminate()
                proc.wait()
                raise
            if rc:
                raise RuntimeError(f"{name} failed ({rc}); see local log")
        print(f"MVP_STAGE {name} PASS seconds={time.monotonic()-started:.1f}", flush=True)
    python = [sys.executable, "-E", "-B"]
    if not a.graphics:
        stage("graphics", python + [tools / "qualify_leonida_graphics.py", "--source", source,
                                    "--out", graphics] + mode)
    stage("build", python + [tools / "mvp_runtime.py", "build", "--revision", a.revision,
                             "--source", source, "--graphics", graphics,
                             "--out", out / "bundle"] + mode)
    stage("launch", python + [tools / "mvp_runtime.py", "launch", "--revision", a.revision,
                              "--source", source, "--bundle", out / "bundle",
                              "--out", out / "execution", "--wine", a.wine] + selector)
    receipt = json.loads((out / "execution/receipt.json").read_text())
    if receipt.get("passed") is not True or receipt.get("revision") != a.revision or receipt.get("capacity_profile") != capacity or receipt.get("dynamic_present") is not a.dynamic_present:
        raise RuntimeError("Missing or mismatched integrated receipt")
    # Keep receipts and exact bundle. Remove only the new Wine prefix,
    # after its own server has exited; no global wineserver kill.
    prefix = out / "execution/wine-prefix"
    if not a.keep_prefix and prefix.is_dir() and a.wine == "wine" and shutil.which("wineserver"):
        try:
            subprocess.run(["wineserver", "-w"], env=dict(os.environ, WINEPREFIX=str(prefix)),
                           check=True, timeout=30, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            shutil.rmtree(prefix)
        except (subprocess.SubprocessError, OSError):
            print("Wine prefix retained: could not safely confirm server exit", flush=True)
    summary = {"passed": True, "scope": "synthetic_consolidated_mvp_xmem_local" if a.xmem_fixture else "synthetic_consolidated_mvp_local",
               "revision": a.revision, "software": a.software, "device": a.device,
               "capacity_profile": capacity,
               "dynamic_present": a.dynamic_present,
               "title_execution_verified": False, "title_execution_authorized": False,
               "receipt_sha256": digest(out / "execution/receipt.json")}
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2), flush=True)

if __name__ == "__main__":
    main()
