#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Rank actual failed-pipeline translation lookups against the accepted warm cache."""
import argparse
from collections import Counter
import json
from pathlib import Path
import re
import sys
import stat

KEY = r"[a-f0-9]{64}"
PATTERNS = {".dxbc": KEY, ".wave32": KEY + "_w32",
            ".stencil": KEY + "_rt[0-7]", ".link": "_".join([KEY]*3)}
STAGE = re.compile(r"(VS|PS|DS|HS|GS|CS|AS|MS)\.(used|missing)=([^\s]+)", re.I)
OUTCOME = re.compile(r"0x[0-9a-f]{8}|stand-in|not listed")
# Only select shader-compatibility candidates, not scheduler/allocator OOM.
SELECTABLE = {"0x80004001", "0x80070057", "0x80004005"}

def request_name(key):
    names = [key+ext for ext, pattern in PATTERNS.items() if re.fullmatch(pattern, key)]
    return names[0] if len(names) == 1 else None

def regular(path):
    try:
        return stat.S_ISREG(path.lstat().st_mode)
    except FileNotFoundError:
        return False

def reference_status(cache, key):
    # This is the original reference namespace, NOT a reconstruction of the
    # mutable overlay. Do not equate historical markers with current results.
    marker = cache / (key+".unsupported")
    if regular(marker) and marker.stat().st_size == len(key) and marker.read_text() == key:
        reason = cache / (key+".reason")
        if regular(reason) and 0 < reason.stat().st_size <= 512:
            return "refused", reason.read_text(errors="replace")
        return "refused", None
    if regular(cache / (key+".cso")) and regular(cache / (key+".sha256")):
        return "prepared_metadata", None
    return "unknown", None

def rank(lines, cache, archive, buckets, limit):
    rows = Counter()
    unresolved = Counter()
    weights = Counter()
    reasons = {}
    seen_rows = set()
    outcomes = Counter()
    ambiguous_rows = excluded_rows = invalid = total = 0
    iterator = iter(lines)
    if next(iterator, "").rstrip("\r\n") != "count\toutcome\tpath\tstages":
        raise ValueError("unexpected failure ledger header")
    for line in iterator:
        fields = line.rstrip("\r\n").split("\t")
        if len(fields) != 4 or not fields[0].isascii() or not fields[0].isdigit():
            invalid += 1
            continue
        count, outcome, path, stages = int(fields[0]), *fields[1:]
        if count <= 0 or not OUTCOME.fullmatch(outcome):
            invalid += 1
            continue
        row = tuple(fields[1:])
        if row in seen_rows:
            invalid += 1
            continue
        seen_rows.add(row)
        total += count
        outcomes[outcome] += count
        if outcome not in SELECTABLE:
            excluded_rows += count
            continue
        notes = [(stage.upper(), state.lower(), key) for stage, state, key in STAGE.findall(stages)]
        used = {stage for stage,state,key in notes if state == "used"}
        keys = {key for stage,state,key in notes if state == "missing" and stage not in used
                and request_name(key) is not None}
        if not keys:
            ambiguous_rows += count
            continue
        row_buckets = set()
        for key in sorted(keys):
            if key not in reasons:
                state, reason = reference_status(cache,key)
                bucket = ("cached_reason_unavailable" if reason is None else
                          next((label for label, pattern in buckets
                                if re.search(pattern, reason, re.IGNORECASE)), "other_refusal"))
                name = request_name(key)
                path = archive / name
                exists = (path.is_dir() and not path.is_symlink() if name.endswith(".link")
                          else regular(path))
                reasons[key] = (state, bucket, exists)
            state, bucket, exists = reasons[key]
            unresolved[state] += count
            if state == "refused":
                row_buckets.add(bucket)
                if exists:
                    weights[key] += count
        for bucket in row_buckets:
            rows[bucket] += count
    if invalid:
        raise ValueError(f"{invalid} malformed or duplicate ledger rows; no replay selection written")
    selected = sorted(weights, key=lambda k: (-weights[k], k))[:limit]
    return ({
        "scope": "sampled pipeline ledger; reference-cache markers only; overlapping request exposure is not causal attribution",
        "pipeline_outcome_events": dict(outcomes),
        "total_recorded_events": total,
        "distinct_ledger_rows": len(seen_rows),
        "excluded_non_shader_outcome_events": excluded_rows,
        "events_without_definite_missing_request": ambiguous_rows,
        "missing_request_exposures_by_reference_state": dict(unresolved),
        "refusal_bucket_event_exposures_nonexclusive": dict(rows.most_common()),
        "distinct_replayable_reference_refusals": len(weights),
        "selected_requests": len(selected),
        "selected_refusal_buckets": dict(Counter(reasons[k][1] for k in selected)),
        "selection_written": bool(selected),
        "ledger_is_complete_through_termination": False,
    }, {"schema": 1, "scope": "private replay selection only", "requests": sorted(request_name(k) for k in selected)})

def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("ledger", "runtime-cache", "archive", "output"):
        p.add_argument("--"+name, type=Path, required=True)
    p.add_argument("--limit", type=int, default=16)
    a = p.parse_args()
    if not 1 <= a.limit <= 64:
        p.error("limit must be 1..64")
    root = Path(__file__).resolve().parents[2]
    sys.path.insert(0,str(root/"engine"))
    from project_tuxbox.scarlett_report import REFUSALS
    out = a.output.resolve()
    if (out.exists() or any(out.is_relative_to(x.resolve()) for x in (a.runtime_cache, a.archive))
            or not a.runtime_cache.is_dir() or not a.archive.is_dir() or not regular(a.ledger)):
        p.error("missing inputs or unsafe output path")
    with a.ledger.open() as stream:
        report, selection = rank(stream, a.runtime_cache, a.archive, REFUSALS, a.limit)
    out.mkdir(parents=True, mode=0o700)
    (out/"aggregate.json").write_text(json.dumps(report,indent=2)+"\n")
    if report["selection_written"]:
        with (out/"private-selection.json").open("x", encoding="utf-8") as stream:
            # Output directory is private; never publish the manifest.
            json.dump(selection,stream)
    print(json.dumps(report,indent=2))
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
