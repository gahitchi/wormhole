#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Bounded local PE64 RIP-relative and direct-branch reference diagnostic.

Candidate scanner, not a general x86 decoder. Does not execute input or
extract sections. Objdump and PE unwind ranges provide boundary checks.
"""
import argparse
import bisect
import mmap
import re
import struct
import subprocess

# REX-prefixed or unprefixed MOV/LEA with RIP-relative ModRM; direct CALL/JMP.
# Lookahead preserves overlapping candidate encodings.
PATTERN = re.compile(rb"(?=([\x40-\x4f]?[\x89\x8b\x8d][\x05\x0d\x15\x1d\x25\x2d\x35\x3d]|[\xe8\xe9]))")
LINE = re.compile(r"^\s*([0-9a-fA-F]+):\s")

def pe_layout(data):
    if data[:2] != b"MZ":
        raise ValueError("not a PE file")
    pe = struct.unpack_from("<I", data, 0x3c)[0]
    if data[pe:pe+4] != b"PE\0\0":
        raise ValueError("invalid PE signature")
    machine, count = struct.unpack_from("<HH", data, pe+4)
    optional_bytes = struct.unpack_from("<H", data, pe+20)[0]
    opt = pe+24
    if machine != 0x8664 or struct.unpack_from("<H", data, opt)[0] != 0x20b:
        raise ValueError("requires AMD64 PE32+")
    base = struct.unpack_from("<Q", data, opt+24)[0]
    sections = {}
    for i in range(count):
        at = opt+optional_bytes+40*i
        name = data[at:at+8].rstrip(b"\0")
        virtual_size, rva, raw_size, raw = struct.unpack_from("<4I", data, at+8)
        size = min(virtual_size or raw_size, raw_size)
        if raw+size > len(data):
            raise ValueError("section beyond file")
        sections[name] = (base+rva, raw, size)
    return base, sections

def ranges(data, base, sections):
    if b".pdata" not in sections:
        return [], []
    _, raw, size = sections[b".pdata"]
    pairs = sorted(set((base+a,base+b) for a,b,_ in
                      struct.iter_unpack("<III", data[raw:raw+size//12*12])
                      if 0<a<b))
    return [p[0] for p in pairs], pairs

def candidates(data, text, targets):
    va, raw, size = text
    hits = {target:{} for target in targets}
    for match in PATTERN.finditer(data, raw, raw+size):
        pos = match.start()
        prefix = match[1]
        end = pos+len(prefix)+4
        if end>raw+size:
            continue
        target = va+end-raw+struct.unpack_from("<i",data,end-4)[0]
        if target in hits:
            op = prefix[-2] if len(prefix)>=2 else prefix[0]
            priority = 0 if op==0x89 else 1 if op in (0x8d,0xe8,0xe9) else 2
            addr = va+pos-raw
            # A REX-prefixed match and its unprefixed suffix can name the
            # same target; prefer the earlier candidate at the boundary.
            hits[target][addr] = priority
    return hits

def excerpt(path, addr, starts, pairs, before, after):
    i = bisect.bisect_right(starts,addr)-1
    known = i>=0 and pairs[i][0]<=addr<pairs[i][1]
    if known and addr-pairs[i][0]<=65536:
        lo = pairs[i][0]
        hi = min(pairs[i][1],addr+160)
        mode = "unwind-range start"
    else:
        lo = addr
        hi = addr+160
        mode = "candidate boundary only"
    output = subprocess.check_output(
        ["objdump","-d","-M","intel",f"--start-address={lo}",f"--stop-address={hi}",path],
        text=True,errors="replace",timeout=30)
    lines = output.splitlines()
    for n,line in enumerate(lines):
        match = LINE.match(line)
        if match and int(match[1],16)==addr:
            print(f"--- {addr:#x} ({mode}, start={lo:#x}) ---")
            print("\n".join(lines[max(0,n-before):n+after+1]))
            return True
    return False

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pe")
    parser.add_argument("targets",nargs="+",type=lambda s:int(s,0))
    parser.add_argument("--limit",type=int,default=6)
    parser.add_argument("--before",type=int,default=16)
    parser.add_argument("--after",type=int,default=14)
    args = parser.parse_args()
    if not 1<=args.limit<=20 or not 0<=args.before<=40 or not 1<=args.after<=40 or len(args.targets)>16:
        parser.error("bounded diagnostic limits exceeded")
    with open(args.pe,"rb") as file, mmap.mmap(file.fileno(),0,access=mmap.ACCESS_READ) as data:
        base, sections = pe_layout(data)
        starts, pairs = ranges(data,base,sections)
        hits = candidates(data,sections[b".text"],args.targets)
    for target, found in hits.items():
        print(f"\n=== TARGET {target:#x}: {len(found)} candidate references ===",flush=True)
        emitted=0
        # Prefer stores, then address materialization/direct branches.
        for addr,_ in sorted(found.items(),key=lambda x:(x[1],x[0]))[:args.limit*4]:
            if excerpt(args.pe,addr,starts,pairs,args.before,args.after):
                emitted+=1
                if emitted==args.limit:
                    break
        print(f"=== {emitted} excerpts; candidates not exhaustive ===",flush=True)

if __name__=="__main__":
    main()
