#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Compare the composed provider's default and bounded policies using synthetic GPU controls."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

CASES = ("stream", "mesh", "indirect-scarlett")
OPTIONS = {
    "WORMHOLE_PIPELINE_SLOTS": "2",
    "WORMHOLE_PIPELINE_INPUT_MIB": "256",
    "WORMHOLE_PIPELINE_WAIT_MS": "250",
    "WORMHOLE_PIPELINE_MAX_WAITERS": "4",
}
MARKER = "Wormhole bounded pipeline mode: 2 slots"
BYTE_MARKER = "Wormhole shader input budget: 268435456 bytes"
DENIAL = "Wormhole pipeline admission denied"
SPAWN_FAILURE = "Wormhole pipeline helper spawn failed"

def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()

def validate(report, work, mode, adapter, provider):
    errors = []
    rows = report.get("cases", [])
    if report.get("passed") is not True or report.get("unchanged") is not True:
        errors.append("upstream regression runner failed")
    if report.get("adapter") != adapter.lower():
        errors.append("unexpected adapter")
    if report.get("artifacts_sha256", {}).get("d3d12_xs.dll") != provider:
        errors.append("unexpected provider identity")
    if [row.get("case") for row in rows] != list(CASES):
        errors.append("unexpected case set or order")
    for row in rows:
        case = row.get("case")
        if case not in CASES:
            continue
        if row.get("passed") is not True or row.get("exit") != 0 or row.get("null_fallback_enabled") is not False:
            errors.append(f"{case}: failed or null fallback permitted")
        path = work / (case + ".log")
        if not path.is_file():
            errors.append(f"{case}: missing log")
            continue
        log = path.read_text(errors="replace")
        if mode == "bounded" and (MARKER not in log or BYTE_MARKER not in log):
            errors.append(f"{case}: bounded policy activation not verified")
        if mode == "default" and ("Wormhole bounded pipeline mode:" in log):
            errors.append(f"{case}: unexpected bounded activation")
        if DENIAL in log or SPAWN_FAILURE in log:
            errors.append(f"{case}: observed admission or helper failure")
    return errors

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("proton", "prefix", "compiler-dir", "output"):
        parser.add_argument("--"+name, type=Path, required=True)
    parser.add_argument("--adapter", required=True)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[2]
    engine = root / "engine"
    out = args.output.resolve()
    prefix = args.prefix.resolve()
    if out.exists() or out.is_relative_to(prefix) or out.is_relative_to(engine):
        parser.error("output must be fresh and outside the prefix and engine")
    runner = engine / "tools/check_d3d12_regressions.py"
    provider = engine / "build/d3d12-smoke/d3d12_xs.dll"
    xmem = engine / "build/xmem-smoke/xmem.dll"
    for path in (runner, provider, xmem, args.compiler_dir / "dxcompiler.dll",
                 args.compiler_dir / "dxil.dll", args.proton / "files/bin/wine"):
        if not path.is_file():
            parser.error(f"missing {path}")
    if not (prefix / "drive_c").is_dir():
        parser.error("missing source Wine prefix")
    # Use the known launcher-pin runner; it isolates each case and copies the
    # source prefix without shader caches. Do not silently run another version.
    runner_blob = subprocess.check_output(["git", "hash-object", str(runner)], text=True).strip()
    if runner_blob != "b0a4cf6a37b79c1744b16ab3c47f0b8ec65d67e9":
        parser.error("unreviewed regression runner identity")
    fingerprint = sha(provider)
    out.mkdir(parents=True, mode=0o700)
    summary = {"scope": "synthetic GPU controls only; no title execution",
               "provider_sha256": fingerprint, "adapter": args.adapter.lower(),
               "bounded_settings": OPTIONS, "dxvk_identity_policy": "disable vendor hiding for synthetic controls",
               "runs": {}, "passed": False}
    errors = []
    previous = None
    for mode in ("default", "bounded"):
        env = os.environ.copy()
        for key in OPTIONS:
            env.pop(key, None)
        env["TUXBOX_CHECK_JOBS"] = "1"
        # Physical adapter identity is required by these synthetic fixtures.
        # Do not inherit a user DXVK config that spoofs the adapter.
        env["DXVK_CONFIG_FILE"] = "/dev/null"
        env["DXVK_CONFIG"] = "dxgi.hideNvidiaGpu = False; dxgi.hideNvkGpu = False; dxgi.hideAmdGpu = False; dxgi.hideIntelGpu = False"
        if mode == "bounded":
            env.update(OPTIONS)
        work = out / (mode + "-work")
        result = out / (mode + ".json")
        command = [sys.executable, str(runner), "--build-dir", str(provider.parent),
                   "--xmem", str(xmem), "--proton", str(args.proton.resolve()),
                   "--prefix", str(prefix), "--compiler-dir", str(args.compiler_dir.resolve()),
                   "--adapter", args.adapter, "--work", str(work), "--output", str(result)]
        for case in CASES:
            command.extend(("--case", case))
        print(f"=== {mode} ===", flush=True)
        status = subprocess.run(command, cwd=engine, env=env).returncode
        report = json.loads(result.read_text()) if result.is_file() else {}
        problems = validate(report, work, mode, args.adapter, fingerprint)
        if status != 0:
            problems.append(f"runner exit {status}")
        if sha(provider) != fingerprint:
            problems.append("provider changed during qualification")
        if previous is not None and report.get("artifacts_sha256") != previous:
            problems.append("artifact identities differ between modes")
        previous = report.get("artifacts_sha256")
        summary["runs"][mode] = {"exit": status, "errors": problems, "cases": report.get("cases", [])}
        errors.extend(f"{mode}: {problem}" for problem in problems)
        # A failed default control is a separate issue. Do not start bounded
        # tests on a baseline that has not passed.
        if problems:
            break
    summary["errors"] = errors
    summary["passed"] = not errors and len(summary["runs"]) == 2
    (out / "summary.json").write_text(json.dumps(summary, indent=2)+"\n")
    for error in errors:
        print("FAIL:", error)
    print("PASS: focused GPU admission qualification" if summary["passed"] else "FAIL: qualification")
    print("Receipts:", out)
    return int(not summary["passed"])

if __name__ == "__main__":
    raise SystemExit(main())
