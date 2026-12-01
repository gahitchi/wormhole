#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Reconcile the observed loader imports with pinned local reference metadata.
Never loads any DLL or title, and never fetches or publishes source.
"""
import argparse
import hashlib
import json
import pathlib
import subprocess
from check_mvp_exports import exports

PIN = "6e2c5dab406139014ed3f710151de023519c4265"
TREE = "2973743849ba6563dbd3772cbcd8ddc889ada884"
ACCEPTED_XMEM = "f261071a6334e593c4c8aad26c191c67b89bb7dc8475a963aea9a6b99afe2f17"
MISSING = {"D3D12ConfigureVirtualMemoryX", "D3D12SerializeVersionedRootSignature"}
REVIEWED = {"D3D12XboxCreateDevice":13, "D3D12XboxGetProcessDebugFlags":15,
            "D3D12XboxSetProcessDebugFlags":16}
XMEM = {"XMemAlloc","XMemAllocDefault","XMemAllocatePhysicalPages","XMemFree",
        "XMemFreeDefault","XMemFreePhysicalPages","XMemGetWorkingSetStatistics",
        "XMemIsToolsMemAvailable","XMemMapPhysicalPages","XMemMapPhysicalPagesScatter",
        "XMemTransferMemory","XMemVirtualAlloc"}

def require(ok, msg):
    if not ok:
        raise ValueError(msg)

def git(source, *args):
    return subprocess.check_output(["git","-C",str(source),*args], text=True, timeout=30)

def binary_exports(path):
    require(path.is_file() and 0 < path.stat().st_size <= 64*1024*1024, "invalid reference provider extent")
    data = path.read_bytes()
    return hashlib.sha256(data).hexdigest(), exports(data, reference=True)

def reconcile(inventory, xmem, reference, source):
    require(inventory.get("scope") == "static_and_delay_import_metadata_only", "unexpected inventory scope")
    records = [r for m in inventory["modules"] for r in m["imports"]]
    require({r.get("name") for r in records if r["dll"]=="xmem.dll"} == XMEM, "XMem inventory changed")
    require({r.get("name") for r in records if r["status"]=="missing_native_export"} == MISSING,
            "native missing-import inventory changed")
    xhash, xmap = binary_exports(xmem)
    require(xhash == ACCEPTED_XMEM, "XMem binary differs from actual V02J accepted provider")
    require(XMEM <= xmap.keys(), "required XMem export absent")
    extensions = {"TuxBoxAcquirePhysicalAccess":37,"TuxBoxAcquirePhysicalBacking":38,
                  "TuxBoxAcquirePhysicalBackingRuns":39,"TuxBoxNotePhysicalWrite":43,
                  "TuxBoxReleasePhysicalBacking":46,"TuxBoxScanPhysicalWrites":47,
                  "TuxBoxSetBackingInvalidationCallback":48,"TuxBoxValidatePinnedPageMappings":50,
                  "TuxBoxWatchHeldPages":51}
    require(all(xmap.get(k)==v for k,v in extensions.items()), "XMem backing extension ordinals changed")
    dhash, dmap = binary_exports(reference)
    require(len(dmap)==55 and all(dmap.get(k)==v for k,v in REVIEWED.items()),
            "reference D3D12 export contract differs from reviewed 55-name map")
    require(MISSING <= dmap.keys(), "missing required reference D3D12 export")
    require(git(source,"rev-parse","--verify",PIN+"^{tree}").strip()==TREE,"TuxBox source tree mismatch")
    # Collect only source matches relevant to the two requested exports.
    # This includes declarations/definitions, without dumping whole modules.
    match = subprocess.run(["git","-C",str(source),"grep","-n","-C","24","-e",
                            "D3D12ConfigureVirtualMemoryX","-e","D3D12SerializeVersionedRootSignature",
                            "-e","configure_virtual_memory","-e","serialize_versioned_root_signature",
                            PIN,"--","runtime/d3d12"],capture_output=True,text=True,timeout=60)
    require(match.returncode==0 and match.stdout.strip(),"required reference declarations not found")
    require(len(match.stdout)<=160000,"reference excerpt unexpectedly large")
    result = {"scope":"local_reference_abi_reconciliation",
              "xmem_sha256":xhash,"xmem_prior_receipt_reused":True,
              "xmem_required_exports":{k:xmap[k] for k in sorted(XMEM)},
              "xmem_backing_extensions":extensions,
              "reference_d3d12_sha256":dhash,
              "required_d3d12_ordinals":{k:dmap[k] for k in sorted(MISSING|REVIEWED.keys())},
              "tuxbox_commit":PIN,"tuxbox_tree":TREE,
              "dynamic_lookup_verified":False,"com_slots_verified":False,
              "title_execution_verified":False,"title_execution_authorized":False}
    return result, match.stdout

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--inventory",type=pathlib.Path,required=True)
    p.add_argument("--xmem",type=pathlib.Path,required=True)
    p.add_argument("--reference",type=pathlib.Path,required=True)
    p.add_argument("--source",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    a=p.parse_args()
    require(a.inventory.stat().st_size<=1024*1024,"oversized import inventory")
    r, excerpt = reconcile(json.loads(a.inventory.read_text()),a.xmem,a.reference,a.source)
    a.out.mkdir(mode=0o700,parents=True,exist_ok=False)
    (a.out/"abi-report.json").write_text(json.dumps(r,indent=2)+"\n")
    (a.out/"reference-excerpts.txt").write_text(excerpt)
    print(json.dumps(r,indent=2))
    print("MVP ABI DEPENDENCIES PASS (metadata only)")
    print("REFERENCE_SOURCE_EXCERPTS="+str(a.out/"reference-excerpts.txt"))

if __name__=="__main__":
    main()
