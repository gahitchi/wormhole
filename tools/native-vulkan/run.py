#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""V07/V08 local receipt runner. Synthetic and private title scopes never mix."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import statistics
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[2]
METRICS = re.compile(
    r"^FOUNDATION PASS scope=synthetic readback_bytes=(\d+) commands=(\d+) "
    r"logical_bytes=(\d+) physical_allocation_bytes=(\d+) pipeline_builds=(\d+) "
    r"elapsed_ns=(\d+) validation_errors=0$"
)
FIELDS = ("readback_bytes", "commands", "logical_bytes", "physical_allocation_bytes",
          "pipeline_builds", "elapsed_ns")
STAGES = ("adapter_attached", "device_ready", "first_submit", "first_present", "gameplay")
EVENT = re.compile(r"^WORMHOLE_NATIVE_EVENT backend=vulkan stage=([a-z_]+)$")


def digest(path):
    h = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def run_process(argv, cwd, log, timeout, env=None):
    start = time.monotonic_ns()
    expired = False
    with log.open("wb") as stream:
        process = subprocess.Popen(argv, cwd=cwd, stdout=stream, stderr=subprocess.STDOUT,
                                   env=env, start_new_session=True)
        try:
            process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            expired = True
            try:
                os.killpg(process.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait()
    return {"exit_code": process.returncode, "timed_out": expired,
            "wall_ns": time.monotonic_ns() - start}


def parse_foundation(log):
    matches = []
    adapters = []
    with Path(log).open(encoding="utf-8", errors="replace") as stream:
        for line in stream:
            line = line.rstrip("\r\n")
            match = METRICS.fullmatch(line)
            if match:
                matches.append(dict(zip(FIELDS, map(int, match.groups()))))
            if line.startswith("selected="):
                adapters.append(line)
    if len(matches) != 1 or len(adapters) != 1:
        raise ValueError("missing or ambiguous native synthetic receipt")
    row = matches[0]
    if not all(row[key] > 0 for key in ("readback_bytes", "commands", "logical_bytes",
                                        "physical_allocation_bytes", "elapsed_ns")):
        raise ValueError("invalid native synthetic metrics")
    return {**row, "adapter": adapters[0]}


def parse_title_events(log):
    observed = []
    with Path(log).open(encoding="utf-8", errors="replace") as stream:
        for line in stream:
            m = EVENT.fullmatch(line.rstrip("\r\n"))
            if not m:
                continue
            stage = m.group(1)
            if len(observed) >= len(STAGES) or stage != STAGES[len(observed)]:
                raise ValueError("unknown, duplicate or out-of-order title milestone")
            observed.append(stage)
    return observed


def verified_file(record, name):
    path = Path(record["path"]).expanduser().resolve(strict=True)
    expected = record["sha256"]
    if not isinstance(expected, str) or not re.fullmatch(r"[a-f0-9]{64}", expected):
        raise ValueError(f"{name}: replace SHA-256 placeholder")
    if not path.is_file() or digest(path) != expected:
        raise ValueError(f"{name}: file identity mismatch")
    return path


def synthetic(args, out):
    binary = args.binary.resolve(strict=True)
    shaders = args.shader_dir.resolve(strict=True)
    wire = args.wire.resolve(strict=True) if args.wire else None
    identities = {"binary_sha256": digest(binary)}
    for name in ("fullscreen.vert.spv", "solid.frag.spv"):
        identities[name] = digest(shaders / name)
    if wire:
        identities["wire_sha256"] = digest(wire)
    argv = [str(binary), "--foundation", str(shaders)]
    if wire:
        argv.append(str(wire))
    rows = []
    report = {"scope": "synthetic", "status": "failed", "identities": identities,
              "samples": rows, "fps": None, "gameplay_verified": False}
    try:
        for n in range(args.repeat):
            log = out / f"synthetic-{n:03}.log"
            process = run_process(argv, out, log, args.timeout)
            row = dict(process)
            rows.append(row)
            if process["timed_out"] or process["exit_code"] != 0:
                raise RuntimeError(f"native synthetic execution failed: {log.name}")
            row.update(parse_foundation(log))
        for key in FIELDS[:-1] + ("adapter",):
            if len({r[key] for r in rows}) != 1:
                raise ValueError(f"unstable workload or device: {key}")
        report["elapsed_ns"] = {
            "min": min(r["elapsed_ns"] for r in rows),
            "median": statistics.median(r["elapsed_ns"] for r in rows),
            "max": max(r["elapsed_ns"] for r in rows),
        }
        report["wall_ns_median"] = statistics.median(r["wall_ns"] for r in rows)
        report["status"] = "passed"
        return 0
    except (OSError, RuntimeError, ValueError) as error:
        report["error"] = str(error)
        print(error, file=sys.stderr)
        return 1
    finally:
        write_json(out / "receipt.json", report)


def private_title(args, out):
    # This is a future adapter launch protocol, not a bypass for missing V06.
    # A caller-supplied attestation is not independent proof of Xbox ABI compatibility.
    report = {"scope": "private_title", "status": "blocked", "gameplay_verified": False,
              "observed_stages": []}
    try:
        config = json.loads(args.config.read_text(encoding="utf-8"))
        adapter = verified_file(config["adapter"], "adapter")
        launcher = verified_file(config["launcher"], "launcher")
        title = Path(config["title"]).expanduser().resolve(strict=True)
        if not title.is_file():
            raise ValueError("title executable is not a regular file")
        evidence = json.loads(Path(config["adapter_evidence"]).expanduser().read_text(encoding="utf-8"))
        if (evidence.get("contract") != "wormhole-xbox-vulkan-v1" or
                evidence.get("scope") != "real_xbox_adapter" or
                evidence.get("status") != "verified" or
                evidence.get("adapter_sha256") != digest(adapter)):
            raise ValueError("V06 adapter evidence missing or inconsistent")
        target = config.get("target", "first_present")
        if target not in STAGES:
            raise ValueError("invalid target milestone")
        params = config["args"]
        if not isinstance(params, list) or not all(isinstance(x, str) for x in params):
            raise ValueError("launcher args must be a string array")
        if "$TITLE" not in params or "$ADAPTER" not in params:
            raise ValueError("launcher must receive explicit title and adapter paths")
        replacements = {"$TITLE": str(title), "$ADAPTER": str(adapter)}
        argv = [str(launcher)] + [replacements.get(x, x) for x in params]
        cwd = Path(config["cwd"]).expanduser().resolve(strict=True)
        env = dict(os.environ, WORMHOLE_BACKEND="native-vulkan")
        log = out / "title.log"
        report["identities"] = {"adapter_sha256": digest(adapter), "launcher_sha256": digest(launcher)}
        report["status"] = "executing"
        report.update(run_process(argv, cwd, log, args.timeout, env))
        observed = parse_title_events(log)
        report["observed_stages"] = observed
        report["target_observed"] = target in observed
        # Explicitly distinguish observations from verified gameplay; a marker is not a rendered frame.
        report["status"] = "observed_unverified" if target in observed else "target_not_observed"
        return 0 if target in observed and report["exit_code"] == 0 and not report["timed_out"] else 1
    except (KeyError, TypeError, OSError, ValueError, RuntimeError) as error:
        report["status"] = "blocked_or_failed"
        report["error"] = str(error)
        print(error, file=sys.stderr)
        return 1
    finally:
        write_json(out / "receipt.json", report)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    syn = modes.add_parser("synthetic")
    syn.add_argument("--binary", type=Path, required=True)
    syn.add_argument("--shader-dir", type=Path, required=True)
    syn.add_argument("--wire", type=Path)
    syn.add_argument("--repeat", type=int, default=3)
    title = modes.add_parser("title")
    title.add_argument("--config", type=Path, required=True)
    for sub in (syn, title):
        sub.add_argument("--out", type=Path, required=True)
        sub.add_argument("--timeout", type=int, default=120)
    args = parser.parse_args()
    if not 1 <= args.timeout <= 7200:
        parser.error("timeout must be in 1..7200 seconds")
    if args.mode == "synthetic" and not 1 <= args.repeat <= 30:
        parser.error("repeat must be in 1..30")
    out = args.out.expanduser().resolve()
    if args.mode == "title" and (out == ROOT or ROOT in out.parents):
        parser.error("private title receipts must be outside the repository")
    out.mkdir(parents=True, exist_ok=False)
    return synthetic(args, out) if args.mode == "synthetic" else private_title(args, out)


if __name__ == "__main__":
    sys.exit(main())
