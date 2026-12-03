#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Compare two native binaries on one identical independent Vulkan fixture."""
import argparse
import pathlib
import statistics
import sys

from run import FIELDS, digest, parse_foundation, run_process, write_json


def compare(baseline, candidate, shaders, wire, out, pairs):
    binaries = {"baseline": baseline.resolve(strict=True),
                "candidate": candidate.resolve(strict=True)}
    shaders, wire = shaders.resolve(strict=True), wire.resolve(strict=True)
    out.mkdir(parents=True, exist_ok=False)
    report = {
        "scope": "matched_synthetic_release_profiles",
        "status": "failed",
        "inputs": {"wire": digest(wire), **{name: digest(shaders / name)
                   for name in ("fullscreen.vert.spv", "solid.frag.spv")}},
        "profiles": {key: {"sha256": digest(path), "bytes": path.stat().st_size,
                           "samples": []} for key, path in binaries.items()},
        "gameplay_verified": False, "fps": None,
        "physical_gpu_verified": False,
    }
    reference = None
    try:
        # One untimed warmup per profile, then alternate order on each pair.
        for pair in range(-1, pairs):
            order = ("baseline", "candidate") if pair % 2 == 0 else ("candidate", "baseline")
            for key in order:
                log = out / f"{key}-{pair+1:02}.log"
                result = run_process([str(binaries[key]), "--foundation",
                                      str(shaders), str(wire)], out, log, 120)
                if result["timed_out"] or result["exit_code"] != 0:
                    raise RuntimeError(f"native execution failed: {log.name}")
                row = parse_foundation(log)
                lines = log.read_text(encoding="utf-8", errors="replace").splitlines()
                identities = [line for line in lines if line.startswith("selected_identity ")]
                if len(identities) != 1 or "type=CPU" not in identities[0]:
                    raise ValueError("expected exact software device identity")
                if not any(line.startswith("validation_layer ") for line in lines):
                    raise ValueError("missing validation layer evidence")
                identity = {field: row[field] for field in FIELDS[:-1]}
                identity.update(adapter=row["adapter"], device=identities[0])
                if reference is None:
                    reference = identity
                    report["workload"] = reference
                elif identity != reference:
                    raise ValueError("unmatched workload or adapter")
                if pair >= 0:
                    report["profiles"][key]["samples"].append(
                        dict(row, wall_ns=result["wall_ns"], pair=pair))
        for record in report["profiles"].values():
            for field in ("elapsed_ns", "wall_ns"):
                values = [sample[field] for sample in record["samples"]]
                record[field] = {"min": min(values), "median": statistics.median(values),
                                 "max": max(values)}
        a, b = (report["profiles"][key] for key in ("baseline", "candidate"))
        report["candidate_to_baseline"] = {
            field: b[field]["median"] / a[field]["median"]
            for field in ("elapsed_ns", "wall_ns")
        }
        report["candidate_to_baseline"]["binary_bytes"] = b["bytes"] / a["bytes"]
        report["status"] = "passed"
        return 0
    except (OSError, RuntimeError, ValueError) as error:
        report["error"] = str(error)
        print(error, file=sys.stderr)
        return 1
    finally:
        write_json(out / "receipt.json", report)
        print("profile comparison status=" + report["status"])
        for field, ratio in report.get("candidate_to_baseline", {}).items():
            print(f"PROFILE RATIO metric={field} candidate_to_baseline={ratio:.6f}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("baseline", "candidate", "shaders", "wire", "out"):
        parser.add_argument("--" + name, type=pathlib.Path, required=True)
    parser.add_argument("--pairs", type=int, default=6)
    args = parser.parse_args()
    if not 2 <= args.pairs <= 15:
        parser.error("pairs must be in 2..15")
    return compare(args.baseline, args.candidate, args.shaders, args.wire,
                   args.out.resolve(), args.pairs)


if __name__ == "__main__":
    sys.exit(main())
