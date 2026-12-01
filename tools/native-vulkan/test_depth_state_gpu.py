#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Persistent D32 attachment, compare and write state across real submissions."""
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
    add("src",1,1,128);add("dst",1,2,144)
    add("color_image",41,1,4,4,1,1);add("depth_image",41,2,4,4,1,1,4)
    add("allocator",3,1);add("list",4,1,1)
    for i,state in enumerate((9,1,2,12),1):add(f"pipeline{i}",6,i,12,state)
    add("fence",8,1)
    add("src_dst",20,1,1,COMMON,DST);add("fill_color",23,1,1,0,64,0xff000000)
    add("fill_depth",23,1,1,64,64,0x3f800000);add("src_src",20,1,1,DST,SRC)
    add("dst_dst",20,1,2,COMMON,DST);add("guard",23,1,2,0,144,0xdeadbeef)
    for i,state in [(1,2),(2,5)]:
        add(f"init{i}",42,1,i,0,0,0,1);add(f"upload{i}",43,1,i,0,0,1,(i-1)*64)
        add(f"state{i}",42,1,i,0,0,1,state)
    add("root",9,1,2);add("bind1",10,1,1)
    add("blue",54,1,1,2,0xffff0000,0x3f000000,0,pair(4,4))
    add("fail_red",54,1,1,2,0xff0000ff,0x3f400000,0,pair(4,4))
    add("bind2",10,1,2)
    add("green",54,1,1,2,0xff00ff00,0x3e800000,0,pair(2,4))
    add("close1",30,1);add("execute1",31,1);add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("reset_a",35,1);add("reset_l",36,1,1);add("root2",9,1,2)
    add("bind3",10,1,3);add("red",54,1,1,2,0xff0000ff,0x3f000000,0,pair(2,2))
    add("bind4",10,1,4);add("yellow",54,1,1,2,0xff00ffff,0x3f400000,pair(2,0),pair(2,4))
    add("bind5",10,1,1);add("cyan",54,1,1,2,0xffffff00,0x3e800000,pair(2,2),pair(2,2))
    for i,state in [(1,2),(2,5)]:
        add(f"readstate{i}",42,1,i,0,0,state,3);add(f"read{i}",45,1,i,0,0,2,8+(i-1)*64)
    add("close2",30,1);add("execute2",31,1);add("readback",40,2,0,144)
    return e,labels

def expected_wire():
    return pack(0x57484f4c,[
        words(1,1,128),words(1,2,144),words(5,1,4,4,1,1),words(5,2,4,4,1,1,4),
        words(16,1,0,128),words(10,1,0,64,0xff000000),words(10,1,64,64,0x3f800000),
        words(16,1,0,128),words(16,2,0,144),words(10,2,0,144,0xdeadbeef),
        words(22,1,0,0,0,1),words(23,1,0,0,1,0),words(22,1,0,0,1,2),
        words(22,2,0,0,0,1),words(23,2,0,0,1,64),words(22,2,0,0,1,5),
        words(34,1,2,0xffff0000,0x3f000000,0,pair(4,4),9),
        words(34,1,2,0xff0000ff,0x3f400000,0,pair(4,4),9),
        words(34,1,2,0xff00ff00,0x3e800000,0,pair(2,4),1),
        words(17),words(18),
        words(34,1,2,0xff0000ff,0x3f000000,0,pair(2,2),2),
        words(34,1,2,0xff00ffff,0x3f400000,pair(2,0),pair(2,4),12),
        words(34,1,2,0xffffff00,0x3e800000,pair(2,2),pair(2,2),9),
        words(22,1,0,0,2,3),words(25,1,0,0,2,8),
        words(22,2,0,0,5,3),words(25,2,0,0,2,72),
        words(17),words(20,2,0,144)])

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    events,labels=fixture()
    packet=a.out/"depth-state.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    assert lower.read_bytes()==expected_wire(),"independent depth state lowering mismatch"
    cases=[
        ("nan","blue",words(54,1,1,2,0xffff0000,0x7fc00000,0,pair(4,4)),"invalid normalized depth"),
        ("out_of_range","blue",words(54,1,1,2,0xffff0000,0x40000000,0,pair(4,4)),"invalid normalized depth"),
        ("extent","depth_image",words(41,2,4,2,1,1,4),"color/depth extent mismatch"),
        ("format","depth_image",words(41,2,4,4,1,1),"format is not a supported depth target"),
        ("layout","state2",words(42,1,2,0,0,1,3),"image access state mismatch"),
        ("scissor","cyan",words(54,1,1,2,0xffffff00,0x3e800000,pair(3,3),pair(2,2)),"scissor rectangle out of bounds"),
        ("invalid_state","pipeline1",words(6,1,12,16),"unsupported pipeline definition"),
        ("pipeline","pipeline1",words(6,1,4),"depth graphics pipeline/root required"),
    ]
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",a.shader_dir,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",a.shader_dir,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    assert "V05_DEPTH_STATE draws=6 pipeline_variants=4 target_views=2" in r.stdout
    assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=144 commands=22 logical_bytes=400 physical_allocation_bytes=\d+ pipeline_builds=4 .*validation_errors=0$",r.stdout,re.M)
    mutation=a.out/"mutation";mutation.mkdir()
    shutil.copyfile(a.shader_dir/"depth.vert.spv",mutation/"depth.vert.spv")
    wrong=mutation/"wrong.frag"
    wrong.write_text("#version 450\nlayout(location=0) out vec4 color;void main(){color=vec4(0,0,0,0);}\n")
    subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3",str(wrong),"-o",str(mutation/"solid.frag.spv")],check=True)
    r=invoke(["--command-stream",mutation,packet],"mutation.log")
    assert r.returncode!=0 and "backend readback mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_persistent_depth_state","checked_bytes":144,
         "batches":2,"draws":6,"pipeline_variants":4,"negative_controls":len(cases),"mutation_rejected":True,
         "wire_sha256":hashlib.sha256(lower.read_bytes()).hexdigest()},indent=2)+"\n")
    print("V05 DEPTH PASS draws=6 pipeline_variants=4 target_views=2 batches=2 compare_write=1 depth_readback=1 rejected=8 mutation_rejected=1")
if __name__=="__main__":
    main()
