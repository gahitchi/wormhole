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
import socket
import time
import re
import sys
import tempfile
import zlib

from replay_title_pipelines import load, shader_parts, root_inventory, require, call, reply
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
    requests={};wire={};total=0;count=0;operations=Counter()
    for directory in captures:
        require(directory.is_dir() and not directory.is_symlink() and not directory.stat().st_mode&0o077,
                "capture directory must be private")
        for path in sorted(directory.glob("*.whpc")):
            count+=1;total+=path.lstat().st_size
            require(count<=4096 and total<=256*MAX_BLOB,"capture budget")
            _,mask,op,body=load(path)
            if op not in (35,71):continue
            parts=shader_parts(op,body)
            require([x[0] for x in parts]==["root","cs"],"compute capture stage")
            root,shader=parts[0][1],parts[1][1]
            key=(digest(root),digest(shader))
            require(key not in requests or requests[key]==(root,shader),"capture digest collision")
            requests[key]=(root,shader);operations[str(op)]+=1
            wire[(key,mask,op)]=body
    require(requests,"no captured original compute requests")
    return requests,operations,wire

def check_manifest_identity(index,entry,row):
    key,root,shader,module,bindings=entry
    require(isinstance(row,dict) and row.get("index")==index and
            (row.get("root_sha256"),row.get("shader_sha256"))==key and
            row.get("normalized_spirv_sha256")==digest(module),"binding manifest identity mismatch")
    reflect=row.get("bindings")
    require(isinstance(reflect,list) and len(reflect)==len(bindings),"binding manifest count")
    require(sorted((v["set"],v["binding"],KINDS[v["kind"]]) for v in reflect)==sorted(bindings),
            "binding manifest namespace mismatch")
    require("physical_resources" in row,"missing physical resources field")

def original_physical_evidence(shader):
    # Independent Python metadata parser. The native host independently
    # verifies original bytes; neither parser trusts the historical offsets.
    def u32(b,p):return struct.unpack_from("<I",b,p)[0]
    def u64(b,p):return struct.unpack_from("<Q",b,p)[0]
    def region(b,p,n):
        require(0<=p<=len(b) and 0<=n<=len(b)-p,"metadata extent")
        return b[p:p+n]
    require(len(shader)>=32 and shader[:4]==b"DXBC" and u32(shader,20)==1 and
            u32(shader,24)==len(shader),"original DXBC envelope")
    n=u32(shader,28);require(1<=n<=4096,"DXBC part budget")
    chunks={};spans=[]
    for i in range(n):
        pos=u32(shader,32+4*i);require(pos>=32+4*n,"DXBC directory overlap")
        tag=region(shader,pos,4);size=u32(shader,pos+4);body=region(shader,pos+8,size)
        spans.append((pos,pos+8+size))
        if tag in (b"PSV0",b"DXIL"):
            require(tag not in chunks,"duplicate shader metadata part");chunks[tag]=body
        require(tag not in (b"RTS0",b"ACCC",b"FSPX"),"ambiguous compute container")
    def disjoint(spans):
        ordered=sorted(spans)
        require(all(a[1]<=b[0] for a,b in zip(ordered,ordered[1:])),"metadata regions overlap")
    disjoint(spans)
    psv=chunks[b"PSV0"];dxil=chunks[b"DXIL"]
    rt=u32(psv,0);at=4+rt
    require(rt>=48 and region(psv,28,1)==b"\x05","compute PSV runtime")
    n,stride=struct.unpack_from("<2I",psv,at)
    require(1<=n<=128 and 16<=stride<=64 and stride%4==0,"PSV resource table")
    table=region(psv,at+8,n*stride)
    resources=[struct.unpack_from("<4I",table,i*stride) for i in range(n)]
    require(all(x[2]<=x[3] for x in resources),"invalid PSV register span")
    require(u32(dxil,0)>>16==5 and u32(dxil,4)*4==len(dxil) and
            dxil[8:12]==b"DXIL" and dxil[24:28]==b"XDAT","XDAT compute envelope")
    n=u32(dxil,28);require(1<=n<=128,"XDAT part budget")
    spans=[];programs=[]
    for i in range(n):
        tag,pos,size=struct.unpack_from("<3I",dxil,36+i*12)
        require(pos>=36+n*12 and size>0,"XDAT section extent")
        body=region(dxil,pos,size);spans.append((pos,pos+size))
        if tag==13:programs.append(body)
    disjoint(spans);require(len(programs)==1,"ambiguous XDAT variants")
    b=programs[0]
    require(b[:4]==b"XBCH" and u32(b,4)==3,"unsupported XBCH encoding")
    compressed,expected=struct.unpack_from("<2Q",b,8)
    require(256<=expected<=4*MAX_BLOB and compressed==len(b)-24,"XBCH budget")
    dec=zlib.decompressobj();program=dec.decompress(b[24:],expected+1)
    require(dec.eof and not dec.unused_data and not dec.unconsumed_tail and len(program)==expected,"XBCH exact decompression")
    require(program[:8]==b"FSSM\x01\x01\0\0" and u64(program,8)==len(program)-16 and
            u64(program,16)==6,"FSSM binding envelope")
    stages=[u64(program,24+8*i) for i in range(12)]
    require(all((value!=0xdeadbeefdeadbeef)==(i==11) for i,value in enumerate(stages)),"FSSM stage directory")
    desc=16+stages[11];require(desc>=120,"FSSM stage descriptor")
    region(program,desc,112);code=16+u64(program,desc);size=u64(program,desc+8)
    require(code>=desc+128 and size>0 and size%4==0,"FSSM executable region")
    region(program,code,size)
    spans=[(desc,desc+112),(code-16,code+size)]
    def fssm_rows(off,count):
        n=u32(program,count);pos=u64(program,off)
        require(1<=n<=128 and pos>=0xf0 and pos%4==0,"FSSM physical table extent")
        pos+=16;body=region(program,pos,n*20);spans.append((pos,pos+n*20))
        return list(struct.iter_unpack("<5I",body))
    users=fssm_rows(0xe8,0xf8);used=fssm_rows(0xf0,0xfc)
    disjoint(spans)
    return users,used,resources

