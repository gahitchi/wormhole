#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent raw descriptor packet producer and focused native V02F test."""
import argparse
import os
import pathlib
import struct
import subprocess
import re

def fixture():
    h=bytearray(56)
    struct.pack_into("<QIIIII",h,0,131072,1,0,0,1,1)
    struct.pack_into("<QI",h,32,0,0xc0)
    b=bytearray(56)
    struct.pack_into("<I",b,0,1)
    struct.pack_into("<QQIHHIIIII",b,8,0,128,1,1,1,0,1,0,1,4)
    def event(op,obj,parent,offset,desc):
        return struct.pack("<IIIIIIQ",op,obj,1,parent,0,0,offset)+desc
    events=[event(1,1,0,0,h),event(2,2,1,0,b),event(2,3,1,65536,b),event(3,1,0,0,bytes(56))]
    cmds=[(15,2,16,32,0xfffffffc,0,0,0),(14,2,16,3,32,32,7,0),
          (12,3,0,128,0x80008500,0xbf810000,0,0),(20,2,0,128,0,0,0,0),(20,3,0,128,0,0,0,0)]
    return struct.pack("<IIII",0x57484252,1,len(events),len(cmds))+b"".join(events)+b"".join(struct.pack("<8I",*c) for c in cmds)

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--emit",type=pathlib.Path)
    p.add_argument("--binary",type=pathlib.Path)
    p.add_argument("--shader-dir",type=pathlib.Path)
    p.add_argument("--out",type=pathlib.Path)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    a=p.parse_args()
    data=fixture()
    if a.emit:
        a.emit.write_bytes(data);return
    if not all((a.binary,a.shader_dir,a.out)):p.error("binary, shader-dir and out required")
    a.out.mkdir(parents=True,exist_ok=False)
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode)
    env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    def run(name,payload):
        packet=a.out/(name+".bin");packet.write_bytes(payload)
        r=subprocess.run([str(a.binary.resolve()),"--heap-bridge",str(a.shader_dir.resolve()),str(packet.resolve())],
                         env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/(name+".log")).write_text(r.stdout);return r
    r=run("positive",data);print(r.stdout,end="")
    assert r.returncode==0
    assert "V02 HEAP BRIDGE PASS scope=reviewed_default_buffer_subset" in r.stdout
    assert "V02_ADDRESS dispatches=1 addressed_buffers=1" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=256 commands=3 logical_bytes=131072 physical_allocation_bytes=\d+ pipeline_builds=2 .*validation_errors=0$",r.stdout,re.M)
    # Mutate independent ABI fields; validation must precede device creation.
    cases=[("foreign_owner",16+88+8,2,"foreign or null device owner"),
           ("heap_type",16+32+8,2,"unsupported heap properties"),
           ("texture",16+88+32,3,"unsupported resource description"),
           ("overlap",16+2*88+24,0,"overlapping placed resources"),
           ("heap_oob",16+2*88+24,131072,"placement out of heap"),
           ("bad_state",16+88+16,4,"unsupported initial resource state"),
           ("heap_command",16+4*88+4,1,"command references non-resource"),
           ("missing_uav",16+2*88+32+48,0,"resource lacks unordered-access flag")]
    for name,offset,value,expected in cases:
        bad=bytearray(data);struct.pack_into("<I",bad,offset,value)
        result=run(name,bad)
        assert result.returncode!=0 and expected in result.stdout and "selected=" not in result.stdout and "FOUNDATION PASS" not in result.stdout,(name,result.stdout)
    print("V02 HEAP SUBSET PASS placed=2 backing=1 heap_release_retained=1 rejected=8")
if __name__=="__main__":
    main()
