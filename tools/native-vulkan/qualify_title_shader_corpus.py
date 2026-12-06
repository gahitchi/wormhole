#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Inspect and optionally translate original local title shader bytes.

The decoder and translator are pinned. No generated shader, guessed root
mapping, fallback instruction, or package admission is produced by this tool.
"""
import argparse
from collections import Counter
import hashlib
import json
import mmap
import os
import stat
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile

from replay_title_pipelines import load, shader_parts, describe_container, word, require
from qualify_leonida_compiler import PIN, TREE, TRANSLATOR, export
from build_xdat_helper import PIN as XPIN, TREE as XTREE, DXBC as XDXBC

MAX_BLOB = 1024*1024
MAX_CORPUS = 256*1024*1024
ROLE_STAGE = {"vs":1,"ps":0,"cs":5}
def digest(data):
    return hashlib.sha256(data).hexdigest()

def bounded(path,limit):
    with path.open("rb") as f:
        data=f.read(limit+1)
    require(0<len(data)<=limit,"input size exceeded")
    return data

def split(data,count):
    require(len(data)>=4*count,"truncated package directory")
    lengths=struct.unpack_from("<"+"I"*count,data)
    require(all(0<n<=MAX_BLOB for n in lengths) and 4*count+sum(lengths)==len(data),
            "package extent mismatch")
    at=4*count
    out=[]
    for n in lengths:
        out.append(data[at:at+n]);at+=n
    return out

def package_shaders(path):
    raw=bounded(path,6*MAX_BLOB+32)
    if raw.startswith(b"WHPSO1\0\0"):
        parts=split(raw[8:],5)
    elif raw.startswith(b"WHPSO2\0\0"):
        parts=split(raw[8:],6)
    elif raw.startswith(b"WHCPSO1\0"):
        parts=split(raw[8:],3)
        return [("cs",parts[1])]
    else:
        raise RuntimeError("unsupported exact local shader package")
    return list(zip(("vs","ps"),parts[1:3]))

def scan_exact_title_inputs(paths,expected):
    # Read-only search of explicitly selected PE files. No whole-file copies,
    # no discovery by approximate length, and no acceptance by magic alone.
    require(expected,"direct title scan needs expected original SHA-256 identities")
    remaining=set(expected);found=[]
    require(0<len(paths)<=128,"title file count budget")
    total=0;scanned=0;candidates=0
    for path in paths:
        if not remaining:break
        meta=path.lstat()
        require(stat.S_ISREG(meta.st_mode),"title scan needs regular files")
        total+=meta.st_size
        require(0<meta.st_size and total<=8*1024**3,"title scan size budget")
        with path.open("rb") as file:
            require(file.read(2)==b"MZ","title scan accepts PE files only")
            with mmap.mmap(file.fileno(),0,access=mmap.ACCESS_READ) as data:
                at=0
                while remaining:
                    offset=data.find(b"DXBC",at)
                    if offset<0:break
                    at=offset+4
                    if offset+32>len(data):continue
                    version,n,count=struct.unpack_from("<3I",data,offset+20)
                    if version!=1 or not 1<=count<=4096 or not 32+4*count<=n<=MAX_BLOB or offset+n>len(data):
                        continue
                    candidates+=1
                    require(candidates<=100000,"title container candidate budget")
                    blob=data[offset:offset+n]
                    sha=digest(blob)
                    if sha not in remaining:continue
                    parts=chunks(blob)
                    dxil=parts.get(b"DXIL",b"")
                    require(len(dxil)>=28 and dxil[8:12]==b"DXIL","matched original lacks identified DXIL stage")
                    stage=word(dxil,0)>>16
                    roles=[role for role,value in ROLE_STAGE.items() if value==stage]
                    require(len(roles)==1,"matched original shader stage unsupported")
                    found.append((roles[0],blob))
                    remaining.remove(sha)
        scanned+=1
    return found,dict(files_scanned=scanned,candidates=candidates,matched=len(found),
                      remaining_sha256=sorted(remaining))

def chunks(blob):
    describe_container(blob)  # validates entire DXBC directory
    require(blob.startswith(b"DXBC"),"not a DXBC container")
    out={}
    for i in range(word(blob,28)):
        at=word(blob,32+4*i)
        tag=blob[at:at+4]
        require(tag not in out,"duplicate DXBC part")
        out[tag]=blob[at+8:at+8+word(blob,at+4)]
    return out

def fspx(blob):
    require(len(blob)>=16 and blob[:4]==b"FSPX" and word(blob,4)==1 and word(blob,12)==len(blob),
            "invalid FSPX envelope")
    count=word(blob,8)
    floor=16+count*16
    require(0<count<=4096 and floor<=len(blob),"FSPX directory")
    ranges=[];code=config=None
    for i in range(count):
        kind,start,n,_=struct.unpack_from("<4I",blob,16+16*i)
        require(start+n<=len(blob),"FSPX section bounds")
        if n:
            require(start>=floor,"FSPX overlaps directory")
            ranges.append((start,start+n))
        if kind==6:
            require(code is None and n and n%4==0,"FSPX executable section")
            code=blob[start:start+n]
        elif kind==0:
            require(config is None and n>=28,"FSPX configuration")
            config=struct.unpack_from("<7I",blob,start)
    ranges.sort()
    require(all(a[1]<=b[0] for a,b in zip(ranges,ranges[1:])) and code is not None,
            "overlapping or absent FSPX code")
    return code,config

def explicit_wave(parts):
    psv=parts.get(b"PSV0")
    if psv is None or len(psv)<28:
        return None
    size=word(psv,0)
    if size<24 or size+4>len(psv):
        return None
    lo,hi=word(psv,20),word(psv,24)
    return lo if lo==hi and lo in (32,64) else None

def helper_identity(helper,receipt_path):
    require(helper is not None and receipt_path is not None,"XDAT needs the pinned local helper and receipt")
    receipt=json.loads(bounded(receipt_path,1024*1024))
    require((receipt.get("pin"),receipt.get("tree"),receipt.get("dxbc_tree"))==(XPIN,XTREE,XDXBC),
            "XDAT helper source mismatch")
    require(digest(bounded(helper,64*1024*1024))==receipt.get("binary_sha256"),"XDAT helper binary mismatch")
    return receipt["binary_sha256"]

def variants(role,blob,temp,args):
    if blob.startswith(b"FSPX"):
        require(role=="cs","bare FSPX graphics stage is not independently identified")
        code,cfg=fspx(blob)
        require(cfg is not None,"bare compute FSPX lacks launch state")
        return [(code,32 if cfg[4]&(1<<20) else 64,dict(container="FSPX",variant=0))]
    p=chunks(blob)
    w=explicit_wave(p)
    dxil=p.get(b"DXIL",b"")
    if len(dxil)>=28 and dxil[8:12]==b"DXIL":
        require(word(dxil,0)>>16==ROLE_STAGE[role],"shader stage mismatch")
    if len(dxil)>=28 and dxil[24:28]==b"XDAT":
        binary_hash=helper_identity(args.xdat_helper,args.xdat_receipt)
        src=temp/"input.dxbc";src.write_bytes(blob)
        target=temp/"decoded"
        command=[str(args.xdat_helper),str(src),str(target)]
        if args.diagnose_metadata:command.append("--diagnose-metadata")
        proc=subprocess.run(command,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=60)
        if proc.returncode:
            # Keep the actual helper error rather than collapsing all structural
            # and metadata failures into one generic container rejection.
            error=proc.stderr.decode("utf-8",errors="replace").strip().splitlines()
            detail=error[-1][:512] if error else "no diagnostic emitted"
            raise RuntimeError(f"XDAT helper exit={proc.returncode}: {detail}")
        manifest=json.loads(bounded(target/"manifest.json",1024*1024))
        require(manifest.get("stage")==ROLE_STAGE[role] and 0<len(manifest.get("variants",[]))<=128,
                "XDAT stage or variant mismatch")
        out=[]
        for i,v in enumerate(manifest["variants"]):
            require(v.get("index")==i,"XDAT variant index mismatch")
            code=bounded(target/f"{i}.isa.bin",MAX_BLOB)
            require(len(code)==v["isa_bytes"] and len(code)%4==0,"XDAT exact ISA extent")
            out.append((code,w,dict(container="XDAT",variant=i,layout=v["layout"],slot=v["slot"],
                                    isa_bytes=v["isa_bytes"],data_bytes=v["data_bytes"],
                                    helper_sha256=binary_hash,diagnostic_only=manifest.get("diagnostic_only",False),
                                    metadata_issues=manifest.get("metadata_issues",[]),psv_threads=manifest.get("psv_threads"),
                                    fssm_threads=v.get("threads"),preamble=v.get("preamble"),lds_bytes=v.get("lds_bytes"),
                                    shifted_dimensions=v.get("shifted_dimensions"),shifted_matches_psv=v.get("shifted_matches_psv",False),
                                    thread_source=v.get("thread_source"),legacy_dimensions=v.get("legacy_dimensions"))))
        return out
    native=[p[tag] for tag in (b"FSPX",b"ACCC") if tag in p and p[tag].startswith(b"FSPX")]
    require(len(native)==1,"no unique supported native code section")
    code,cfg=fspx(native[0])
    if role=="cs" and cfg is not None:
        cw=32 if cfg[4]&(1<<20) else 64
        require(w is None or w==cw,"conflicting compute wave metadata")
        w=cw
    return [(code,w,dict(container="FSPX",variant=0))]

PROBE = r"""import json,pathlib,re,sys,subprocess,shutil
sys.path.insert(0,sys.argv[1])
import rdna2_decode
raw=pathlib.Path(sys.argv[2]).read_bytes()
listing,invalid=rdna2_decode.disasm_bytes(raw,mcpu=sys.argv[3],wave32=sys.argv[4]=="32")
matches=list(re.finditer(r"encoding:\s*\[([^]]+)\]",listing))
segments=[bytes(int(x.strip(),16) for x in m.group(1).split(",")) for m in matches]
mnemonics=[]
for m in matches:
    line=listing[listing.rfind("\n",0,m.start())+1:m.start()]
    names=re.findall(r"\b(?:s_|v_|buffer_|tbuffer_|flat_|global_|scratch_|image_|ds_|exp\b)[a-z0-9_]*",line)
    mnemonics.append(names[-1] if names else "unknown")
