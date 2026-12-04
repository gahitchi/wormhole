#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Reconcile an existing private, qualified compute library with actual RPCs.

No shader recompilation or driver execution. Never use a package selected by
filename, shader count, or approximate identity. No original bytes are printed.
"""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import stat
import struct
import subprocess
import sys
import tempfile

from replay_title_pipelines import load, shader_parts, root_inventory, require
from qualify_title_shader_corpus import module_execution_inventory, translator_error_signature

MAX_BLOB = 1024*1024
MAX_PACKAGE = 128*MAX_BLOB
KINDS = {"sampled_image":0,"storage_image":1,"uniform_buffer":2,"sampler":3}

def digest(data):
    return hashlib.sha256(data).hexdigest()

def private_read(path, limit):
    m=path.lstat()
    require(stat.S_ISREG(m.st_mode) and not m.st_mode&0o077 and 0<m.st_size<=limit,
            "private regular file or extent")
    with path.open("rb") as f:
        data=f.read(limit+1)
    require(len(data)==m.st_size,"file changed during read")
    return data

def parse_package(raw):
    require(12<=len(raw)<=MAX_PACKAGE and raw[:8]==b"WHCSO1\0\0","compute library magic or size")
    n=struct.unpack_from("<I",raw,8)[0]
    require(1<=n<=64,"compute library entry budget")
    at=12;entries=[];seen=set()
    for _ in range(n):
        require(at+16<=len(raw),"truncated library entry")
        root_n,cs_n,spv_n,nd=struct.unpack_from("<4I",raw,at);at+=16
        require(all(0<x<=MAX_BLOB for x in (root_n,cs_n,spv_n)) and 1<=nd<=32,"invalid library entry extent")
        require(at+root_n+cs_n+spv_n+12*nd<=len(raw),"truncated library payload")
        root=raw[at:at+root_n];at+=root_n
        shader=raw[at:at+cs_n];at+=cs_n
        module=raw[at:at+spv_n];at+=spv_n
        bindings=[struct.unpack_from("<3I",raw,at+12*i) for i in range(nd)];at+=12*nd
        require(len(set((s,b) for s,b,k in bindings))==nd and
                all(s<=1 and k<=3 and b//1024==k for s,b,k in bindings),"invalid compute binding namespace")
        key=(digest(root),digest(shader))
        require(key not in seen,"duplicate compute library identity")
        seen.add(key);entries.append((key,root,shader,module,bindings))
    require(at==len(raw),"trailing compute library data")
    return entries

def actual_requests(captures):
    requests={};total=0;count=0;operations=Counter()
    for directory in captures:
        require(directory.is_dir() and not directory.is_symlink() and not directory.stat().st_mode&0o077,
                "capture directory must be private")
        for path in sorted(directory.glob("*.whpc")):
            count+=1;total+=path.lstat().st_size
            require(count<=4096 and total<=256*MAX_BLOB,"capture budget")
            _,_,op,body=load(path)
            if op not in (35,71):continue
            parts=shader_parts(op,body)
            require([x[0] for x in parts]==["root","cs"],"compute capture stage")
            root,shader=parts[0][1],parts[1][1]
            key=(digest(root),digest(shader))
            require(key not in requests or requests[key]==(root,shader),"capture digest collision")
            requests[key]=(root,shader);operations[str(op)]+=1
    require(requests,"no captured original compute requests")
    return requests,operations

def check_manifest(index,entry,row):
    key,root,shader,module,bindings=entry
    require(isinstance(row,dict) and row.get("index")==index and
            (row.get("root_sha256"),row.get("shader_sha256"))==key and
            row.get("normalized_spirv_sha256")==digest(module),"binding manifest identity mismatch")
    reflect=row.get("bindings")
    require(isinstance(reflect,list) and len(reflect)==len(bindings),"binding manifest count")
    require(sorted((v["set"],v["binding"],KINDS[v["kind"]]) for v in reflect)==sorted(bindings),
            "binding manifest namespace mismatch")
    physical=row.get("physical_resources")
    if physical is None:return "absent"
    require(isinstance(physical,list) and len(physical)<=32,"physical resource count")
    root_info=root_inventory(root)
    if root_info["flags"]!=0 or len(root_info["parameters"])!=1 or root_info["parameters"][0]["kind"]!=0:
        return "runtime_root_profile_unresolved"
    expected={(s,b%1024,k) for s,b,k in bindings if k!=3}
    actual=set();offsets=set()
    for p in physical:
        require(isinstance(p,dict),"physical binding record")
        s,b,k,offset=(p[x] for x in ("set","register","kind","byte_offset"))
        require(all(type(x) is int for x in (s,b,k,offset)) and 0<=offset<1024 and offset%32==0 and
                offset not in offsets and p["normalized_binding"]==b+1024*k,"physical binding offset or namespace")
        key=(s,b,k)
        require(key not in actual and key in expected,"physical binding not used")
        matches=[v for v in root_info["ranges"] if v["parameter"]==0 and v["space"]==s and
                 v["kind"]==k and v["register"]<=b and
                 (v["unbounded"] or b-v["register"]<v["count"])]
        require(len(matches)==1,"physical binding not uniquely declared in root")
        actual.add(key);offsets.add(offset)
    require(actual==expected,"incomplete physical binding manifest")
    # Identity and consistency, not independent evidence that the historical
    # compiler's physical offsets are semantically correct.
    return "recorded_map_consistent"

def metadata_by_shader(report):
    result={}
    require(isinstance(report.get("shaders"),list),"missing corpus rows")
    for row in report["shaders"]:
        if row.get("role")!="cs":continue
        sha=row["container_sha256"]
        threads={tuple(a["fssm_threads"]) for a in row.get("attempts",[]) if
                 isinstance(a.get("fssm_threads"),list) and a["fssm_threads"]==a.get("psv_threads") and
                 a.get("listing_path_kind") in ("pinned","independent_exact","literal_nop_prefix")}
        require(len(threads)==1,"missing or conflicting original compute group")
        result[sha]=list(next(iter(threads)))
    return result

def compiler_reasons(directory):
    if directory is None:return {}
    counts=Counter();files=sorted(directory.glob("*.json"))
    require(len(files)<=8192,"compiler diagnostics budget")
    for p in files:
        row=json.loads(private_read(p,128*1024))
        lines=[]
        for key in ("stdout_tail","stderr_tail"):
            for line in row.get(key,"").splitlines():
                line=line.strip()
                if not line or line.startswith("translate:"):continue
                if "shaders:" in line and "translated" in line:continue
                lines.append(translator_error_signature(line))
        for reason in set(lines) or {translator_error_signature(row.get("error"))}:
            counts[reason]+=1
    return dict(counts)

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--capture",type=Path,action="append",required=True)
    p.add_argument("--package",type=Path,required=True)
    p.add_argument("--bindings",type=Path,required=True)
    p.add_argument("--expect-package-sha",required=True)
    p.add_argument("--corpus-receipt",type=Path,required=True)
    p.add_argument("--compiler-errors",type=Path)
    p.add_argument("--out",type=Path,required=True)
    a=p.parse_args()
    os.umask(0o077)
    raw=private_read(a.package,MAX_PACKAGE)
    require(digest(raw)==a.expect_package_sha,"previous qualified package identity mismatch")
    entries=parse_package(raw)
    manifest=json.loads(private_read(a.bindings,MAX_BLOB))
    require(isinstance(manifest,list) and len(manifest)==len(entries),"binding manifest inventory")
    requests,operations=actual_requests(a.capture)
    metadata=metadata_by_shader(json.loads(private_read(a.corpus_receipt,64*MAX_BLOB)))
    out=a.out.resolve();out.mkdir(mode=0o700,exist_ok=False)
    rows=[];status=Counter();maps=Counter();matched=set()
    for i,entry in enumerate(entries):
        key,root,shader,module,bindings=entry
        if key not in requests:continue
        require(requests[key]==(root,shader),"exact capture/library bytes differ")
        matched.add(key)
        row=dict(index=i,root_sha256=key[0],shader_sha256=key[1],module_sha256=digest(module))
        try:
            row["physical_map"]=check_manifest(i,entry,manifest[i])
            maps[row["physical_map"]]+=1
            expected=metadata.get(key[1])
            require(expected is not None,"missing verified original group dimensions")
            row["execution_inventory"]=module_execution_inventory(module,"cs",expected)
            require(row["execution_inventory"]["local_size_matches_original"],"historical module LocalSize differs")
            require(row["execution_inventory"]["incomplete_binding_decorations"]==0 and
                    sorted(row["execution_inventory"]["decorated_bindings"])==sorted([s,b] for s,b,k in bindings),
                    "historical module descriptor coordinates differ")
            proc=subprocess.run(["spirv-val","--target-env","vulkan1.3","-"],input=module,
                                stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=30)
            require(proc.returncode==0,"historical module rejected by spirv-val")
            row["status"]="exact_identity_and_module_validated"
        except (RuntimeError,ValueError,TypeError,KeyError,struct.error,OSError,subprocess.TimeoutExpired) as e:
            row["status"]="revalidation_rejected";row["reason"]=translator_error_signature(str(e))
        status[row["status"]]+=1;rows.append(row)
    report=dict(scope="original_capture_existing_compute_library_reconciliation",
                package_sha256=digest(raw),package_entries=len(entries),captured_unique_requests=len(requests),
                capture_operations=dict(operations),exact_identity_matches=len(matched),
                unmatched_capture_requests=len(requests)-len(matched),
                module_status=dict(status),physical_map_status=dict(maps),
                previous_compiler_reasons=compiler_reasons(a.compiler_errors),
                runtime_admitted=False,semantic_equivalence_verified=False,
                compute_dispatch_verified=False,gameplay_verified=False,entries=rows)
    (out/"receipt.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if k!="entries"},indent=2))
    return 0 if len(matched)==len(requests) and status["exact_identity_and_module_validated"]==len(requests) else 1

def self_test():
    # Parser boundary checks, not synthetic GPU or shader qualification.
    raw=b"WHCSO1\0\0"+struct.pack("<I4I",1,1,1,1,1)+b"rsm"+struct.pack("<3I",1,2048,2)
    entries=parse_package(raw)
    require(len(entries)==1 and entries[0][0]==(digest(b"r"),digest(b"s")),"library identity regression")
    for bad in (raw[:-1],raw+b"x",raw[:8]+struct.pack("<I",65)+raw[12:],raw[:-4]+struct.pack("<I",3)):
        try:parse_package(bad)
        except RuntimeError:continue
        raise RuntimeError("invalid library parser input admitted")
    print("V07 COMPUTE_LIBRARY_RECONCILIATION_PARSER PASS")

if __name__=="__main__":
    if sys.argv[1:]==["--self-test"]:self_test()
    else:raise SystemExit(main())
