#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Summarize private numeric pipeline telemetry; never emit original log lines."""
import argparse
from collections import Counter
import json
from pathlib import Path
import re

PREFIX = re.compile(r"WORMHOLE_PSO pid=(\d+) id=(\d+) input_bytes=(\d+) event=(\w+)(?:\s|$)")
FIELDS = re.compile(r"\b([a-z_]+)=([^\s]+)")
LARGE = 512 << 10

def distribution(values):
    values = sorted(values)
    if not values:
        return None
    def percentile(p):
        return values[(len(values) * p + 99) // 100 - 1]
    return {"count": len(values), "p50": percentile(50), "p95": percentile(95), "max": values[-1]}

def summarize(lines):
    attempts = {}
    counts = Counter()
    statuses = Counter()
    anomalies = Counter()
    admission, durations, large_durations = [], [], []
    peak = peak_large = reserved = reserved_jobs = waiters = 0
    for line in lines:
        if "WORMHOLE_PSO " not in line:
            continue
        match = PREFIX.search(line)
        if not match:
            anomalies["malformed_prefix"] += 1
            continue
        pid, ident, size = map(int, match.groups()[:3])
        event = match.group(4)
        fields = dict(FIELDS.findall(line[match.end():]))
        key = (pid, ident)
        if key not in attempts:
            attempts[key] = (size, [])
        original, events = attempts[key]
        if original != size:
            anomalies["inconsistent_input"] += 1
        if event in events:
            anomalies["duplicate_event"] += 1
            continue
        if event not in {"admitted", "denied", "begin", "end", "spawn_failed"}:
            anomalies["unknown_event"] += 1
            continue
        events.append(event)
        counts[event] += 1
        try:
            if event in ("admitted", "denied"):
                admission.append(int(fields["admission_us"]))
            if event == "admitted":
                reserved = max(reserved, int(fields["reserved_bytes"]))
                reserved_jobs = max(reserved_jobs, int(fields["reserved_jobs"]))
                waiters = max(waiters, int(fields["waiters"]))
            if event in ("begin", "end"):
                peak = max(peak, int(fields["peak"]))
                peak_large = max(peak_large, int(fields["peak_large"]))
            if event == "end":
                elapsed = int(fields["driver_us"])
                durations.append(elapsed)
                if size >= LARGE:
                    large_durations.append(elapsed)
                status = fields["status"]
                if not re.fullmatch(r"[0-9a-f]{8}|unwind", status):
                    raise ValueError("invalid status")
                statuses[status] += 1
        except (ValueError, KeyError):
            anomalies["malformed_fields"] += 1
    complete = incomplete = 0
    for _, events in attempts.values():
        if events in (["admitted", "begin", "end"], ["denied"], ["admitted", "spawn_failed"]):
            complete += 1
        elif events in (["admitted"], ["admitted", "begin"]):
            incomplete += 1
        else:
            anomalies["unexpected_lifecycle"] += 1
    return {
        "scope": "numeric bounded-mode callback telemetry; no host RAM or GPU residency measurements",
        "attempts": len(attempts), "complete": complete, "incomplete": incomplete,
        "processes": len({pid for pid, _ in attempts}),
        "events": dict(counts), "statuses": dict(statuses), "anomalies": dict(anomalies),
        "admission_us": distribution(admission), "callback_us": distribution(durations),
        "large_callback_us": distribution(large_durations),
        "observed_peak_active": peak, "observed_peak_large": peak_large,
        "sampled_reserved_input_bytes": reserved, "sampled_reserved_jobs": reserved_jobs,
        "sampled_waiters": waiters,
        "capture_clean": bool(attempts) and not anomalies and not incomplete,
    }

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    args = parser.parse_args()
    with args.log.open(errors="replace") as stream:
        print(json.dumps(summarize(stream), indent=2))

if __name__ == "__main__":
    main()