actual=b"".join(segments)

def literal_source(word):
    # RDNA2 scalar and compact vector ALU source encodings.
    # A source selector of 255 is an appended 32-bit literal, not an opcode.
    if word&0xff800000==0xbe800000: return "SOP1" if word&255==255 else None
    if word&0xff800000==0xbf000000: return "SOPC" if 255 in (word&255,(word>>8)&255) else None
    if word&0xff800000==0xbf800000: return None
    if word&0xc0000000==0x80000000 and word&0xf0000000!=0xb0000000:
        return "SOP2" if 255 in (word&255,(word>>8)&255) else None
    if word&0x80000000==0:
        return "VOP1" if word&0xfe000000==0x7e000000 and word&511==255 else (
            "VOPC" if word&0xfe000000==0x7c000000 and word&511==255 else (
            "VOP2" if word&0xfc000000!=0x7c000000 and word&511==255 else None))
    return None

def independent_extension(span,mnemonic,wave):
    # Do not accept a guessed operand or mutate the shader. Require a second
    # decoder to consume the entire candidate instruction with exact encoding.
    llvm=shutil.which("llvm-mc")
    if not llvm:return "unavailable"
    try:
        p=subprocess.run([llvm,"--disassemble","--show-encoding","--triple=amdgcn-amd-amdhsa",
                          "--mcpu=gfx1030","--mattr=+wavefrontsize"+wave],
                         input=" ".join(f"0x{x:02x}" for x in span)+"\n",text=True,
                         stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=5)
    except (OSError,subprocess.TimeoutExpired):return "tool_error"
    if p.returncode or p.stderr.strip():return "rejected"
    enc=re.findall(r"encoding:\s*\[([^]]+)\]",p.stdout)
    if len(enc)!=1:return "not_single_instruction"
    try: recovered=bytes(int(x.strip(),16) for x in enc[0].split(","))
    except ValueError:return "encoding_unavailable"
    if recovered!=span:return "byte_mismatch"
    pattern=r"\b"+re.escape(mnemonic)+r"\b"
    if mnemonic=="unknown" or not re.search(pattern,p.stdout):return "mnemonic_mismatch"
    return "exact_single_instruction"

def placements(raw,segments):
    if not segments or any(not s or len(s)%4 for s in segments):
        return "unavailable",[]
    first=[];at=0
    for s in segments:
        pos=raw.find(s,at)
        while pos>=0 and pos%4:
            pos=raw.find(s,pos+1)
        if pos<0:return "encoding_not_subsequence",[]
        first.append(pos);at=pos+len(s)
    last=[];end=len(raw)
    for s in reversed(segments):
        pos=raw.rfind(s,0,end)
        while pos>=0 and pos%4:
            pos=raw.rfind(s,0,pos+len(s)-1)
        if pos<0:return "encoding_not_subsequence",[]
        last.append(pos);end=pos
    if first!=last[::-1]:return "ambiguous_alignment",[]
    return "unique_alignment",first

def llvm_records(code,wave):
    # Independent decoder; only a complete original byte sequence is
    # accepted. Never repair the input or reinterpret unknown bytes as NOPs.
    llvm=shutil.which("llvm-mc")
    if not llvm:return "unavailable",[]
    try:
        p=subprocess.run([llvm,"--disassemble","--show-encoding","--triple=amdgcn-amd-amdhsa",
                          "--mcpu=gfx1030","--mattr=+wavefrontsize"+wave],
                         input=" ".join(f"0x{x:02x}" for x in code)+"\n",text=True,
                         stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=10)
    except (OSError,subprocess.TimeoutExpired):return "tool_error",[]
    if p.returncode or p.stderr.strip():return "decoder_rejected",[]
    rows=[];at=0
    for line in p.stdout.splitlines():
        if not line.strip() or line.strip()==".text":continue
        m=re.search(r"encoding:\s*\[([^]]+)\]",line)
        if not m:return "non_instruction_output",[]
        tokens=[x.strip() for x in m.group(1).split(",")]
        if len(tokens) not in (4,8,12,16) or any(not re.fullmatch(r"0x[0-9a-fA-F]{2}",x) for x in tokens):
            return "invalid_encoding",[]
        binary=bytes(int(x,16) for x in tokens)
        mnemonic=re.search(r"\b(?:s_|v_|buffer_|tbuffer_|flat_|global_|scratch_|image_|ds_|exp\b)[a-z0-9_]*",line[:m.start()])
        if not mnemonic or code[at:at+len(binary)]!=binary:return "encoding_mismatch",[]
        rows.append((at,binary,mnemonic.group(),line.strip()))
        at+=len(binary)
    if at!=len(code) or not rows:return "incomplete_extent",[]
    return "exact",rows

def canonical(name):
    return re.sub(r"_(?:e32|e64)$","",name)

def independent_full(raw,segments,mnemonics,wave):
    status,rows=llvm_records(raw,wave)
    if status!="exact":return dict(status=status),None
    # Preserve the accepted original instruction identities. A known
    # segment may be the prefix of a longer, independently decoded
    # instruction; it must not start inside another instruction.
    aligned,positions=placements(raw,segments)
    if aligned!="unique_alignment":return dict(status=aligned),None
    by_offset={row[0]:row for row in rows}
    for pos,segment,mnemonic in zip(positions,segments,mnemonics):
        row=by_offset.get(pos)
        if row is None or not row[1].startswith(segment) or canonical(row[2])!=canonical(mnemonic):
            return dict(status="pinned_instruction_conflict"),None
    return dict(status="exact_agreement",instructions=len(rows),
                encoded_bytes=len(raw)), "\n".join(row[3] for row in rows)+"\n"