def evidence_matches(evidence,kind,space,register,offset):
    users,used,psv=evidence
    if offset%32 or not 0<=offset<1024 or kind not in (0,1,2):return False
    dword=offset//4
    u=[v for v in users if v[0]==3 and v[1]==dword and v[4]&255==4]
    r=[v for v in used if v[1]==dword and (v[4]>>8)&255==4]
    cls,loc,ty=((0x300,0x408,3),(0x303,0x408,6),(0x302,0x404,2))[kind]
    p=[v for v in psv if v[0]==ty and v[2]<=register<=v[3]]
    return (u==[(3,dword,1,register,4)] and len(r)==1 and
            (r[0][0],r[0][2],r[0][4])==(cls,register,loc) and
            p==[(ty,space,register,register)] and
            sum(v[0]==cls and v[2]==register for v in used)==1)

def singleton_uniform_block(module,space,binding):
    """Independently verify one scalar DWORD, directly in a Uniform Block."""
    require(len(module)>=20 and len(module)%4==0,"SPIR-V word extent")
    words=struct.unpack("<"+"I"*(len(module)//4),module)
    require(words[0]==0x07230203 and 0<words[3]<=1048576,"SPIR-V header")
    scalars=set();structs={};pointers={};variables={};sets={};binds={};blocks=set()
    offsets={};other_members=set();i=5
    def add(d,key,value):
        require(key not in d,"duplicate singleton layout record")
        d[key]=value
    while i<len(words):
        n,op=words[i]>>16,words[i]&65535
        require(0<n<=len(words)-i,"SPIR-V instruction extent")
        w=words[i:i+n]
        if (op==21 and n==4 and w[2]==32 and w[3]<=1) or (op==22 and n==3 and w[2]==32):
            scalars.add(w[1])
        elif op==30 and n==3:add(structs,w[1],w[2])
        elif op==32 and n==4 and w[2]==2:add(pointers,w[1],w[3])
        elif op==59 and n==4 and w[3]==2:add(variables,w[2],w[1])
        elif op==71 and n==4 and w[2] in (33,34):add(binds if w[2]==33 else sets,w[1],w[3])
        elif op==71 and n==3 and w[2]==2:blocks.add(w[1])
        elif op==72 and n==5 and w[3]==35:add(offsets,(w[1],w[2]),w[4])
        elif op==72 and n>=4:other_members.add(w[1])
        elif op in (73,74,75):return False
        i+=n
    match=[p for v,p in variables.items() if sets.get(v)==space and binds.get(v)==binding]
    if len(match)!=1:return False
    block=pointers.get(match[0])
    return (block in blocks and structs.get(block) in scalars and block not in other_members and
            {k:v for k,v in offsets.items() if k[0]==block}=={(block,0):0})

def inline_constant_matches(evidence,space,register):
    users,used,psv=evidence
    return ([v for v in users if v[0]==0 and v[3]==register]==[(0,0,1,register,0x105)] and
            [v for v in used if v[0]==2 and v[2]==register]==[(2,0,register,0,0x10504)] and
            [v for v in psv if v[0]==2 and v[2]<=register<=v[3]]==[(2,space,register,register)])

def derive_inline_profile(entry):
    _,root,shader,module,bindings=entry
    info=root_inventory(root);params=info["parameters"]
    if info["flags"]!=0 or len(params)!=2 or params[0]["kind"]!=0 or params[1]["kind"]!=1:
        return None
    if any(p["visibility"]!=0 for p in params) or params[1]["words"]!=1:return None
    p=params[1];space,register=p["space"],p["register"]
    coordinate=(space,2048+register,2)
    if coordinate not in bindings:return None
    evidence=original_physical_evidence(shader)
    if not inline_constant_matches(evidence,space,register) or not singleton_uniform_block(module,space,2048+register):
        return None
    physical=[]
    for s,b,k in bindings:
        if k==3 or (s,b,k)==coordinate:continue
        r=b%1024
        slots=[offset for offset in range(0,1024,32) if evidence_matches(evidence,k,s,r,offset)]
        require(len(slots)==1,"inline table mapping not unique")
        require(any(v["parameter"]==0 and v["space"]==s and v["kind"]==k for v in info["ranges"]),
                "inline table class/space absent")
        physical.append(dict(set=s,register=r,kind=k,normalized_binding=b,byte_offset=slots[0]))
    require(bool(physical),"inline profile requires physical table")
    return expected_masks(physical)+[1,0]

def check_physical_map(entry,row):
    _,root,shader,_,bindings=entry
    physical=row["physical_resources"]
    if physical is None:return "inline_constant_corroborated" if derive_inline_profile(entry) is not None else "absent"
    require(isinstance(physical,list) and len(physical)<=32,"physical resource count")
    root_info=root_inventory(root)
    if root_info["flags"]!=0 or len(root_info["parameters"])!=1 or root_info["parameters"][0]["kind"]!=0 or root_info["parameters"][0]["visibility"]!=0:
        return "runtime_root_profile_unresolved"
    expected={(s,b%1024,k) for s,b,k in bindings if k!=3}
    actual=set();offsets=set();compact=False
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
        require(len(matches)<=1,"ambiguous physical binding root declaration")
        if not matches:
            require(any(v["parameter"]==0 and v["kind"]==k and v["space"]==s for v in root_info["ranges"]),
                    "physical descriptor class/space absent from table")
            compact=True
        actual.add(key);offsets.add(offset)
    require(actual==expected,"incomplete physical binding manifest")
    # Root agreement alone does not establish a physical shader slot.
    # Require original metadata even for non-compact real containers.
    # This proves coordinate agreement, not shader semantic equivalence.
    if compact or shader.startswith(b"DXBC"):
        evidence=original_physical_evidence(shader)
        require(all(evidence_matches(evidence,p["kind"],p["set"],p["register"],p["byte_offset"])
                    for p in physical),"physical shader evidence mismatch")
    return "compact_table_corroborated" if compact else "recorded_map_consistent"

def expected_masks(physical):
    require(isinstance(physical,list),"missing mask source")
    masks=[0,0,0]
    for p in physical:
        k,offset=p["kind"],p["byte_offset"]
        require(type(k) is int and 0<=k<3 and type(offset) is int and
                0<=offset<1024 and offset%32==0,"mask source range")
        bit=1<<(offset//32)
        require(not any(m&bit for m in masks),"overlapping physical masks")
        masks[k]|=bit
    return masks

def gpu_plan_replay(host,host_sha,device,package_raw,manifest_raw,wire,rows,out,*,attach_manifest=True,strict_profile=False):
    """Actual captured PSO create + query + destroy only; no dispatch or fabricated resources."""
    host=host.resolve(strict=True)
    require(host.is_file() and host.stat().st_size<=128*MAX_BLOB,"invalid native host")
    with host.open("rb") as f:
        require(hashlib.file_digest(f,"sha256").hexdigest()==host_sha,"native host hash mismatch")
    require(re.fullmatch(r"[0-9a-f]{4}:[0-9a-f]{4}",device) is not None,"device identity")
    by_key={(row["root_sha256"],row["shader_sha256"]):row for row in rows}
    by_mask={}
    for (key,mask,op),body in wire.items():
        if key in by_key and by_key[key]["status"]=="exact_identity_and_module_validated" and by_key[key]["manifest_status"]=="identity_consistent":
            by_mask.setdefault(mask,[]).append((key,op,body))
    results=[];sessions=[]
    with tempfile.TemporaryDirectory(prefix="private-compute-replay-",dir=out) as name:
        work=Path(name);package=work/"original.whcso";bindings=work/"bindings.json"
        package.write_bytes(package_raw);bindings.write_bytes(manifest_raw)
        env={k:v for k,v in os.environ.items() if not k.startswith(("WORMHOLE_","WH_TEST_","WH_SYNTHETIC_"))}
        env.update(WORMHOLE_REQUIRE_DEVICE_ID=device,WORMHOLE_NATIVE_RETAIL_COMPUTE=str(package))
        if attach_manifest:env["WORMHOLE_NATIVE_RETAIL_BINDINGS"]=str(bindings)
        for mask,records in sorted(by_mask.items()):
            ready=work/f"host-{mask}.ready";log=out/f"native-mask-{mask}.log"
            session=dict(mask=mask,requests=len(records),host_exit=None,adapter_verified=False)
            sessions.append(session)
            with log.open("xb") as stream:
                proc=subprocess.Popen([str(host),str(ready),str(work)],env=env,stdout=stream,stderr=subprocess.STDOUT)
                try:
                    deadline=time.monotonic()+60
                    while not ready.is_file() or not ready.read_text().strip():
                        require(proc.poll() is None and time.monotonic()<deadline,"host readiness failed")
                        time.sleep(.025)
                    port,token=ready.read_text().split()
                    with socket.create_connection(("127.0.0.1",int(port)),timeout=60) as sock:
                        sock.sendall(b"WHR2"+bytes.fromhex(token))
                        require(reply(sock)==(0,b""),"host handshake")
                        code,data=call(sock,1,struct.pack("<I",mask))
                        session["open_status"]=code
                        require(code==0 and not data,"native session rejected")
                        for key,op,body in records:
                            row=by_key[key]
                            result=dict(index=row["index"],mask=mask,opcode=op,creation_status=None,
                                        plan_status=None,mask_match=None)
                            results.append(result)
                            code,handle=call(sock,op,body);result["creation_status"]=code
                            if code!=0:
                                if code in (-3,-4):raise RuntimeError("native session failed during creation")
                                continue
                            require(len(handle)==8,"invalid pipeline handle")
                            code,data=call(sock,87,handle);result["plan_status"]=code
                            if code==0:
                                require(len(data)==12,"invalid typed mask response")
                                masks=list(struct.unpack("<3I",data))
                                require(any(masks) and not (masks[0]&masks[1] or (masks[0]|masks[1])&masks[2]),
                                        "invalid native descriptor masks")
                                result["masks"]=masks
                                if "expected_masks" in row:result["mask_match"]=masks==row["expected_masks"]
                            if strict_profile and attach_manifest:
                                profile_code,profile_data=call(sock,115,handle)
                                result["profile_status"]=profile_code
                                if profile_code==0:
                                    require(len(profile_data)==20,"invalid native dispatch profile extent")
                                    profile=list(struct.unpack("<5I",profile_data))
                                    result["dispatch_profile"]=profile
                                    result["profile_match"]=profile==row.get("expected_dispatch_profile") and code==0 and profile[:3]==masks
                            require(call(sock,37,handle)==(0,b""),"pipeline cleanup failed")
                        require(call(sock,2)==(0,b""),"native session close failed")
                    proc.wait(timeout=60)
                except (RuntimeError,ValueError,OSError,subprocess.TimeoutExpired) as exc:
                    session["error"]=translator_error_signature(str(exc))
                finally:
                    if proc.poll() is None:proc.kill();proc.wait()
                    session["host_exit"]=proc.returncode
            with log.open("rb") as f:raw=f.read(4*MAX_BLOB+1)
            require(len(raw)<=4*MAX_BLOB,"native replay log budget")
            log_text=raw.decode("utf-8",errors="replace")
            ids=re.findall(r"selected_identity vendor=([0-9a-f]{4}) device=([0-9a-f]{4}) type=(\S+)",log_text)
            session["adapter_verified"]=bool(ids) and all(f"{v}:{d}"==device and t!="CPU" for v,d,t in ids)
            session["validation_error"]="Vulkan validation ERROR" in log_text
            session["library_load_errors"]=dict(Counter(translator_error_signature(x) for x in
                re.findall(r"(?m)^V07 RETAIL_COMPUTE_PACKAGE_ERROR (.*)$",log_text)))
            session["native_plan_status"]=dict(Counter(re.findall(r"(?m)^V07 RETAIL_COMPUTE_PLAN_(READY|ABSENT|REJECT) index=",log_text)))
            session["native_compact_table_corroborated"]=len(re.findall(r"(?m)^V07 RETAIL_COMPUTE_COMPACT_TABLE_CORROBORATED resources=",log_text))
    verified_masks={s["mask"] for s in sessions if s["adapter_verified"] and s["host_exit"]==0 and not s["validation_error"] and "error" not in s}
    confirmed=[r for r in results if r["mask"] in verified_masks]
    return dict(host_sha256=host_sha,device=device,eligible_requests=sum(map(len,by_mask.values())),
                creation_verified=sum(r["creation_status"]==0 for r in confirmed),
                typed_plan_available=sum(r["plan_status"]==0 for r in confirmed),
                exact_mask_matches=sum(r["mask_match"] is True for r in confirmed),
                mask_mismatches=sum(r["mask_match"] is False for r in confirmed),
                dispatch_profile_matches=sum(r.get("profile_match") is True for r in confirmed),
                dispatch_profile_mismatches=sum(r.get("profile_match") is False for r in confirmed),
                creation_rejections=dict(Counter(str(r["creation_status"]) for r in confirmed if r["creation_status"] not in (0,None))),
                manifest_attached=attach_manifest,
                plan_rejections=dict(Counter(str(r["plan_status"]) for r in confirmed if r["plan_status"] not in (0,None))),
                sessions=sessions,results=results,dispatch_verified=False)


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
    p.add_argument("--host",type=Path,help="optional exact previously qualified physical native host")
    p.add_argument("--expect-host-sha")
    p.add_argument("--device",default="10de:28e1")
    p.add_argument("--require-all-plans",action="store_true",help="require exact independently predicted RPC 115 profiles for every captured compute request")
    p.add_argument("--creation-baseline",action="store_true",help="also replay exact captured creation without optional binding manifest")
    a=p.parse_args()
    os.umask(0o077)
    raw=private_read(a.package,MAX_PACKAGE)
    require(digest(raw)==a.expect_package_sha,"previous qualified package identity mismatch")
    entries=parse_package(raw)
    manifest_raw=private_read(a.bindings,MAX_BLOB)
    manifest=json.loads(manifest_raw)
    require(isinstance(manifest,list) and len(manifest)==len(entries),"binding manifest inventory")
    requests,operations,wire=actual_requests(a.capture)
    require((a.host is None)==(a.expect_host_sha is None),"host and expected hash must be paired")
    require(not a.require_all_plans or a.host is not None,"strict profile qualification requires a host")
    metadata=metadata_by_shader(json.loads(private_read(a.corpus_receipt,64*MAX_BLOB)))
    out=a.out.resolve();out.mkdir(mode=0o700,exist_ok=False)
    rows=[];status=Counter();maps=Counter();matched=set();manifest_status=Counter();reasons=Counter()
    root_coordinate_mismatches=Counter();root_layouts={}
    for i,entry in enumerate(entries):
        key,root,shader,module,bindings=entry
        if key not in requests:continue
        require(requests[key]==(root,shader),"exact capture/library bytes differ")
        matched.add(key)
        row=dict(index=i,root_sha256=key[0],shader_sha256=key[1],module_sha256=digest(module))
        # A physical-map rejection must not suppress independent SPIR-V
        # validation or be mislabeled as a shader compiler failure.
        try:
            check_manifest_identity(i,entry,manifest[i])
            row["manifest_status"]="identity_consistent"
        except (RuntimeError,ValueError,TypeError,KeyError,struct.error) as e:
            row["manifest_status"]="identity_rejected"
            row["manifest_reason"]=str(e)[:200] if isinstance(e,RuntimeError) else type(e).__name__
        manifest_status[row["manifest_status"]]+=1
        if row["manifest_status"]=="identity_consistent":
            physical=manifest[i].get("physical_resources")
            if isinstance(physical,list):
                info=root_inventory(root)
                root_layouts[key[0]]=info
                for p in physical:
                    if not isinstance(p,dict):continue
                    kind,space,register=(p.get(n) for n in ("kind","set","register"))
                    if not all(type(v) is int for v in (kind,space,register)):continue
                    matching=[v for v in info["ranges"] if v["parameter"]==0 and v["kind"]==kind and v["space"]==space and v["register"]<=register and (v["unbounded"] or register-v["register"]<v["count"])]
                    if len(matching)!=1:
                        root_coordinate_mismatches[(key[0],kind,space,register,len(matching))]+=1
            try:
                row["physical_map"]=check_physical_map(entry,manifest[i])
                if row["physical_map"] in ("recorded_map_consistent","compact_table_corroborated"):
                    row["expected_masks"]=expected_masks(manifest[i]["physical_resources"])
                    row["expected_dispatch_profile"]=row["expected_masks"]+[0,0]
                elif row["physical_map"]=="inline_constant_corroborated":
                    row["expected_dispatch_profile"]=derive_inline_profile(entry)
                    row["expected_masks"]=row["expected_dispatch_profile"][:3]
            except (RuntimeError,ValueError,TypeError,KeyError,struct.error,zlib.error) as e:
                row["physical_map"]="rejected"
                row["physical_reason"]=str(e)[:200] if isinstance(e,RuntimeError) else type(e).__name__
                reasons["physical: "+row["physical_reason"]]+=1
        else:
            row["physical_map"]="identity_unresolved"
            reasons["manifest: "+row["manifest_reason"]]+=1
        maps[row["physical_map"]]+=1
        try:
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
            reasons["module: "+row["reason"]]+=1
        status[row["status"]]+=1;rows.append(row)
    report=dict(scope="original_capture_existing_compute_library_reconciliation",
                package_sha256=digest(raw),package_entries=len(entries),captured_unique_requests=len(requests),
                capture_operations=dict(operations),exact_identity_matches=len(matched),
                unmatched_capture_requests=len(requests)-len(matched),
                module_status=dict(status),manifest_status=dict(manifest_status),physical_map_status=dict(maps),
                rejection_reasons=dict(reasons),
                physical_root_coordinate_mismatches=[dict(root_sha256=root,kind=k,space=s,register=r,matches=n,occurrences=count)
                    for (root,k,s,r,n),count in sorted(root_coordinate_mismatches.items())],
                physical_root_layouts=root_layouts,
                previous_compiler_reasons=compiler_reasons(a.compiler_errors),
                runtime_admitted=False,semantic_equivalence_verified=False,
                compute_dispatch_verified=False,gameplay_verified=False,entries=rows)
    if a.host is not None:
        # Keep the qualified package/manifest intact. Creation/plan queries
        # use the real captured bytes and native runtime; never submit work.
        if a.creation_baseline:
            baseline=out/"creation-baseline";baseline.mkdir(mode=0o700)
            report["creation_only_replay"]=gpu_plan_replay(a.host,a.expect_host_sha,a.device,raw,manifest_raw,wire,rows,baseline,attach_manifest=False)
        report["physical_plan_replay"]=gpu_plan_replay(a.host,a.expect_host_sha,a.device,raw,manifest_raw,wire,rows,out,strict_profile=a.require_all_plans)
    (out/"receipt.json").write_text(json.dumps(report,indent=2)+"\n")
    summary={k:v for k,v in report.items() if k!="entries"}
    for field in ("physical_plan_replay","creation_only_replay"):
        if field in summary:summary[field]={k:v for k,v in summary[field].items() if k!="results"}
    print(json.dumps(summary,indent=2))
    if a.require_all_plans:
        replay=report["physical_plan_replay"]
        if not (len(wire)>0 and replay["typed_plan_available"]==replay["exact_mask_matches"]==
                replay["dispatch_profile_matches"]==len(wire) and replay["dispatch_profile_mismatches"]==0):
            return 1
    return 0 if len(matched)==len(requests) and status["exact_identity_and_module_validated"]==len(requests) and manifest_status["identity_consistent"]==len(requests) and not maps["rejected"] and not maps["identity_unresolved"] and (a.host is None or report["physical_plan_replay"]["creation_verified"]==report["physical_plan_replay"]["eligible_requests"]==len(wire)) else 1

def self_test():
    # Parser boundary checks, not synthetic GPU or shader qualification.
    raw=b"WHCSO1\0\0"+struct.pack("<I4I",1,1,1,1,1)+b"rsm"+struct.pack("<3I",1,2048,2)
    entries=parse_package(raw)
    require(len(entries)==1 and entries[0][0]==(digest(b"r"),digest(b"s")),"library identity regression")
    for bad in (raw[:-1],raw+b"x",raw[:8]+struct.pack("<I",65)+raw[12:],raw[:-4]+struct.pack("<I",3)):
        try:parse_package(bad)
        except RuntimeError:continue
        raise RuntimeError("invalid library parser input admitted")
    require(expected_masks([dict(kind=0,byte_offset=0),dict(kind=1,byte_offset=32),
                            dict(kind=2,byte_offset=96)])==[1,2,8],"typed mask namespace regression")
    for physical in ([dict(kind=0,byte_offset=1)],[dict(kind=0,byte_offset=32),dict(kind=2,byte_offset=32)]):
        try:expected_masks(physical)
        except RuntimeError:continue
        raise RuntimeError("invalid physical mask admitted")
    print("V07 COMPUTE_LIBRARY_RECONCILIATION_PARSER PASS")
    print("V07 COMPUTE_PLAN_MASK_CONTRACT PASS")
    evidence=([(3,0,1,10,4)],[(0x300,0,10,0,0x408)],[(3,1,10,10)])
    require(evidence_matches(evidence,0,1,10,0),"three-way physical descriptor")
    require(not evidence_matches(evidence,0,1,10,32),"wrong physical slot")
    require(not evidence_matches(evidence,0,0,10,0),"wrong register space")
    require(not evidence_matches((evidence[0]*2,evidence[1],evidence[2]),0,1,10,0),"ambiguous user-data record")
    print("V07 PHYSICAL_COMPUTE_EVIDENCE_CONTRACT PASS")
    inline=([(0,0,1,37,0x105)],[(2,0,37,0,0x10504)],[(2,0,37,37)])
    require(inline_constant_matches(inline,0,37),"inline metadata contract")
    require(not inline_constant_matches(inline,1,37),"wrong inline space")
    require(not inline_constant_matches((inline[0]*2,inline[1],inline[2]),0,37),"duplicate inline metadata")
    words=[0x07230203,0x00010500,0,100,0]
    def op(code,*args):words.extend([((len(args)+1)<<16)|code,*args])
    op(21,1,32,0);op(30,4,1);op(71,4,2);op(72,4,0,35,0)
    op(32,5,2,4);op(59,5,6,2);op(71,6,34,0);op(71,6,33,2085)
    module=struct.pack("<"+"I"*len(words),*words)
    require(singleton_uniform_block(module,0,2085),"scalar inline block")
    require(not singleton_uniform_block(module,1,2085),"wrong uniform coordinate")
    op(72,4,0,24)
    require(not singleton_uniform_block(struct.pack("<"+"I"*len(words),*words),0,2085),"unsupported member decoration")
    print("V07 INLINE_DISPATCH_PROFILE_CONTRACT PASS")

if __name__=="__main__":
    if sys.argv[1:]==["--self-test"]:self_test()
    else:raise SystemExit(main())
