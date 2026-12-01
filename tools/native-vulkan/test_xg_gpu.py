#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""XG address runs through real recorded Vulkan transfer and image replay."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import struct
import subprocess
from test_command_gpu import words, pack, COMMON, DST, SRC

def fixture():
    e=[];labels={}
    def add(name,*v):
        labels[name]=len(e);e.append(words(*v))
    for id,n in [(1,8192),(2,4096),(3,512),(4,140),(5,8),(6,24),(7,192)]:
        add(f"buffer{id}",1,id,n)
    add("rgba",41,1,7,5,1,2,0,261)
    add("bc",41,2,7,5,2,1,2,261)
    add("bgra",41,3,3,2,1,1,1,256)
    add("allocator",3,1);add("list",4,1,1);add("fence",8,1)
    for id,n in [(1,8192),(2,4096),(3,512)]:
        add(f"srcdst{id}",20,1,id,COMMON,DST)
        add(f"upload{id}",27,1,id,0,n,0x10000000*id)
        add(f"srcsrc{id}",20,1,id,DST,SRC)
    for id in (4,5,6,7):add(f"dest{id}",20,1,id,COMMON,DST)
    add("guard",23,1,7,0,192,0xdeadbeef)
    for name,id,mip,layer,src,dst in [("tile",1,0,1,1,4),("tail",2,1,0,2,5),("linear",3,0,0,3,6)]:
        add(name+"detile",48,1,id,mip,layer,src,dst)
        add(name+"src",20,1,dst,DST,SRC)
        add(name+"init",42,1,id,mip,layer,0,1)
        add(name+"image",43,1,id,mip,layer,dst,0,0)
    add("close1",30,1);add("execute1",31,1);add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("reset_a",35,1);add("reset_l",36,1,1)
    for name,id,mip,layer,offset in [("tile",1,0,1,0),("tail",2,1,0,144),("linear",3,0,0,160)]:
        add(name+"readstate",42,1,id,mip,layer,1,3)
        add(name+"read",45,1,id,mip,layer,7,offset,0)
    add("close2",30,1);add("execute2",31,1)
    add("readback",40,7,0,192)
    return e,labels

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    e,labels=fixture()
    packet=a.out/"xg.bin";packet.write_bytes(pack(0x5748434c,e))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lowered=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lowered],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    data=lowered.read_bytes()
    rec=list(struct.iter_unpack("<8I",data[12:]))
    assert [x for x in rec if x[0]==28]==[words(28,1,0,1,1,4),words(28,2,1,0,2,5),words(28,3,0,0,3,6)]
    cases=[
        ("layout","rgba",words(41,1,7,5,1,2,0,999),"unsupported XG layout"),
        ("layer","tiledetile",words(48,1,1,0,2,1,4),"XG layer out of range"),
        ("mip","taildetile",words(48,1,2,2,0,2,5),"image mip out of range"),
        ("source_range","tiledetile",words(48,1,1,0,1,3,4),"resource range out of bounds"),
        ("dest_range","tiledetile",words(48,1,1,0,1,1,5),"resource range out of bounds"),
        ("no_layout","rgba",words(41,1,7,5,1,2,0,0),"image has no XG layout"),
        ("state","srcsrc1",words(20,1,1,DST,0),"resource state mismatch"),
    ]
    for name,label,replacement,error in cases:
        bad=list(e);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",a.shader_dir,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",a.shader_dir,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    for marker in [
        "V05_XG_DETILE image=1 mip=0 layer=1 layout=261 source_bytes=8192 linear_bytes=140",
        "V05_XG_DETILE image=2 mip=1 layer=0 layout=261 source_bytes=4096 linear_bytes=8",
        "V05_XG_DETILE image=3 mip=0 layer=0 layout=256 source_bytes=512 linear_bytes=24",
        "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0",
    ]:assert marker in r.stdout,marker
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=192 commands=\d+ logical_bytes=13508 physical_allocation_bytes=\d+ pipeline_builds=0 .*validation_errors=0$",r.stdout,re.M)
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_xg_replay","checked_bytes":192,"negative_controls":len(cases),
      "wire_sha256":hashlib.sha256(data).hexdigest(),"upstream":"6e2c5dab406139014ed3f710151de023519c4265"},indent=2)+"\n")
    print("V05 XG PASS linear=1 tiled4k=2 array_slice=1 bc_tail=1 batches=2 readback_bytes=192 rejected=7")
if __name__=="__main__":
    main()