def gap_inventory(raw,segments):
    status,first=placements(raw,segments)
    if status!="unique_alignment":return dict(status=status,gaps=[])
    gaps=[];at=0
    for i,(pos,s) in enumerate(zip(first+[len(raw)],segments+[b""])):
        if pos>at:
            words=[int.from_bytes(raw[i:i+4],"little") for i in range(at,pos,4)]
            # Report only encoding class prefixes, not full shader bytes.
            entry=dict(offset=at,bytes=pos-at,header_classes=[f"{w>>20:03x}" for w in words],
                       previous=mnemonics[i-1] if i else "entry",
                       following=mnemonics[i] if i<len(mnemonics) else "end",
                       classification="unresolved")
            if i:
                prior=segments[i-1]
                entry["previous_bytes"]=len(prior)
                entry["previous_word_class"]=f"{int.from_bytes(prior[:4],'little')>>20:03x}"
                if len(prior)==8 and mnemonics[i-1]=="v_nop_e64":
                    w=int.from_bytes(prior[4:],"little")
                    entry["nop_source_selectors"]=[(w>>(9*j))&511 for j in range(3)]
                    entry["nop_literal_selector_present"]=255 in entry["nop_source_selectors"]
                # Ask an independent decoder about the entire adjacent span.
                # No presumed VOP3 extension length is selected.
                if sys.argv[6]=="1" and pos-at<=12 and len(prior)+pos-at<=16:
                    status,rows=llvm_records(raw[first[i-1]:pos],sys.argv[4])
                    entry["independent_gap_span"]=status
                    if status=="exact":
                        entry["independent_gap_instruction_count"]=len(rows)
                        entry["independent_gap_mnemonics"]=[row[2] for row in rows]
            if i and len(segments[i-1])==4:
                prior=int.from_bytes(segments[i-1],"little")
                if pos-at==4:
                    family=literal_source(prior)
                    if family:
                        entry["classification"]="literal_selector_"+family
                        entry["independent_extension"]=independent_extension(raw[first[i-1]:pos],mnemonics[i-1],sys.argv[4])
                if prior>>16==0xbf82 and mnemonics[i-1]=="s_branch":
                    delta=prior&65535
                    if delta>=32768:delta-=65536
                    target=first[i-1]+4+4*delta
                    entry["branch_target"]=target
                    if pos<=target<len(raw) and target in first:
                        entry["classification"]="direct_branch_skips_gap"
            gaps.append(entry)
        at=pos+len(s)
    return dict(status="unique_alignment",gaps=gaps)

def nop_literal_prefix(raw):
    # GFX10 VOP3 V_NOP (VOP1 opcode 0 + 0x180). The console's
    # instruction fetch consumes a literal when any source field is
    # 255, even though V_NOP has no semantic operand. Restrict recovery
    # to an entry prefix of exact no-op encodings, never arbitrary gaps.
    # Preserve the entire 96-bit instruction and original PC offsets.
    # This candidate remains offline until hardware semantics are proven.
    at=0;lines=[];literals=[];starts=[]
    def encoded(text):
        found=re.findall(r"encoding:\s*\[([^]]+)\]",text)
        return b"".join(bytes(int(x.strip(),16) for x in item.split(",")) for item in found)
    while at+8<=len(raw):
        header=int.from_bytes(raw[at:at+4],"little")
        if header&0xffff0000!=0xd5800000:break
        selectors=int.from_bytes(raw[at+4:at+8],"little")
        if 255 not in [(selectors>>(9*j))&511 for j in range(3)]:break
        if at+12>len(raw):return dict(status="truncated_literal"),None
        if len(literals)>=64:return dict(status="prefix_budget"),None
        base=raw[at:at+8]
        text,bad=rdna2_decode.disasm_bytes(base,mcpu=sys.argv[3],wave32=sys.argv[4]=="32",code_start=at)
        match=list(re.finditer(r"encoding:\s*\[([^]]+)\]",text))
        if bad or len(match)!=1 or encoded(text)!=base or not re.search(r"\bv_nop_e64\b",text):
            return dict(status="base_nop_not_verified"),None
        m=match[0]
        enc=",".join(f"0x{x:02x}" for x in raw[at:at+12])
        lines.append(text[:m.start(1)]+enc+text[m.end(1):])
        starts.append(at);literals.append(at+8);at+=12
    if not literals:return dict(status="no_literal_nop_prefix"),None
    if at==len(raw):return dict(status="missing_executable_suffix"),None
    suffix=raw[at:]
    text,bad=rdna2_decode.disasm_bytes(suffix,mcpu=sys.argv[3],wave32=sys.argv[4]=="32",code_start=at)
    if bad or not text.strip() or encoded(text)!=suffix:
        return dict(status="suffix_not_exact",prefix_literals=len(literals),prefix_bytes=at),None
    # Verify the original code is unchanged and that direct SOPP branches
    # cannot target any of the recovered literal/extension words.
    # The candidate is not a proof of indirect control-flow semantics.
    combined="".join(lines)+text
    if encoded(combined)!=raw:return dict(status="reconstruction_mismatch"),None
    boundary=set(starts);pc=at;branches=[]
    for item in re.findall(r"encoding:\s*\[([^]]+)\]",text):
        ins=bytes(int(x.strip(),16) for x in item.split(","))
        if len(ins) not in (4,8,12,16):return dict(status="invalid_suffix_extent"),None
        boundary.add(pc)
        w=int.from_bytes(ins[:4],"little");op=(w>>16)&0xffff
        if op==0xbf82 or 0xbf84<=op<=0xbf89:
            delta=w&65535
            if delta>=32768:delta-=65536
            branches.append(pc+4+4*delta)
        pc+=len(ins)
    if pc!=len(raw) or any(t not in boundary for t in branches):
        return dict(status="direct_branch_target_not_boundary",prefix_literals=len(literals)),None
    return dict(status="exact_prefix_recovery",prefix_literals=len(literals),prefix_bytes=at,
                encoded_bytes=len(raw),direct_branches_checked=len(branches),
                hardware_semantics_verified=False),combined

prefix=0
for a,b in zip(actual,raw):
    if a!=b:break
    prefix+=1
n=invalid if isinstance(invalid,int) else len(invalid)
exact=not invalid and bool(listing.strip()) and actual==raw
if exact:pathlib.Path(sys.argv[5]).write_text(listing)
independent=dict(status="not_requested")
if not exact and sys.argv[6]=="1":
    independent,recovered=independent_full(raw,segments,mnemonics,sys.argv[4])
    if recovered is not None:pathlib.Path(sys.argv[5]+".llvm").write_text(recovered)
nop_recovery=dict(status="not_requested")
if sys.argv[7]=="1":
    nop_recovery,recovered=nop_literal_prefix(raw)
    if recovered is not None:pathlib.Path(sys.argv[5]+".nop").write_text(recovered)
