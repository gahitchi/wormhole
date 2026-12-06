#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Compare reviewed interface facts with actual provider dispatch bindings.

A slot present in this inventory is not evidence that the game uses it;
a bound slot is not evidence that every argument or GPU operation works.
Never treat reserved table capacity as the denominator.
"""
import argparse
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[2]

def bindings(text):
    result = {}
    for table, index, function in re.findall(r"\bSLOT\((\w+),\s*(\d+),\s*(\w+)\)", text):
        index = int(index)
        existing = result.setdefault(table, {}).get(index)
        if existing and existing != function:
            raise RuntimeError(f"duplicate incompatible binding {table}:{index}")
        result[table][index] = function
    if "memcpy(retail_list6_vt,list_vt,sizeof(retail_list6_vt))" not in text:
        raise RuntimeError("retail list inheritance changed; review audit")
    result["retail_list6_vt"] = {**result["list_vt"], **result["retail_list6_vt"]}
    return result

def audit(source, reference):
    found = bindings(source)
    tables = {}
    for name, slots in reference["tables"].items():
        present = found.get(name, {})
        reviewed = {int(k):v for k,v in slots.items()}
        tables[name] = {
            "reviewed": len(reviewed),
            "bound": sum(k in present for k in reviewed),
            "missing": [{"slot":k,"behavior":v} for k,v in sorted(reviewed.items()) if k not in present],
            "bindings": {str(k):present[k] for k in sorted(reviewed) if k in present},
            "semantic_qualification": False,
        }
    return {"scope":reference["scope"], "reference":reference["reference"],"tables":tables,
            "gameplay_verified":False}

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out",type=Path)
    parser.add_argument("--require-bound",action="append",default=[])
    args=parser.parse_args()
    ref=json.loads((Path(__file__).with_name("retail-interface-reference.json")).read_text())
    report=audit((ROOT/"guest/xbox-native-provider.c").read_text(),ref)
    for required in args.require_bound:
        table,slot=required.split(":")
        if slot not in report["tables"][table]["bindings"]:
            raise SystemExit("required reviewed binding missing: "+required)
    if args.out:
        args.out.write_text(json.dumps(report,indent=2)+"\n")
    for table,row in report["tables"].items():
        print(f"G01 INTERFACE_COVERAGE {table} reviewed={row['reviewed']} bound={row['bound']} missing={len(row['missing'])}")
    print("G01 INTERFACE_AUDIT PASS semantic_qualification=0")
if __name__=="__main__":
    main()
