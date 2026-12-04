#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Bounded read-only scan for local AMD64 PE data references to known code.

Find aligned and unaligned VA/RVA values in selected non-executable
sections; report candidate cell addresses only, never raw section data.
A matching value is not proof of a reference. Packed, relative, computed
or indirect references may be missed.
"""
import argparse
import mmap
import pathlib
import struct
from inspect_pe_xrefs import pe_layout

SECTIONS=(b".rdata",b".data")
MAX_HITS=256

def scan_values(data,sections,base,targets,limit):
    rows=[]
    for target in targets:
        if not base<=target<base+(1<<32):
            raise ValueError("target outside PE32+ RVA space")
        for kind,pattern in (("va64",struct.pack("<Q",target)),("rva32",struct.pack("<I",target-base))):
            for name in SECTIONS:
                if name not in sections:
                    continue
                va,raw,size=sections[name]
                end=raw+size
                pos=raw
                count=0
                cells=[]
                while pos<end:
                    at=data.find(pattern,pos,end)
                    if at<0:break
                    pos=at+1
                    # A zero high DWORD is common in actual RVA tables.
                    # Do not silently discard unaligned or overlapping hits.
                    count+=1
                    if len(cells)<limit:
                        cells.append((va+at-raw, (va+at-raw)%len(pattern)==0))
                    if count>=MAX_HITS:
                        break
                rows.append((target,kind,name.decode("ascii"),count,cells,count>=MAX_HITS))
    return rows

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("pe",type=pathlib.Path)
    p.add_argument("targets",nargs="+",type=lambda s:int(s,0))
    p.add_argument("--limit",type=int,default=8)
    a=p.parse_args()
    if not 1<=len(a.targets)<=8 or not 1<=a.limit<=12:
        p.error("bounded limits exceeded")
    with a.pe.open("rb") as f,mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ) as data:
        base,sections=pe_layout(data)
        text=sections[b".text"]
        if any(not text[0]<=target<text[0]+text[2] for target in a.targets):
            raise ValueError("target outside executable text")
        rows=scan_values(data,sections,base,a.targets,a.limit)
    for target,kind,name,count,cells,capped in rows:
        print(f"TARGET={target:#x} SECTION={name} ENCODING={kind} COUNT={count} CAPPED={int(capped)}")
        for cell,aligned in cells:
            print(f"CANDIDATE_CELL={cell:#x} ALIGNED={int(aligned)}")
    print("V07 PE DATA REFERENCE CANDIDATES COMPLETE")

if __name__=="__main__":
    main()
