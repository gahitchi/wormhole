#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Matched V07 versus optimized WHR2 benchmark, independent of title data."""
import argparse
import pathlib
import re
import statistics
import sys
from run import digest, run_process, write_json

MARKER = "HOTPATH BENCH PASS socket_roundtrips=256 arena_roundtrips=16 copy_regions=8192 timeline=17"
PHASES = {"socket_small": (256, 32768), "arena_bulk": (16, 33554432),
          "copy_batch": (16, 524288)}
PATTERN = re.compile(r"HOTPATH BENCH phase=(\w+) iterations=(\d+) bytes=(\d+) ticks=(\d+) frequency=(\d+)")


def parse_sample(directory):
    guest = (directory / "guest.log").read_text().splitlines()
    host = (directory / "host.log").read_text().splitlines()
    if guest.count(MARKER) != 1:
        raise ValueError("missing exact workload completion")
    rows = {}
    for line in guest:
        match = PATTERN.fullmatch(line)
        if not match:
            continue
        name, *numbers = match.groups()
        iterations, count, ticks, frequency = map(int, numbers)
        if name in rows or PHASES.get(name) != (iterations, count) or min(ticks, frequency) <= 0:
            raise ValueError("invalid or duplicate phase")
        rows[name] = {"iterations": iterations, "bytes": count, "ticks": ticks,
                      "frequency": frequency, "elapsed_ns": ticks * 1_000_000_000 / frequency}
    if set(rows) != set(PHASES):
        raise ValueError("missing benchmark phase")
    identities = [line for line in host if line.startswith("selected_identity ")]
    layers = [line for line in host if line.startswith("validation_layer ")]
    if len(identities) != 1 or "type=CPU" not in identities[0] or len(layers) != 1:
        raise ValueError("missing software Vulkan or validation identity")
    if any("Vulkan validation ERROR" in line for line in host):
        raise ValueError("validation failure")
    if sum(line.startswith("V06E HOST PASS requests=") for line in host) != 1:
        raise ValueError("missing host completion")
    return {"device": identities[0], "validation": layers[0], "phases": rows}


def compare(args):
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    runner = pathlib.Path(__file__).resolve().with_name("test_pe_rpc.py")
    shaders = args.shaders.resolve(strict=True)
    inputs = {key: (getattr(args, key + "_host").resolve(strict=True),
                    getattr(args, key + "_guest").resolve(strict=True))
              for key in ("baseline", "candidate")}
    report = {"scope": "matched_synthetic_whole_stack",
              "status": "failed", "baseline_revision": args.baseline_revision,
              "candidate_revision": args.candidate_revision,
              "profile": "release", "pairs": args.pairs,
              "physical_gpu_verified": False, "gameplay_verified": False,
              "profiles": {key: {"host_sha256": digest(host), "guest_sha256": digest(guest),
                                 "samples": []}
                           for key, (host, guest) in inputs.items()}}
    identity = None
    try:
        # A warmup pair is checked but excluded from the measured samples.
        for pair in range(-1, args.pairs):
            order = ("baseline", "candidate") if pair % 2 == 0 else ("candidate", "baseline")
            for key in order:
                host, guest = inputs[key]
                name = f"{key}-{pair+1:02}"
                result = run_process([sys.executable, str(runner), "--host", str(host),
                                      "--guest", str(guest), "--shaders", str(shaders),
                                      "--out", str(out / name), "--marker", MARKER],
                                     out, out / (name + ".log"), 150)
                if result["timed_out"] or result["exit_code"] != 0:
                    raise RuntimeError("execution rejected: " + name)
                row = parse_sample(out / name)
                observed = (row["device"], row["validation"])
                if identity is None:
                    identity = observed
                elif observed != identity:
                    raise ValueError("unmatched adapter or validation layer")
                if pair >= 0:
                    report["profiles"][key]["samples"].append(dict(row, pair=pair))
        report["candidate_to_baseline"] = {}
        for phase in PHASES:
            medians = {}
            for key, record in report["profiles"].items():
                values = [sample["phases"][phase]["elapsed_ns"] for sample in record["samples"]]
                record.setdefault("summary", {})[phase] = {
                    "min_ns": min(values), "median_ns": statistics.median(values), "max_ns": max(values)}
                medians[key] = statistics.median(values)
            report["candidate_to_baseline"][phase] = medians["candidate"] / medians["baseline"]
        report["status"] = "passed"
        return 0
    except (OSError, ValueError, RuntimeError) as error:
        report["error"] = str(error)
        print(error, file=sys.stderr)
        return 1
    finally:
        write_json(out / "receipt.json", report)
        print("matched hotpaths status=" + report["status"])
        if report["status"] == "passed":
            for phase, ratio in report["candidate_to_baseline"].items():
                print(f"HOTPATH RATIO phase={phase} candidate_to_baseline={ratio:.6f}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("baseline-host", "candidate-host", "baseline-guest", "candidate-guest", "shaders", "out"):
        parser.add_argument("--" + name, type=pathlib.Path, required=True)
    for name in ("baseline-revision", "candidate-revision"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--pairs", type=int, default=4)
    args = parser.parse_args()
    if not 2 <= args.pairs <= 8:
        parser.error("pairs must be in 2..8")
    if not all(re.fullmatch(r"[a-f0-9]{40}", value) for value in (args.baseline_revision, args.candidate_revision)):
        parser.error("full commit identities required")
    return compare(args)


if __name__ == "__main__":
    sys.exit(main())
