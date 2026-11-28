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
# Wine quotes debug strings, including the escaped trailing newline.
WINE_END = re.compile(r'(?:\\r)?\\n(?:\\0)?"\s*$')
NUMERIC_FIELDS = {
    "admitted": ("admission_us", "reserved_bytes", "reserved_jobs", "waiters"),
    "denied": ("admission_us",),
    "begin": ("active", "large", "peak", "peak_large"),
    "end": ("driver_us", "active", "large", "peak", "peak_large"),
    "spawn_failed": (),
}
DENIAL_REASONS = {"Admission(ZeroRequest)", "Admission(JobLimit)",
                  "Admission(ByteLimit)", "Admission(LargeLimit)", "WaiterLimit", "Timeout"}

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
    echoes = 0
    missing_fields = Counter()
    invalid_fields = Counter()
    denial_reasons = Counter()
    admission, durations, large_durations = [], [], []
    peak = peak_large = reserved = reserved_jobs = waiters = 0
    for line in lines:
        if "WORMHOLE_PSO " not in line:
            continue
        # Phase-1 ownership samples share the prefix but are not callbacks.
        # Ignore only fully formed numeric samples; malformed callbacks
        # must still be counted as anomalies.
        if re.search(r"WORMHOLE_PSO pid=\d+ sample=\d+ unix_ms=\d+ acquired_bytes=\d+ released_bytes=\d+ acquisitions=\d+(?=\s|\\n|$)", line):
            continue
        match = PREFIX.search(line)
        if not match:
            anomalies["malformed_prefix"] += 1
            continue
        pid, ident, size = map(int, match.groups()[:3])
        event = match.group(4)
        payload = WINE_END.sub("", line[match.end():]).strip()
        fields = dict(FIELDS.findall(payload))
        key = (pid, ident)
        if key not in attempts:
            attempts[key] = (size, {})
        original, records = attempts[key]
        if original != size:
            anomalies["inconsistent_input"] += 1
            continue
        if event not in NUMERIC_FIELDS:
            anomalies["unknown_event"] += 1
            continue
        if event in records:
            if records[event] == fields:
                echoes += 1
            else:
                anomalies["conflicting_duplicate_event"] += 1
            continue
        records[event] = fields
        counts[event] += 1
        numbers = {}
        valid = True
        for field in NUMERIC_FIELDS[event]:
            value = fields.get(field)
            if value is None:
                missing_fields[f"{event}.{field}"] += 1
                valid = False
            elif not re.fullmatch(r"[0-9]+", value):
                invalid_fields[f"{event}.{field}"] += 1
                valid = False
            else:
                numbers[field] = int(value)
        if event in ("admitted", "denied") and "admission_us" in numbers:
            admission.append(numbers["admission_us"])
        if event == "denied":
            reason = fields.get("reason")
            if reason in DENIAL_REASONS:
                denial_reasons[reason] += 1
            else:
                valid = False
                (missing_fields if reason is None else invalid_fields)["denied.reason"] += 1
        if event == "admitted":
            reserved = max(reserved, numbers.get("reserved_bytes", 0))
            reserved_jobs = max(reserved_jobs, numbers.get("reserved_jobs", 0))
            waiters = max(waiters, numbers.get("waiters", 0))
        if event in ("begin", "end"):
            peak = max(peak, numbers.get("peak", 0))
            peak_large = max(peak_large, numbers.get("peak_large", 0))
        if event == "end":
            if "driver_us" in numbers:
                elapsed = numbers["driver_us"]
                durations.append(elapsed)
                if size >= LARGE:
                    large_durations.append(elapsed)
            status = fields.get("status")
            if status is not None and re.fullmatch(r"[0-9a-f]{8}|unwind", status):
                statuses[status] += 1
            else:
                valid = False
                (missing_fields if status is None else invalid_fields)["end.status"] += 1
        if not valid:
            anomalies["malformed_fields"] += 1
    complete = incomplete = 0
    for _, records in attempts.values():
        events = list(records)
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
        "identical_debug_echoes": echoes, "denial_reasons": dict(denial_reasons),
        "missing_fields": dict(missing_fields), "invalid_fields": dict(invalid_fields),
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
