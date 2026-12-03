#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Run the consolidated synthetic MVP gate against an existing local compiler.
No dependency installation, title files, or network fetches of Leonida.
"""
import argparse
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import time

from mvp_runtime import ROOT, BUILD_PROFILES, compiler_identity, check_revision, capacity_profile, verify_bundle
from launch_supervisor import atomic_json, digest
from production_launch import verify_plan

def reuse_bundle(source, destination, revision, software, profile, expected):
    if not re.fullmatch(r"[a-f0-9]{64}", expected) or digest(source/"manifest.json") != expected:
        raise ValueError("reviewed manifest identity mismatch")
    manifest = verify_bundle(source, revision, software)
    if manifest.get("cargo_profile") != profile:
        raise ValueError("reviewed build profile mismatch")
    if source == destination or source in destination.parents:
        raise ValueError("qualification output overlaps reviewed bundle")
    shutil.copytree(source, destination, symlinks=True)
    if digest(destination/"manifest.json") != expected:
        raise ValueError("copied manifest identity mismatch")
    verify_bundle(destination, revision, software)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--revision", required=True)
    p.add_argument("--source", type=pathlib.Path, required=True)
    p.add_argument("--out", type=pathlib.Path, required=True)
    p.add_argument("--graphics", type=pathlib.Path, help="Reuse a matching strict/software compiler receipt")
    p.add_argument("--wine", default="wine")
    p.add_argument("--cargo-profile", choices=BUILD_PROFILES, default="release")
    p.add_argument("--cargo-target", type=pathlib.Path, help="Reuse a trusted local Cargo target directory across qualification attempts")
    p.add_argument("--prebuilt-bundle", type=pathlib.Path, help="Reuse an explicitly verified exact-revision build")
    p.add_argument("--manifest-sha256", help="Independently reviewed digest required for --prebuilt-bundle")
    p.add_argument("--keep-prefix", action="store_true")
    p.add_argument("--production-xmem", type=pathlib.Path, help="Previously accepted actual XMem binary, local only")
    p.add_argument("--module", type=pathlib.Path, action="append", default=[], help="Private module, metadata only; never executed")
    p.add_argument("--dynamic-present", action="store_true")
    p.add_argument("--xmem-fixture", action="store_true", help="Qualify synthetic cross-queue XMem dataflow")
    for key in ("logical","physical","arena","reserve"):
        p.add_argument("--"+key+"-mib",type=int,help="Explicit capacity qualification; no title execution")
    g = p.add_mutually_exclusive_group(required=True)
    g.add_argument("--device")
    g.add_argument("--software", action="store_true")
    a = p.parse_args()
    if bool(a.prebuilt_bundle) != bool(a.manifest_sha256):
        p.error("--prebuilt-bundle and --manifest-sha256 must be supplied together")
    if a.prebuilt_bundle and (a.cargo_target or a.graphics):
        p.error("build-only inputs cannot be used with a prebuilt bundle")
    requested=(a.logical_mib,a.physical_mib,a.arena_mib,a.reserve_mib)
    capacity=capacity_profile(*requested,a.software) if any(n is not None for n in requested) else None
    if bool(a.production_xmem)!=bool(a.module):
        p.error("--production-xmem and --module must be supplied together")
    if a.production_xmem and (not a.xmem_fixture or not a.dynamic_present or capacity is None or a.wine!="wine"):
        p.error("Combined production probe requires --xmem-fixture, --dynamic-present, explicit capacity and system Wine")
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
    if a.prebuilt_bundle:
        reuse_bundle(a.prebuilt_bundle.resolve(strict=True), out/"bundle", a.revision,
                     a.software, a.cargo_profile, a.manifest_sha256)
        print("MVP_STAGE reused reviewed bundle", flush=True)
    else:
        if not a.graphics:
            stage("graphics", python + [tools / "qualify_leonida_graphics.py", "--source", source,
                                        "--out", graphics] + mode)
        cargo_target = ["--cargo-target", a.cargo_target.resolve()] if a.cargo_target else []
        stage("build", python + [tools / "mvp_runtime.py", "build", "--revision", a.revision,
                                 "--source", source, "--graphics", graphics,
                                 "--out", out / "bundle", "--cargo-profile", a.cargo_profile] + cargo_target + mode)
    stage("launch", python + [tools / "mvp_runtime.py", "launch", "--revision", a.revision,
                              "--source", source, "--bundle", out / "bundle",
                              "--out", out / "execution", "--wine", a.wine] + selector)
    receipt_path=out/"execution/receipt.json"
    receipt=json.loads(receipt_path.read_text())
    supervision_path=out/"execution/execution/supervision.json"
    supervision=json.loads(supervision_path.read_text())
    if (receipt.get("passed") is not True or receipt.get("revision")!=a.revision
            or receipt.get("cargo_profile")!=a.cargo_profile
            or receipt.get("capacity_profile")!=capacity or receipt.get("dynamic_present") is not a.dynamic_present
            or bool(receipt.get("synthetic_xmem_sha256"))!=a.xmem_fixture
            or receipt.get("supervision_sha256")!=digest(supervision_path)
            or supervision.get("passed") is not True or supervision.get("phase")!="complete"
            or receipt.get("title_execution_authorized") is not False
            or receipt.get("title_execution_verified") is not False):
        raise RuntimeError("Missing or mismatched integrated receipt")
    def retire_prefix(prefix):
        # Remove only a successfully supervised newly created prefix.
        # Failures retain their prefix and diagnostic receipts.
        if not a.keep_prefix and prefix.is_dir() and a.wine=="wine" and shutil.which("wineserver"):
            try:
                subprocess.run(["wineserver","-w"],env=dict(os.environ,WINEPREFIX=str(prefix)),
                               check=True,timeout=30,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
                shutil.rmtree(prefix)
            except (subprocess.SubprocessError,OSError):
                print("Wine prefix retained: could not safely confirm server exit",flush=True)
    retire_prefix(out/"execution/execution/wine-prefix")
    production_receipt=None
    if a.production_xmem:
        plan=out/"production-plan"
        prepare=python+[tools/"production_launch.py","prepare","--bundle",out/"bundle",
                        "--source",source,"--revision",a.revision,"--xmem",a.production_xmem.resolve(strict=True),
                        "--out",plan]+(["--software"] if a.software else ["--device",a.device])
        for module in a.module:
            prepare.extend(["--module",module.resolve(strict=True)])
        for key in ("logical","physical","arena","reserve"):
            value=getattr(a,key+"_mib")
            if value is not None:prepare.extend(["--"+key+"-mib",str(value)])
        stage("production-plan",prepare)
        stage("production-probe",python+[tools/"production_launch.py","qualify","--plan",plan,"--out",out/"production-probe"])
        probe=out/"production-probe/receipt.json"
        pr=json.loads(probe.read_text())
        verify_plan(plan)
        if (pr.get("passed") is not True or pr.get("revision")!=a.revision
                or pr.get("plan_sha256")!=digest(plan/"plan.json")
                or pr.get("supervision_sha256")!=digest(out/"production-probe/execution/supervision.json")
                or pr.get("actual_xmem_loaded") is not True
                or pr.get("actual_xmem_transfer_verified") is not False
                or pr.get("title_execution_authorized") is not False
                or pr.get("title_execution_verified") is not False):
            raise RuntimeError("Missing or mismatched production probe receipt")
        production_receipt=digest(probe)
        retire_prefix(out/"production-probe/execution/wine-prefix")
    summary={"passed":True,
             "scope":"consolidated_launch_qualification" if production_receipt else
                     ("synthetic_consolidated_mvp_xmem_local" if a.xmem_fixture else "synthetic_consolidated_mvp_local"),
             "revision":a.revision,"software":a.software,"device":a.device,
             "cargo_profile":a.cargo_profile,
             "capacity_profile":capacity,"dynamic_present":a.dynamic_present,
             "title_execution_verified":False,"title_execution_authorized":False,
             "receipt_sha256":digest(receipt_path),
             "supervision_sha256":digest(supervision_path),
             "production_probe_sha256":production_receipt,
             "actual_xmem_transfer_verified":False}
    atomic_json(out/"summary.json",summary)
    print(json.dumps(summary,indent=2),flush=True)

if __name__ == "__main__":
    main()