# Byte offsets/counts are evidence; no original instruction bytes are printed.
print(json.dumps(dict(exact=exact,invalid_count=n,encoded_bytes=len(actual),matching_prefix_bytes=prefix,
                      first_mismatch_offset=None if actual==raw else prefix,
                      instructions=len(matches),independent_decode=independent,nop_prefix_recovery=nop_recovery,
                      gap_inventory=gap_inventory(raw,segments) if not exact else
                      dict(status="complete",gaps=[]))))"""

def probe(upstream,code,mcpu,wave,work,*,independent=False,nop_prefix=False):
    src=work/"code.bin";src.write_bytes(code)
    listing=work/"exact.s"
    proc=subprocess.run([sys.executable,"-I","-B","-c",PROBE,str(upstream/"tools"),str(src),
                         mcpu,str(wave),str(listing),str(int(independent)),str(int(nop_prefix))],stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=120)
    if proc.returncode:
        # Do not expose instruction bytes or full tracebacks in receipts.
        stderr=proc.stderr.decode("utf-8",errors="replace")
        match=re.search(r"(?m)^(\w+(?:Error|Exception)):",stderr)
        undefined=re.search(r"name '([A-Za-z_][A-Za-z0-9_]*)' is not defined",stderr)
        return dict(exact=False,failure="decoder_process_rejected",decoder_exit=proc.returncode,
                    decoder_exception=match.group(1) if match else None,
                    undefined_name=undefined.group(1) if undefined else None),None
    report=json.loads(proc.stdout)
    if report.get("nop_prefix_recovery",{}).get("status")=="exact_prefix_recovery":
        recovered=listing.with_suffix(listing.suffix+".nop")
        require(recovered.is_file(),"literal prefix decoder omitted exact listing")
        report["listing_path_kind"]="literal_nop_prefix"
        if not report["exact"]:report["failure"]="invalid_instruction" if report["invalid_count"] else "encoding_coverage_mismatch"
        return report,recovered
    if nop_prefix and report.get("nop_prefix_recovery",{}).get("status") not in ("no_literal_nop_prefix","not_requested"):
        report["failure"]="literal_nop_prefix_unresolved"
        return report,None
    if report["exact"]:
        report["listing_path_kind"]="pinned"
        require(listing.is_file(),"decoder exact result omitted listing")
        return report,listing
    report["failure"]="invalid_instruction" if report["invalid_count"] else "encoding_coverage_mismatch"
    if report.get("independent_decode",{}).get("status")=="exact_agreement":
        recovered=listing.with_suffix(listing.suffix+".llvm")
        require(recovered.is_file(),"independent decoder omitted exact listing")
        report["listing_path_kind"]="independent_exact"
        return report,recovered
    return report,None

def module_execution_inventory(module,role,expected_threads=None):
    """Independently check the emitted entry point and compute dispatch size.
    spirv-val remains mandatory; this is not a GPU execution certificate."""
    require(20<=len(module)<=MAX_BLOB and len(module)%4==0,"SPIR-V extent")
    words=struct.unpack("<"+"I"*(len(module)//4),module)
    require(words[0]==0x07230203 and 0<words[3]<=1048576 and words[4]==0,"SPIR-V header")
    entries=[];sizes=[];size_id=False;capabilities=set();workgroup=set();builtins=set()
    bindings={};sets={}
    at=5
    while at<len(words):
        n,op=words[at]>>16,words[at]&65535
        require(0<n<=len(words)-at,"SPIR-V instruction extent")
        w=words[at:at+n]
        if op==15:
            require(n>=5 and w[3]==0x6e69616d and w[4]==0,"unsupported SPIR-V entry name")
            entries.append((w[1],w[2]))
        elif op==16 and n>=3 and w[2]==17:
            require(n==6,"invalid LocalSize")
            sizes.append((w[1],list(w[3:])))
        elif op==331 and n>=3 and w[2]==38:
            size_id=True
        elif op==17 and n==2:capabilities.add(w[1])
        elif op==59 and n>=4 and w[3]==4:workgroup.add(w[2])
        elif op==71 and n==4:
            if w[2]==11:builtins.add(w[3])
            if w[2]==33:
                require(w[1] not in bindings,"duplicate binding decoration");bindings[w[1]]=w[3]
            if w[2]==34:
                require(w[1] not in sets,"duplicate set decoration");sets[w[1]]=w[3]
        elif op in (73,74,75):
            raise RuntimeError("unresolved grouped decorations")
        at+=n
    model={"vs":0,"ps":4,"cs":5}[role]
    require(len(entries)==1 and entries[0][0]==model,"SPIR-V stage entry mismatch")
    local=None
    if role=="cs":
        require(not size_id and len(sizes)==1 and sizes[0][0]==entries[0][1],"unresolved compute LocalSize")
        local=sizes[0][1]
        require(all(0<x<=1024 for x in local) and local[0]*local[1]*local[2]<=1024,"invalid compute LocalSize")
    return dict(local_size=local,local_size_matches_original=(local==expected_threads if role=="cs" else None),
                workgroup_variables=len(workgroup),builtin_ids=sorted(builtins),capabilities=sorted(capabilities),
                decorated_bindings=sorted([sets[k],v] for k,v in bindings.items() if k in sets),
                incomplete_binding_decorations=len(set(sets)^set(bindings)))

def scalar_psv_coordinates(psv):
    """Known scalar PSV image/CBV/sampler profile; no array or buffer guesses."""
    require(isinstance(psv,bytes) and len(psv)>=52,"compute PSV extent")
    runtime=word(psv,0);at=4+runtime
    require(runtime>=48 and at+4<=len(psv) and psv[28]==5,"compute PSV runtime")
    count=word(psv,at)
    if count==0:return None
    require(1<=count<=128 and at+8<=len(psv),"compute PSV resource count")
    stride=word(psv,at+4)
    require(16<=stride<=64 and stride%4==0 and at+8+count*stride<=len(psv),
            "compute PSV resource extent")
    kinds={1:3,2:2,3:0,6:1};coords=[]
    for i in range(count):
        typ,space,lo,hi=struct.unpack_from("<4I",psv,at+8+i*stride)
        require(lo<=hi,"compute PSV resource range")
        if typ not in kinds or lo!=hi or space>1 or hi>=1024:return None
        coords.append([space,kinds[typ]*1024+lo])
    require(len({tuple(v) for v in coords})==len(coords),"duplicate PSV coordinate")
    return sorted(coords)

def scalar_coordinate_status(psv,inventory):
    expected=scalar_psv_coordinates(psv)
    if expected is None:return "outside_scalar_profile"
    if inventory["incomplete_binding_decorations"] or inventory["decorated_bindings"]!=expected:
        return "mismatch"
    return "exact"

def original_root_profile(root):
    # Mirror the already implemented Rust root layout contract, not a new
    # claim about the console's native register assignment. Only offline
    # candidate generation uses this result.
    if root.get("flags")!=0 or root.get("static_samplers")!=0:
        return dict(status="flags_or_static_samplers_unsupported")
    params=root.get("parameters",[])
    if not params or any(p.get("visibility")!=0 for p in params):
        return dict(status="compute_visibility_or_empty_root")
    p=params[0]
    if (root.get("version")==1 and len(params)==1 and p.get("kind")==4 and
        p.get("register")==0 and p.get("space")==0 and p.get("flags")==0):
        return dict(status="legacy_root_uav",user_sgprs=2,root_kinds=None)
    kinds="----";has_table=False
    for p in params:
        kind=p.get("kind")
        if kind==1:
            count=p.get("words",0)
            if type(count) is not int or not 1<=count<=31:
                return dict(status="invalid_root_constant_count")
            entry="c"*count
        elif kind in (2,3,4) and p.get("flags")==0:
            entry="lh"
        elif kind==0 and not has_table:
            ranges=[r for r in root.get("ranges",[]) if r.get("parameter")==p.get("parameter")]
            if (len(ranges)!=1 or ranges[0].get("kind")!=1 or ranges[0].get("count")!=1 or
                ranges[0].get("flags")!=0 or ranges[0].get("offset") not in (0,0xffffffff)):
                return dict(status="unsupported_descriptor_table")
            entry="t";has_table=True
        else:
            return dict(status="root_parameter_unsupported")
        kinds+=entry
        if len(kinds)>31:return dict(status="root_spill_unimplemented")
    return dict(status="inline_root_candidate",user_sgprs=len(kinds),root_kinds=kinds)

def translator_error_signature(error):
    # Keep useful diagnostic text without transmitting original instruction
    # encodings, paths or operands. Full compiler messages stay local.
    if isinstance(error,dict):
        error=error.get("message",error.get("error",error.get("type","structured_error")))
    if not isinstance(error,str):return "unspecified_error"
    error=error.strip()
    if not error:return "unspecified_error"
    line=error.splitlines()[-1][:1024]
    line=re.sub(r"0x[0-9a-fA-F]+","<hex>",line)
    line=re.sub(r"\b[0-9a-fA-F]{8,}\b","<hex>",line)
    line=re.sub(r"(?:[A-Za-z]:[\\/]|/)[^\s,;:]+","<path>",line)
    line=re.sub(r"\[[^\]]*\]","<list>",line)
    line=re.sub(r"\b(?:s|v)\d+\b","<reg>",line)
    line=re.sub(r"\b\d+\b","<n>",line)
    # Quoted values may contain an original assembly instruction.
    line=re.sub(r"'[^']*'|\"[^\"]*\"","<quoted>",line)
    return line[:256] or "unspecified_error"

def record_translation_error(work,error,stdout=b"",stderr=b""):
    # The per-attempt worktree is private and normally removed. Persist only
    # the normalized reason in the corpus receipt.
    if isinstance(error,str):detail=error
    else:detail=json.dumps(error,ensure_ascii=True)
    (work/"translator-failure.json").write_text(json.dumps(dict(error=detail[:16384],
        stdout_tail=stdout[-8192:].decode("utf-8",errors="replace"),
        stderr_tail=stderr[-8192:].decode("utf-8",errors="replace")),indent=2))
    return translator_error_signature(error)

def translate(upstream,role,blob,code,listing,wave,work,source_meta,root_profile=None):
    # The actual original DXBC and full byte-exact listing are used for every
    # stage. Do not construct a dummy compute DXBC or assume user-SGPR count.
    raw_listing=bounded(listing,8*MAX_BLOB)
    enc=re.findall(rb"encoding:\s*\[([^]]+)\]",raw_listing)
    require(bytes(int(x.strip(),16) for item in enc for x in item.split(b","))==code,
            "translation listing does not cover original ISA")
    config={"wave32":wave==32}
    expected_threads=None
    if role=="cs":
        expected_threads=source_meta.get("fssm_threads")
        if (source_meta.get("container")!="XDAT" or not isinstance(expected_threads,list) or
            len(expected_threads)!=3 or expected_threads!=source_meta.get("psv_threads") or
            any(type(x) is not int or not 0<x<=1024 for x in expected_threads) or
            expected_threads[0]*expected_threads[1]*expected_threads[2]>1024):
            return dict(translated=False,failure="compute_original_dispatch_metadata_unresolved")
        config["threads"]=expected_threads
        # Use only an independently parsed, engine-supported original root
        # layout for this optional offline ABI candidate. The count is still
        # not proven against the original FSSM hardware register state.
        if root_profile is not None:
            require(root_profile.get("status") in ("legacy_root_uav","inline_root_candidate"),
                    "unresolved root ABI")
            config["rsrc2"]=root_profile["user_sgprs"]<<1
    src=work/"inputs";src.mkdir();dis=src/"disasm";dis.mkdir();meta=src/"fspx";meta.mkdir()
    name=role+"_actual"
    (dis/(name+".s")).write_bytes(raw_listing)
    (src/(name+".dxbc")).write_bytes(blob)
    (meta/(name+".json")).write_text(json.dumps(config))
    out=work/"modules"
    proc=subprocess.run([sys.executable,"-I",str(upstream/"tools/rdna2spirv.py"),str(dis),
                         "--out",str(out),"--wave64-emulate","--wave64-graphics","error",
                         "--assembler","python","--pc-tail-ubo"],
                         stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=180)
    if proc.returncode or not (out/"index.json").is_file():
        detail=proc.stderr.decode("utf-8",errors="replace").strip().splitlines()
        reason=record_translation_error(work,detail[-1] if detail else "missing compiler index",
                                        proc.stdout,proc.stderr)
        return dict(translated=False,failure="translator_process_rejected",translator_exit=proc.returncode,
                    translator_reason=reason)
    index=json.loads(bounded(out/"index.json",4*MAX_BLOB))
    m=index.get(name,{})
    mod=out/(name+".spv")
    if m.get("error") or not mod.is_file():
        reason=record_translation_error(work,m.get("error") or "missing shader module",proc.stdout,proc.stderr)
        return dict(translated=False,failure="translator_instruction_or_abi_rejected",translator_reason=reason)
    module=bounded(mod,MAX_BLOB)
    if m.get("src_sha256")!=digest(raw_listing) or m.get("stage")!=role or m.get("wave64")!=(wave==64):
        return dict(translated=False,failure="translator_identity_or_stage_mismatch")
    val=subprocess.run(["spirv-val","--target-env","vulkan1.3",str(mod)],stdout=subprocess.PIPE,
                       stderr=subprocess.PIPE,timeout=30)
    report=dict(translated=True,spirv_valid=val.returncode==0,module_sha256=digest(module),
                module_bytes=len(module),listing_sha256=digest(raw_listing),
                push_constant_bytes=m.get("push_constant_bytes"),pc_tail=m.get("pc_tail"),
                bindings=m.get("bindings"),features=m.get("features"),
                compiler_local_size=m.get("local_size"),compiler_user_sgprs=m.get("user_sgprs"),
                compiler_user_sgpr_reads=m.get("user_sgpr_reads"),compiler_uses_code_base=m.get("uses_code_base"),
                compiler_vertex_inputs=m.get("vertex_inputs",[]),compiler_vertex_input_signature=m.get("vertex_input_signature",[]),
                wave_explicit=source_meta.get("wave_explicit",False),
                user_sgpr_metadata_verified=False,lds_metadata_verified=False,
                root_profile_candidate=root_profile,
                original_lds_bytes=source_meta.get("lds_bytes"),
                runtime_admitted=False,semantic_equivalence_verified=False)
    if val.returncode:
        report["failure"]="spirv_validation_rejected"
        return report
    try:
        inventory=module_execution_inventory(module,role,expected_threads)
    except (ValueError,RuntimeError,struct.error):
        report["failure"]="module_execution_inventory_rejected"
        return report
    report["execution_inventory"]=inventory
    if role=="cs" and (inventory["local_size_matches_original"] is not True or m.get("local_size")!=expected_threads):
        report["failure"]="compute_local_size_mismatch"
        return report
    if role=="cs" and source_meta.get("container")=="XDAT":
        try:
            status=scalar_coordinate_status(chunks(blob)[b"PSV0"],inventory)
        except (RuntimeError,ValueError,TypeError,KeyError,struct.error):
            report["failure"]="compute_original_resource_metadata_invalid"
            return report
        report["scalar_resource_coordinates"]=status
        if status=="mismatch":
            report["failure"]="compute_original_resource_coordinate_mismatch"
            return report
    if root_profile is not None:
        if m.get("user_sgprs")!=root_profile["user_sgprs"]:
            report["failure"]="compute_root_user_sgpr_mismatch"
            return report
        if root_profile.get("root_kinds") is not None:
            # Reuse the same root-read gate as the current runtime compiler.
            # The root kinds are modeled, not proof of original guest ABI.
            from compile_runtime_compute import validate_root_reads
            try:validate_root_reads(m,root_profile["root_kinds"],raw_listing,code)
            except (RuntimeError,ValueError,TypeError,KeyError) as exc:
                report["failure"]="compute_root_reflection_rejected"
                report["translator_reason"]=translator_error_signature(str(exc))
                return report
    report["candidate_validated"]=True
    return report


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source",type=Path,required=True,help="local Leonida checkout containing pinned compiler")
    p.add_argument("--xdat-helper",type=Path)
    p.add_argument("--xdat-receipt",type=Path)
    p.add_argument("--capture",type=Path,action="append",default=[])
    p.add_argument("--guest-capture",type=Path,action="append",default=[],help="private guest-side raster captures before native RPC admission")
    p.add_argument("--package",type=Path,action="append",default=[])
    p.add_argument("--shader",action="append",default=[],help="vs=PATH, ps=PATH or cs=PATH to original title container")
    p.add_argument("--expect-sha",action="append",default=[],help="require a particular original container SHA-256 in corpus")
    p.add_argument("--scan-file",type=Path,action="append",default=[],help="scan an actual local game PE file for expected exact shader hashes")
    p.add_argument("--scan-pe-dir",type=Path,action="append",default=[],help="scan top-level EXE/DLL files in an explicitly selected local game directory")
    p.add_argument("--mcpu",action="append",choices=("gfx1010","gfx1013","gfx1030"))
    p.add_argument("--translate",action="store_true",help="also try exact decoded graphics variants; never admit to runtime")
    p.add_argument("--translate-compute",action="store_true",help="compile original compute stages using corroborated workgroup dimensions; no runtime admission")
    p.add_argument("--root-profile-translation",action="store_true",help="use an existing engine ABI candidate derived from exact original compute root associations")
    p.add_argument("--retain-compiler-errors",action="store_true",help="keep bounded full compiler diagnostics privately; never print them")
    p.add_argument("--retain-candidates",action="store_true",help="retain validated SPIR-V candidates only in the private output directory; no runtime packages")
    p.add_argument("--independent-llvm",action="store_true",help="attempt strict independent decoding of incomplete streams and adjacent spans; never replace source bytes")
    p.add_argument("--nop-literal-prefix",action="store_true",help="recover exact 96-bit literal-bearing VOP3 NOP entry prefixes for offline qualification")
    p.add_argument("--diagnose-metadata",action="store_true",help="use diagnostic helper to extract structurally verified code despite unresolved compute launch metadata")
    p.add_argument("--summary-only",action="store_true",help="print aggregate original-data evidence; detailed local receipt remains private")
    p.add_argument("--limit",type=int,default=128)
    p.add_argument("--out",type=Path,required=True)
    a=p.parse_args()
    require(1<=a.limit<=4096,"invalid corpus limit")
    require(not(a.diagnose_metadata and (a.translate or a.translate_compute)),"diagnostic metadata extraction is not a translation admission path")
    require(not a.retain_candidates or a.translate or a.translate_compute,"candidate retention requires translation")
    require(not a.root_profile_translation or a.translate_compute,"root profile requires compute translation")
    require(not a.retain_compiler_errors or a.translate or a.translate_compute,"compiler error retention requires translation")
    require(a.capture or a.guest_capture or a.package or a.shader or a.scan_file or a.scan_pe_dir,"no original local shader inputs")
    require(all(re.fullmatch(r"[a-f0-9]{64}",h) for h in a.expect_sha),"invalid expected SHA-256")
    a.source=a.source.resolve(strict=True)
    if a.xdat_helper is not None:a.xdat_helper=a.xdat_helper.resolve(strict=True)
    if a.xdat_receipt is not None:a.xdat_receipt=a.xdat_receipt.resolve(strict=True)
    os.umask(0o077)
    corpus={}
    roots={};associations={}
    used=0
    def add(role,blob):
        nonlocal used
        if role=="root":return
        require(role in ROLE_STAGE and 0<len(blob)<=MAX_BLOB,"invalid original shader role or size")
        key=(role,digest(blob))
        if key not in corpus:
            used+=len(blob)
            require(used<=MAX_CORPUS and len(corpus)<4096,"corpus budget")
            corpus[key]=blob
    for path in a.shader:
        role,source=path.split("=",1)
        add(role,bounded(Path(source),MAX_BLOB))
    for path in a.package:
        for role,blob in package_shaders(path):add(role,blob)
    for capture in a.capture:
        require(capture.is_dir() and not capture.stat().st_mode&0o077,"capture must be private")
        records=sorted(capture.glob("*.whpc"))
        require(0<len(records)<=4096 and sum(f.lstat().st_size for f in records)<=MAX_CORPUS,"capture budget")
        for record in records:
            _,_,op,body=load(record)
            parts=shader_parts(op,body)
            if op in (35,71):
                root=parts[0][1];root_sha=digest(root);cs_sha=digest(parts[1][1])
                if root_sha not in roots:
                    from replay_title_pipelines import root_inventory
                    try:
                        info=root_inventory(root)
                        roots[root_sha]=dict(inventory=info,profile=original_root_profile(info))
                    except (RuntimeError,ValueError,struct.error):
                        roots[root_sha]=dict(profile=dict(status="root_parse_rejected"))
                associations.setdefault(cs_sha,set()).add(root_sha)
            for role,blob in parts:add(role,blob)
    guest_census=Counter()
    for capture in a.guest_capture:
        require(capture.is_dir() and not capture.is_symlink() and not capture.stat().st_mode&0o077,
                "guest capture directory must be private")
        records=sorted(capture.glob("pso-*-*"))
        require(0<len(records)<=512,"guest capture directory budget")
        for record in records:
            require(record.is_dir() and not record.is_symlink(),"invalid guest record")
            names=("root.dxbc","vs.dxbc","ps.dxbc","state.json")
            if not all((record/name).is_file() and not (record/name).is_symlink() for name in names):
                guest_census["incomplete"]+=1
                continue
            root,vs,ps=(bounded(record/name,MAX_BLOB) for name in names[:3])
            try:
                from replay_title_pipelines import root_inventory
                meta=root_inventory(root)
                guest_census["root_flags_"+hex(meta["flags"])]+=1
                guest_census["unbounded_ranges"]+=sum(r["unbounded"] for r in meta["ranges"])
            except (ValueError,RuntimeError,struct.error):
                guest_census["root_parse_rejected"]+=1
            state=json.loads(bounded(record/"state.json",4096))
            guest_census["complete"]+=1
            guest_census["phase_"+str(state.get("phase","graphics_constructor"))]+=1
            add("vs",vs);add("ps",ps)
    scan_summary=None
    if a.scan_file or a.scan_pe_dir:
        require(a.expect_sha,"direct PE scan requires --expect-sha identities from the title")
        expected=set(a.expect_sha)-{k[1] for k in corpus}
        if expected:
            paths=list(a.scan_file)
            for directory in a.scan_pe_dir:
                require(directory.is_dir(),"invalid title PE directory")
                paths.extend(p for p in sorted(directory.iterdir()) if p.suffix.lower() in (".exe",".dll") and p.is_file() and not p.is_symlink())
            paths=list(dict.fromkeys(p.resolve(strict=True) for p in paths))
            matched,scan_summary=scan_exact_title_inputs(paths,expected)
            for role,blob in matched:add(role,blob)
    require(corpus,"no original shader blobs")
    require(all(re.fullmatch(r"[a-f0-9]{64}",h) and h in {k[1] for k in corpus} for h in a.expect_sha),
            "expected original shader identity absent")
    out=a.out.resolve();out.mkdir(mode=0o700,exist_ok=False)
    rows=[];families=Counter();retained=0;candidate_files=[]
    translator_reasons=Counter();root_profile_counts=Counter();error_bytes=0
    if a.retain_compiler_errors:(out/"compiler-errors").mkdir(mode=0o700)
    if a.retain_candidates:(out/"candidates").mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(prefix="wh-title-corpus-",dir=out) as name:
        work=Path(name);upstream=work/"upstream"
        export(a.source,upstream)
        for i,((role,sha),blob) in enumerate(sorted(corpus.items())[:a.limit]):
            row=dict(role=role,container_sha256=sha,container_bytes=len(blob),attempts=[])
            root_profile=None
            if role=="cs":
                root_ids=sorted(associations.get(sha,set()))
                row["original_root_identities"]=root_ids
                profiles=[roots[k]["profile"] for k in root_ids]
                if profiles and all(p==profiles[0] for p in profiles) and profiles[0]["status"] in ("legacy_root_uav","inline_root_candidate"):
                    root_profile=profiles[0]
                    root_profile_counts[root_profile["status"]]+=1
                else:
                    root_profile_counts["no_association" if not profiles else "unresolved_or_incompatible"]+=1
                row["root_profile_candidate"]=root_profile
            target=work/str(i);target.mkdir()
            try:
                extracted=variants(role,blob,target,a)
                for code,w,meta in extracted:
                    for mcpu in a.mcpu or ["gfx1030"]:
                        for wave in (w,) if w is not None else (32,64):
                            d=target/f"{meta['variant']}-{mcpu}-{wave}";d.mkdir()
                            attempt=dict(**meta,isa_sha256=digest(code),wave=wave,wave_explicit=w is not None,mcpu=mcpu)
                            try:
                                result,listing=probe(upstream,code,mcpu,wave,d,independent=a.independent_llvm,nop_prefix=a.nop_literal_prefix)
                                attempt.update(result)
                                if listing and ((a.translate and role in ("vs","ps")) or (a.translate_compute and role=="cs")):
                                    try:
                                        selected_profile=root_profile if a.root_profile_translation and role=="cs" else None
                                        translation=translate(upstream,role,blob,code,listing,wave,d,attempt,selected_profile)
                                        translation["root_profile_requested"]=bool(a.root_profile_translation and role=="cs")
                                        if "translator_reason" in translation:
                                            translator_reasons[translation["translator_reason"]]+=1
                                        if a.retain_compiler_errors and (d/"translator-failure.json").is_file():
                                            data=bounded(d/"translator-failure.json",128*1024)
                                            require(error_bytes+len(data)<=16*MAX_BLOB,"private compiler diagnostic budget")
                                            name=f"{role}-{sha}-{meta['variant']}-{mcpu}-w{wave}.json"
                                            with (out/"compiler-errors"/name).open("xb") as f:f.write(data)
                                            error_bytes+=len(data)
                                            translation["private_error"]="compiler-errors/"+name
                                        attempt["translation"]=translation
                                        translation["decoder_path"]=result.get("listing_path_kind","unknown")
                                        if a.retain_candidates and translation.get("candidate_validated"):
                                            data=bounded(d/"modules"/(role+"_actual.spv"),MAX_BLOB)
                                            require(digest(data)==translation["module_sha256"],"candidate module identity changed")
                                            require(retained+len(data)<=64*MAX_BLOB,"private candidate budget")
                                            name=f"{role}-{sha}-{meta['variant']}-{mcpu}-w{wave}.candidate.spv"
                                            path=out/"candidates"/name
                                            with path.open("xb") as f:f.write(data)
                                            retained+=len(data)
                                            translation["private_candidate"]="candidates/"+name
                                            candidate_files.append(dict(path=translation["private_candidate"],role=role,
                                                container_sha256=sha,isa_sha256=digest(code),wave=wave,
                                                module_sha256=digest(data),local_size=translation["execution_inventory"]["local_size"],
                                                runtime_admitted=False))
                                    except (OSError,ValueError,RuntimeError,subprocess.TimeoutExpired) as exc:
                                        attempt["translation"]=dict(translated=False,failure="translator_error",error_type=type(exc).__name__)
                            except (OSError,ValueError,RuntimeError,subprocess.TimeoutExpired) as exc:
                                attempt.update(exact=False,failure="decoder_error",error_type=type(exc).__name__)
                            if attempt.get("failure"):families[attempt["failure"]]+=1
                            if attempt.get("translation",{}).get("failure"):families[attempt["translation"]["failure"]]+=1
                            row["attempts"].append(attempt)
            except (OSError,ValueError,RuntimeError,subprocess.TimeoutExpired) as exc:
                row["failure"]="container_decode_rejected";row["error"]=str(exc);families[row["failure"]]+=1
                if row["error"].startswith("XDAT helper exit="):
                    families["helper: "+row["error"][:512]]+=1
            rows.append(row)
            if not a.summary_only:print(json.dumps(row,separators=(",",":")),flush=True)
            # Do not keep multiple proprietary ISA/listing/module copies.
            import shutil
            shutil.rmtree(target)
    attempts=[a for row in rows for a in row["attempts"]]
    # Do not count the same original program twice merely because both
    # speculative wave sizes produced identical observations.
    gaps=Counter();alignments=Counter();metadata=Counter();dimensions=Counter();contexts=Counter();classes=Counter();independent=Counter();shifted_matches=Counter()
    independent_status=Counter();gap_spans=Counter();nop_selectors=Counter();gap_offsets=Counter();prefix_status=Counter()
    for row in rows:
        observed=set();profiles=set();independent_observed=set();prefix_observed=set()
        for attempt in row["attempts"]:
            inv=attempt.get("gap_inventory",{})
            prefix_key=(attempt.get("isa_sha256"),attempt.get("nop_prefix_recovery",{}).get("status","not_requested"))
            if prefix_key not in prefix_observed:
                prefix_observed.add(prefix_key);prefix_status[prefix_key[1]]+=1
            independent_key=(attempt.get("isa_sha256"),attempt.get("independent_decode",{}).get("status","not_requested"))
            if independent_key not in independent_observed:
                independent_observed.add(independent_key);independent_status[independent_key[1]]+=1
            key=json.dumps([attempt.get("isa_sha256"),inv],sort_keys=True)
            if key not in observed:
                observed.add(key)
                alignments[inv.get("status","unavailable")]+=1
                for gap in inv.get("gaps",[]):
                    for header in gap["header_classes"]:gaps[header]+=1
                    contexts[gap.get("previous","unknown")+" -> "+gap.get("following","unknown")]+=1
                    classes[gap.get("classification","unresolved")]+=1
                    if "independent_extension" in gap:independent[gap["independent_extension"]]+=1
                    if "independent_gap_span" in gap:gap_spans[gap["independent_gap_span"]]+=1
                    if "nop_literal_selector_present" in gap:nop_selectors[str(gap["nop_literal_selector_present"])]+=1
                    gap_offsets[str(gap["offset"])]+=1
            if row["role"]=="cs":
                profile=json.dumps(dict(preamble=attempt.get("preamble"),psv_threads=attempt.get("psv_threads"),
                    fssm_threads=attempt.get("fssm_threads"),lds_bytes=attempt.get("lds_bytes"),
                    shifted_dimensions=attempt.get("shifted_dimensions"),shifted_matches_psv=attempt.get("shifted_matches_psv",False),
                    thread_source=attempt.get("thread_source"),legacy_dimensions=attempt.get("legacy_dimensions")),sort_keys=True)
                if profile not in profiles:
                    profiles.add(profile);metadata[profile]+=1
                    dimensions[str(attempt.get("psv_threads"))]+=1
                    shifted_matches[str(attempt.get("shifted_matches_psv",False))]+=1
    census=dict(unique_exact_shaders=sum(any(a.get("exact") for a in r["attempts"]) for r in rows),
                role_exact_counts=dict(Counter(r["role"] for r in rows if any(a.get("exact") for a in r["attempts"]))),
                instruction_gap_alignment=dict(alignments),missing_word_header_classes=dict(gaps),
                compute_metadata_profiles=[dict(**json.loads(k),programs=v) for k,v in sorted(metadata.items())],
                compute_psv_dimensions=dict(dimensions),gap_neighbor_mnemonics=dict(contexts),
                gap_classifications=dict(classes),independent_literal_checks=dict(independent),
                shifted_dimension_matches=dict(shifted_matches),independent_decoder_status=dict(independent_status),
                independently_recovered_shaders=sum(not any(a.get("exact") for a in r["attempts"]) and any(a.get("independent_decode",{}).get("status")=="exact_agreement" for a in r["attempts"]) for r in rows),
                independent_gap_spans=dict(gap_spans),nop_literal_selectors=dict(nop_selectors),gap_offsets=dict(gap_offsets),
                literal_prefix_status=dict(prefix_status),
                literal_prefix_exact_shaders=sum(any(a.get("nop_prefix_recovery",{}).get("status")=="exact_prefix_recovery" for a in r["attempts"]) for r in rows),
                original_byte_coverage_shaders=sum(any(a.get("listing_path_kind") in ("pinned","independent_exact","literal_nop_prefix") for a in r["attempts"]) for r in rows),
                validated_stage_counts=dict(Counter(r["role"] for r in rows if any(a.get("translation",{}).get("candidate_validated") for a in r["attempts"]))),
                validated_original_stage_shaders=sum(any(a.get("translation",{}).get("candidate_validated") for a in r["attempts"]) for r in rows),
                compute_exact_local_size_attempts=sum(a.get("translation",{}).get("execution_inventory",{}).get("local_size_matches_original") is True for a in attempts),
                private_candidate_modules=len(candidate_files),private_candidate_bytes=retained,
                compute_original_roots=len(roots),compute_root_profile_counts=dict(root_profile_counts),
                translator_rejection_reasons=dict(translator_reasons),
                private_compiler_error_bytes=error_bytes)
    report=dict(corpus_census=census,scope="original_local_shader_corpus_analysis",compiler_pin=PIN,compiler_tree=TREE,
                translator_blob=TRANSLATOR,source_provenance="local_inputs_not_independently_authenticated_as_retail",
                unique_shaders=len(corpus),processed=len(rows),unprocessed=len(corpus)-len(rows),
                diagnostic_only=a.diagnose_metadata,
                exact_decode_attempts=sum(a.get("exact",False) for a in attempts),
                validated_translation_attempts=sum(a.get("translation",{}).get("spirv_valid",False) for a in attempts),
                direct_title_scan=scan_summary,guest_capture_census=dict(guest_census),failure_families=dict(families),runtime_admitted=False,gpu_execution_verified=False,
                gameplay_verified=False,original_compute_root_profiles=roots,shaders=rows)
    if a.retain_candidates:(out/"candidates"/"manifest.json").write_text(json.dumps(dict(scope="unadmitted_original_shader_candidates",compiler_pin=PIN,compiler_tree=TREE,translator_blob=TRANSLATOR,runtime_admitted=False,modules=candidate_files),indent=2)+"\n")
    (out/"receipt.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if k!="shaders"},indent=2))
    def qualified(row):
        selected=(a.translate and row["role"] in ("vs","ps")) or (a.translate_compute and row["role"]=="cs")
        return not row.get("failure") and any(at.get("listing_path_kind") in ("pinned","independent_exact","literal_nop_prefix") and (not selected or at.get("translation",{}).get("candidate_validated")) for at in row["attempts"])
    return 0 if not a.diagnose_metadata and len(rows)==len(corpus) and all(qualified(r) for r in rows) else 1

def self_test_probe():
    # Process/receipt plumbing only, not a shader decoder or rendering test.
    # Exercise both JSON paths so errors in the embedded Python subprocess
    # cannot be hidden behind a passing py_compile of the outer file.
    with tempfile.TemporaryDirectory() as name:
        t=Path(name);up=t/"upstream";tools=up/"tools";tools.mkdir(parents=True)
        stub=tools/"rdna2_decode.py"
        stub.write_text("def disasm_bytes(raw, **kw):\n"
                        "    return ('s_nop 0 ; encoding: [0x00,0x00,0x80,0xbf]\\n', int(len(raw)!=4))\n")
        d=t/"exact";d.mkdir()
        report,listing=probe(up,bytes.fromhex("000080bf"),"gfx1013",32,d)
        require(report.get("exact") and report.get("instructions")==1 and listing is not None,"exact probe plumbing")
        d=t/"gap";d.mkdir()
        report,listing=probe(up,bytes.fromhex("000080bf12345678"),"gfx1013",32,d)
        require(report.get("failure")=="invalid_instruction" and report.get("gap_inventory",{}).get("status")=="unique_alignment"
                and report["gap_inventory"]["gaps"][0]["offset"]==4 and listing is None,"gap probe plumbing")
        stub.write_text("def disasm_bytes(raw, **kw):\n    return missing_name\n")
        d=t/"error";d.mkdir()
        report,listing=probe(up,bytes.fromhex("000080bf"),"gfx1013",32,d)
        require(report.get("decoder_exception")=="NameError" and report.get("undefined_name")=="missing_name"
                and listing is None,"subprocess error plumbing")
        # Isolated plumbing regression: verify the prefix path retains every
        # byte, even if a literal would itself resemble a valid opcode.
        stub.write_text("def disasm_bytes(raw, **kw):\n"
                        "    text='v_nop_e64' if len(raw)==8 else 's_nop 0'\n"
                        "    return text+' ; encoding: ['+','.join('0x%02x'%x for x in raw)+']\\n',0\n")
        d=t/"literal";d.mkdir()
        raw=bytes.fromhex("000080d5ff00010212345678000080bf")
        report,listing=probe(up,raw,"gfx1013",32,d,nop_prefix=True)
        require(report.get("nop_prefix_recovery",{}).get("status")=="exact_prefix_recovery" and
                listing is not None and report.get("listing_path_kind")=="literal_nop_prefix","literal prefix plumbing")
        enc=re.findall(r"encoding:\s*\[([^]]+)\]",listing.read_text())
        require(bytes(int(x.strip(),16) for v in enc for x in v.split(","))==raw,"literal recovery changed bytes")
        d=t/"truncated";d.mkdir()
        report,listing=probe(up,raw[:8],"gfx1013",32,d,nop_prefix=True)
        require(report.get("nop_prefix_recovery",{}).get("status")=="truncated_literal" and listing is None,"truncated literal admitted")
    print("V07 CORPUS_PROBE_PLUMBING PASS exact=1 gap=1 error=1 literal=1 truncated=1")

if __name__=="__main__":
    if sys.argv[1:]==["--self-test"]:
        self_test_probe()
        psv=bytearray(52);struct.pack_into("<I",psv,0,48);psv[28]=5
        psv.extend(struct.pack("<10I",2,16,3,1,17,17,6,1,9,9))
        expected={"incomplete_binding_decorations":0,"decorated_bindings":[[1,17],[1,1033]]}
        require(scalar_coordinate_status(bytes(psv),expected)=="exact","PSV coordinate regression")
        require(scalar_coordinate_status(bytes(psv),dict(expected,decorated_bindings=[[1,18],[1,1033]]))=="mismatch","wrong register admitted")
        require(scalar_coordinate_status(bytes(psv),dict(expected,incomplete_binding_decorations=1))=="mismatch","incomplete coordinate admitted")
        struct.pack_into("<I",psv,60,4)
        require(scalar_coordinate_status(bytes(psv),expected)=="outside_scalar_profile","unknown resource inferred")
        print("V07 SCALAR_PSV_COORDINATE_GATE PASS")
        require(translator_error_signature("RuntimeError: missing rsrc2 at /tmp/x")=="RuntimeError: missing rsrc2 at <path>",
                "compiler reason normalization")
        require(original_root_profile(dict(flags=1,static_samplers=0))["status"]=="flags_or_static_samplers_unsupported",
                "unsupported root not rejected")
        print("V07 COMPILER_REASON_AND_ROOT_PROFILE PASS")
    else:
        raise SystemExit(main())
