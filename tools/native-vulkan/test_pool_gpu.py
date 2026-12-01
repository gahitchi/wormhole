#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""V02 focused physical allocator test, using independent wire packets."""
import argparse
import pathlib
import re
import struct
import subprocess

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--require-shared",action="store_true",help="Require at least one suballocated block on this driver")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    # Different sizes, a nonzero alias offset, an evicted backing, and an
    # untouched zero-filled guard. Copy crosses two distinct physical buffers.
    records=[
        (1,1,68,0,0,0,0,0),(1,2,260,0,0,0,0,0),(1,3,516,0,0,0,0,0),
        (1,4,128,0,0,0,0,0),(3,4,0,0,0,0,0,0),(2,5,3,256,128,0,0,0),
        (1,6,12,0,0,0,0,0),
        (10,1,0,68,0xdeadbeef,0,0,0),(10,2,0,260,0x12345678,0,0,0),
        (10,5,0,128,0xa5a5a5a5,0,0,0),(11,1,4,5,4,32,0,0),
        (20,1,0,68,0,0,0,0),(20,2,0,260,0,0,0,0),
        (20,3,0,516,0,0,0,0),(20,6,0,12,0,0,0,0),
    ]
    wire=a.out/"pool.wh"
    wire.write_bytes(struct.pack("<III",0x57484f4c,1,len(records))+
                     b"".join(struct.pack("<8I",*r) for r in records))
    result=subprocess.run([str(a.binary.resolve()),"--foundation",str(a.shader_dir.resolve()),str(wire.resolve())],
                          stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
    (a.out/"pool.log").write_text(result.stdout)
    print(result.stdout,end="")
    assert result.returncode==0
    m=re.findall(r"^V02_POOL buffers=(\d+) blocks=(\d+) buffer_allocation_bytes=(\d+) dedicated_blocks=(\d+)$",result.stdout,re.M)
    assert len(m)==1,m
    buffers,blocks,total,dedicated=map(int,m[0])
    assert buffers==4 and 1<=blocks<=buffers and total>=856 and 0<=dedicated<=blocks
    # If drivers prefer dedicated allocations this is a truthful supported fallback.
    # Require actual sharing on the controlled software driver (or explicit hardware check).
    if a.require_shared:
        assert blocks<buffers,"no shared buffer block exercised"
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=856 commands=4 logical_bytes=856 physical_allocation_bytes=\d+ pipeline_builds=0 .*validation_errors=0$",result.stdout,re.M)
    print(f"V02 POOL PASS buffers={buffers} allocations={blocks} dedicated={dedicated} bytes={total}")
if __name__=="__main__":
    main()
