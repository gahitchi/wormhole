#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Recorded mask/blend snapshots and offset scissors across actual submits."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
from test_command_gpu import words, pack, COMMON, DST, SRC

def pair(x,y):return x|(y<<16)

def fixture():
    e=[];labels={}
    def add(name,*v):
        labels[name]=len(e);e.append(words(*v))
    add("src",1,1,64);add("dst",1,2,80);add("image",41,1,4,4,1,1)
    add("allocator",3,1);add("list",4,1,1);add("add_red",6,1,7,17,0)
    add("replace_ga",6,2,7,10,0);add("fence",8,1)
    add("src_dst",20,1,1,COMMON,DST);add("fill",23,1,1,0,64,0x281e14fa)
    add("src_src",20,1,1,DST,SRC)
    add("dst_dst",20,1,2,COMMON,DST);add("guard",23,1,2,0,80,0xdeadbeef)
    add("init",42,1,1,0,0,0,1);add("upload",43,1,1,0,0,1,0)
    add("color",42,1,1,0,0,1,2)
    add("root",9,1,2);add("pipeline1",10,1,1)
    add("draw1",49,1,1,0,0,0xff040a10,pair(0,0),pair(2,2))
    add("pipeline2",10,1,2)
    add("draw2",49,1,1,0,0,0xff040a10,pair(1,1),pair(2,2))
    add("close1",30,1);add("execute1",31,1);add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("reset_a",35,1);add("reset_l",36,1,1)
    add("root2",9,1,2);add("pipeline3",10,1,1)
    add("draw3",49,1,1,0,0,0xff040a10,pair(2,0),pair(2,2))
    add("readstate",42,1,1,0,0,2,3);add("readimage",45,1,1,0,0,2,8)
    add("close2",30,1);add("execute2",31,1);add("readback",40,2,0,80)
    return e,labels

def expected_wire():
    return pack(0x57484f4c,[
        words(1,1,64),words(1,2,80),words(5,1,4,4,1,1),
        words(16,1,0,64),words(10,1,0,64,0x281e14fa),words(16,1,0,64),
        words(16,2,0,80),words(10,2,0,80,0xdeadbeef),
        words(22,1,0,0,0,1),words(23,1,0,0,1,0),words(22,1,0,0,1,2),
        words(29,1,0,0,0xff040a10,pair(0,0),pair(2,2),17),
        words(29,1,0,0,0xff040a10,pair(1,1),pair(2,2),10),
        words(17),words(18),
        words(29,1,0,0,0xff040a10,pair(2,0),pair(2,2),17),
        words(22,1,0,0,2,3),words(25,1,0,0,2,8),
        words(17),words(20,2,0,80)])

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    events,labels=fixture()
    packet=a.out/"state.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    assert lower.read_bytes()==expected_wire(),"independent graphics state lowering mismatch"
    cases=[
        ("zero_mask","add_red",words(6,1,7,16,0),"unsupported graphics state"),
        ("reserved_bits","replace_ga",words(6,2,7,42,0),"unsupported graphics state"),
        ("scissor_oob","draw1",words(49,1,1,0,0,0xff040a10,pair(3,0),pair(2,2)),"scissor rectangle out of bounds"),
        ("empty_scissor","draw2",words(49,1,1,0,0,0xff040a10,pair(0,0),pair(0,2)),"scissor rectangle out of bounds"),
        ("wrong_root","root2",words(9,1,1),"graphics root signature required"),
        ("wrong_pipeline","add_red",words(6,1,4),"configured graphics pipeline required"),
        ("wrong_layout","color",words(42,1,1,0,0,1,3),"image access state mismatch"),
    ]
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",a.shader_dir,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",a.shader_dir,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    assert "V05_GRAPHICS_STATE draws=3 pipeline_variants=2 target_views=1" in r.stdout
    assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=80 commands=13 logical_bytes=208 physical_allocation_bytes=\d+ pipeline_builds=2 .*validation_errors=0$",r.stdout,re.M)
    mutation=a.out/"mutation";mutation.mkdir()
    shutil.copyfile(a.shader_dir/"fullscreen.vert.spv",mutation/"fullscreen.vert.spv")
    wrong=mutation/"wrong.frag"
    wrong.write_text("#version 450\nlayout(location=0) out vec4 color;void main(){color=vec4(0,0,0,0);}\n")
    subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3",str(wrong),"-o",str(mutation/"solid.frag.spv")],check=True)
    r=invoke(["--command-stream",mutation,packet],"mutation.log")
    assert r.returncode!=0 and "backend readback mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_configured_graphics_state","checked_bytes":80,
         "batches":2,"draws":3,"pipeline_variants":2,"negative_controls":len(cases),"mutation_rejected":True,
         "wire_sha256":hashlib.sha256(lower.read_bytes()).hexdigest()},indent=2)+"\n")
    print("V05 STATE PASS draws=3 pipeline_variants=2 target_views=1 batches=2 masked_blend=1 scissor=1 rejected=7 mutation_rejected=1")
if __name__=="__main__":
    main()
