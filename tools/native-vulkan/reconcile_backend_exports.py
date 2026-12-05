#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Compare authorized local reference and native PE export metadata.
No network, source acquisition, DLL loading, title execution or provider copying.
Static matches never establish ABI signatures or COM behavior.
"""
import argparse
import hashlib
import json
from pathlib import Path
import stat

from check_mvp_exports import exports

LIMIT = 64 * 1024 * 1024

def inventory(path):
    if path.is_symlink() or not stat.S_ISREG(path.stat().st_mode):
        raise ValueError("provider must be a regular non-symlink file")
    with path.open("rb") as stream:
        data = stream.read(LIMIT + 1)
    if not 0 < len(data) <= LIMIT:
        raise ValueError("provider size outside bounds")
    forwarders = {}
    names = exports(data, reference=True, forwarders=forwarders)
    return names, forwarders, hashlib.sha256(data).hexdigest()

def compare(reference, native, ref_forwarders=None, native_forwarders=None):
    ref_forwarders = ref_forwarders or {}
    native_forwarders = native_forwarders or {}
    shared = reference.keys() & native.keys()
    exact = sorted(k for k in shared if reference[k] == native[k])
    mismatches = {k: {"reference": reference[k], "native": native[k]}
                  for k in sorted(shared) if reference[k] != native[k]}
    missing = {k: reference[k] for k in sorted(reference.keys() - native.keys())}
    extra = {k: native[k] for k in sorted(native.keys() - reference.keys())}
    def by_ordinal(names):
        result = {}
        for name, ordinal in names.items():
            result.setdefault(ordinal, []).append(name)
        return {k: sorted(v) for k, v in result.items()}
    ro, no = by_ordinal(reference), by_ordinal(native)
    conflicts = [{"ordinal": k, "reference": ro[k], "native": no[k]}
                 for k in sorted(ro.keys() & no.keys()) if ro[k] != no[k]]
    forwarded = sorted(ref_forwarders.keys() | native_forwarders.keys())
    return {
        "scope": "static_named_pe_exports_only",
        "reference_count": len(reference), "native_count": len(native),
        "matching_name_and_ordinal": exact,
        "reference_only": missing, "native_only": extra,
        "ordinal_mismatches": mismatches, "ordinal_alias_conflicts": conflicts,
        "forwarded_names": forwarded,
        "reference_names_and_ordinals_covered": not missing and not mismatches,
        "identical_named_export_map": reference == native,
        "signature_verified": False, "com_slots_verified": False,
        "backend_equivalence_verified": False,
        "title_execution_authorized": False, "gameplay_verified": False,
    }

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, required=True)
    parser.add_argument("--native", type=Path, required=True)
    args = parser.parse_args()
    ref, rf, rh = inventory(args.reference)
    native, nf, nh = inventory(args.native)
    report = compare(ref, native, rf, nf)
    report.update(reference_sha256=rh, native_sha256=nh)
    print(json.dumps(report, indent=2, sort_keys=True))
    # Report differences without silently treating them as compatibility.
    return 0 if (report["reference_names_and_ordinals_covered"]
                 and not report["ordinal_alias_conflicts"]
                 and not report["forwarded_names"]) else 1

if __name__ == "__main__":
    raise SystemExit(main())
