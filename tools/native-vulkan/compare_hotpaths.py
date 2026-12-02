#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Matched V07 versus optimized WHR2 benchmark, independent of title data."""
import argparse
import pathlib
import os
import re
import statistics
import sys
from run import digest, run_process, write_json

MARKER = "HOTPATH BENCH PASS socket_roundtrips=256 arena_roundtrips=16 copy_regions=8192 gapped_regions=4096 timeline=25"
PHASES = {"socket_small": (256, 32768), "arena_bulk": (16, 33554432),
          "copy_batch": (16, 524288), "copy_gapped": (8, 262144)}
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
    policies = {"baseline": None, "candidate": "coalesced"}
    if args.isolate_copy:
        for policy in ("scan-single", "indexed-single", "indexed-multi"):
            inputs[policy] = inputs["candidate"]
            policies[policy] = policy
    report = {"scope": "matched_synthetic_whole_stack",
              "status": "failed", "baseline_revision": args.baseline_revision,
              "candidate_revision": args.candidate_revision,
              "profile": "release", "pairs": args.pairs,
              "physical_gpu_verified": False, "gameplay_verified": False,
              "profiles": {key: {"host_sha256": digest(host), "guest_sha256": digest(guest),
                                 "copy_policy": policies[key], "samples": []}
                           for key, (host, guest) in inputs.items()}}
    identity = None
    try:
        # Rotate the starting configuration and alternate direction to
        # reduce order bias. Check but exclude the initial warmup round.
        keys = list(inputs)
        for pair in range(-1, args.pairs):
            shift = (pair + 1) % len(keys)
            order = keys[shift:] + keys[:shift]
            if pair % 2:
                order.reverse()
            for key in order:
                host, guest = inputs[key]
                name = f"{key}-{pair+1:02}"
                env = dict(os.environ)
                env.pop("WORMHOLE_NATIVE_COPY_POLICY", None)
                if policies[key] is not None:
                    env["WORMHOLE_NATIVE_COPY_POLICY"] = policies[key]
                result = run_process([sys.executable, str(runner), "--host", str(host),
                                      "--guest", str(guest), "--shaders", str(shaders),
                                      "--out", str(out / name), "--marker", MARKER],
                                     out, out / (name + ".log"), 150, env=env)
                if result["timed_out"] or result["exit_code"] != 0:
                    raise RuntimeError("execution rejected: " + name)
                row = parse_sample(out / name)
                policy_lines = [line for line in (out / name / "host.log").read_text().splitlines()
                                if line.startswith("V06 COPY_POLICY ")]
                expected = [] if policies[key] is None else ["V06 COPY_POLICY " + policies[key]]
                if policy_lines != expected:
                    raise ValueError("unexpected copy policy")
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
        report["copy_policy_to_baseline"] = {
            phase: {key: record["summary"][phase]["median_ns"] /
                         report["profiles"]["baseline"]["summary"][phase]["median_ns"]
                    for key, record in report["profiles"].items()}
            for phase in ("copy_batch", "copy_gapped")
        }
        # A correctness pass must not hide a substantial performance
        # regression. Allow 25% hosted measurement noise for this fixture.
        report["copy_regression_limit"] = 1.25
        report["copy_regression_gate_passed"] = (
            all(report["candidate_to_baseline"][phase] <= report["copy_regression_limit"]
                for phase in ("copy_batch", "copy_gapped")))
        if not report["copy_regression_gate_passed"]:
            raise RuntimeError("coalesced copy benchmark exceeds regression limit")
        report["status"] = "passed"
        return 0
    except (OSError, ValueError, RuntimeError) as error:
        report["error"] = str(error)
        print(error, file=sys.stderr)
        return 1
    finally:
        write_json(out / "receipt.json", report)
        print("matched hotpaths status=" + report["status"])
        for phase, ratio in report.get("candidate_to_baseline", {}).items():
            print(f"HOTPATH RATIO phase={phase} candidate_to_baseline={ratio:.6f}")
        for phase, policies in report.get("copy_policy_to_baseline", {}).items():
            for policy, ratio in policies.items():
                print(f"HOTPATH COPY POLICY phase={phase} mode={policy} candidate_to_baseline={ratio:.6f}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("baseline-host", "candidate-host", "baseline-guest", "candidate-guest", "shaders", "out"):
        parser.add_argument("--" + name, type=pathlib.Path, required=True)
    for name in ("baseline-revision", "candidate-revision"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--pairs", type=int, default=4)
    parser.add_argument("--isolate-copy", action="store_true")
    args = parser.parse_args()
    if not 2 <= args.pairs <= 8:
        parser.error("pairs must be in 2..8")
    if not all(re.fullmatch(r"[a-f0-9]{40}", value) for value in (args.baseline_revision, args.candidate_revision)):
        parser.error("full commit identities required")
    return compare(args)


if __name__ == "__main__":
    sys.exit(main())
