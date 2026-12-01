#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Persistent images in actual recorded replay; independent wire and negative controls."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import subprocess
from test_command_gpu import words, pack, COMMON, DST, SRC

def fixture():
    e=[];labels={}
    def add(name,*v):
        labels[name]=len(e);e.append(words(*v))
    add("src",1,1,192);add("dst",1,2,256)
    add("image1",41,1,8,4,3,2);add("image2",41,2,4,2,1,1)
    add("allocator",3,1);add("list",4,1,1);add("solid",6,1,4);add("fence",8,1)
    add("src_dst",20,1,1,COMMON,DST)
    add("upload0",27,1,1,0,128,0xff100000)
    add("upload1",27,1,1,128,32,0xff200000)
    add("upload2",27,1,1,160,32,0xff300000)
    add("src_src",20,1,1,DST,SRC)
    add("dst_dst",20,1,2,COMMON,DST);add("guards",23,1,2,0,256,0xdeadbeef)
    add("init0",42,1,1,0,0,0,1);add("copy0",43,1,1,0,0,1,0)
    add("init1",42,1,1,1,0,0,1);add("copy1",43,1,1,1,0,1,128)
    add("init2",42,1,1,1,1,0,1);add("copy2",43,1,1,1,1,1,160)
    add("color0",42,1,1,0,0,1,2)
    add("root",9,1,2);add("pipeline",10,1,1)
    add("draw0",44,1,1,0,0,0xff00ff00,1)
    add("close1",30,1);add("execute1",31,1);add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("reset_a",35,1);add("reset_l",36,1,1)
    add("color1",42,1,1,1,0,1,2);add("root2",9,1,2);add("pipeline2",10,1,1)
    add("draw1",44,1,1,1,0,0xff0000ff,1)
    add("read_state0",42,1,1,0,0,2,3);add("read_state1",42,1,1,1,0,2,3)
    add("read_state2",42,1,1,1,1,1,3)
    add("init_copy",42,1,2,0,0,0,1);add("image_copy",46,1,1,1,1,2,0,0)
    add("read_state3",42,1,2,0,0,1,3)
    add("read0",45,1,1,0,0,2,16);add("read1",45,1,1,1,0,2,144)
    add("read2",45,1,1,1,1,2,176);add("read3",45,1,2,0,0,2,208)
    add("close2",30,1);add("execute2",31,1)
    add("readback",40,2,0,256)
    return e,labels

def expected_wire():
    r=[words(1,1,192),words(1,2,256),words(5,1,8,4,3,2),words(5,2,4,2,1,1),
       words(16,1,0,192),words(15,1,0,128,0xff100000),words(15,1,128,32,0xff200000),
       words(15,1,160,32,0xff300000),words(16,1,0,192),words(16,2,0,256),words(10,2,0,256,0xdeadbeef),
       words(22,1,0,0,0,1),words(23,1,0,0,1,0),words(22,1,1,0,0,1),words(23,1,1,0,1,128),
       words(22,1,1,1,0,1),words(23,1,1,1,1,160),words(22,1,0,0,1,2),words(24,1,0,0,0xff00ff00,1),
       words(17),words(18),
       words(22,1,1,0,1,2),words(24,1,1,0,0xff0000ff,1),words(22,1,0,0,2,3),
       words(22,1,1,0,2,3),words(22,1,1,1,1,3),words(22,2,0,0,0,1),words(26,1,1,1,2,0,0),
       words(22,2,0,0,1,3),words(25,1,0,0,2,16),words(25,1,1,0,2,144),words(25,1,1,1,2,176),
       words(25,2,0,0,2,208),words(17),words(20,2,0,256)]
    return pack(0x57484f4c,r)

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    events,labels=fixture()
    packet=a.out/"persistent.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    assert lower.read_bytes()==expected_wire(),"independent persistent image lowering mismatch"
    cases=[
        ("mip_oob","init0",words(42,1,1,3,0,0,1),"image subresource out of range"),
        ("layer_oob","init0",words(42,1,1,0,2,0,1),"image subresource out of range"),
        ("wrong_old_layout","color0",words(42,1,1,0,0,3,2),"image transition state mismatch"),
        ("uninitialized","copy0",words(42,1,1,0,0,1,2),"image subresource uninitialized"),
        ("wrong_upload_state","src_src",words(20,1,1,DST,0),"resource state mismatch"),
        ("wrong_read_state","read_state2",words(42,1,1,1,1,1,2),"image access state mismatch"),
        ("copy_extent","image_copy",words(46,1,1,0,0,2,0,0),"image copy extent or identity mismatch"),
        ("read_oob","read0",words(45,1,1,0,0,2,160),"resource range out of bounds"),
        ("duplicate_image","image2",words(41,1,4,2,1,1),"duplicate or null object identity"),
    ]
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",a.shader_dir,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",a.shader_dir,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    assert "V05_PERSISTENT images=2 subresources=7 batches=2 image_bytes=368" in r.stdout
    assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=256 commands=27 logical_bytes=816 physical_allocation_bytes=\d+ pipeline_builds=1 .*validation_errors=0$",r.stdout,re.M)
    assert "V04 COMMAND PASS submissions=2 commands=27" in r.stdout
    receipt={"scope":"synthetic_persistent_images","checked_bytes":256,"batches":2,
             "images":2,"subresources":7,"negative_controls":len(cases),"wire_sha256":hashlib.sha256(lower.read_bytes()).hexdigest()}
    (a.out/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("V05 PERSISTENT PASS images=2 subresources=7 batches=2 uploads=3 draws=2 image_copies=1 readbacks=4 rejected=9")
if __name__=="__main__":
    main()
