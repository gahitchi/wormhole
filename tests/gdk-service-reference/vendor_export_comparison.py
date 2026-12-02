#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Static public PC runtime export comparison; not a console ABI adapter.

Only the signed vendor runtime and reviewed public-name inventory are inputs.
An export name or ordinal match is not a calling-contract or service proof.
No DLL is installed or loaded here.
"""
import argparse
import hashlib
import json
from pathlib import Path
import sys

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"tools/native-vulkan"))
from check_mvp_exports import exports

SDK_HASH = "7852dfd8dae0d74d82419a9740af7996725dd8cc2aee0d32ba7e145e8dcb0ac3"
REVIEWED = {"InitializeApiImpl":1,"InitializeApiImplEx":2,"QueryApiImpl":3,
            "UninitializeApiImpl":4,"XErrorReport":5}

def compare(found):
    return {"scope":"public_pc_runtime_export_comparison_only",
            "required_names_present":set(REVIEWED)<=found.keys(),
            "required_ordinals_match":all(found.get(k)==v for k,v in REVIEWED.items()),
            "reviewed_export_count":len(REVIEWED),"vendor_named_export_count":len(found),
            "missing_reviewed_names":sorted(REVIEWED.keys()-found.keys()),
            "ordinal_mismatches":[{"name":k,"reviewed":v,"vendor":found[k]}
                                  for k,v in sorted(REVIEWED.items()) if k in found and found[k]!=v],
            "console_abi_verified":False,"service_interoperability_verified":False,
            "title_provider_admitted":False}

def inspect(path):
    if path.is_symlink() or not path.is_file() or not 0<path.stat().st_size<=128*1024**2:
        raise ValueError("invalid vendor runtime file")
    data=path.read_bytes()
    if hashlib.sha256(data).hexdigest()!=SDK_HASH:
        raise ValueError("unexpected vendor runtime identity")
    report=compare(exports(data,reference=True))
    report["runtime_sha256"]=SDK_HASH
    return report

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime",type=Path,required=True)
    parser.add_argument("--out",type=Path,required=True)
    a=parser.parse_args()
    report=inspect(a.runtime)
    with a.out.open("x",encoding="utf-8") as file:
        json.dump(report,file,indent=2,sort_keys=True)
        file.write("\n")
    print(json.dumps(report,indent=2,sort_keys=True))

if __name__=="__main__":main()
