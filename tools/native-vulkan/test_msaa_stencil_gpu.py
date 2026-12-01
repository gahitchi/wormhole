#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Native four-sample stencil mask and integral color resolve across batches."""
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
    add("src",1,1,64);add("dst",1,2,144)
    add("image",41,1,4,4,1,1)
    add("allocator",3,1);add("list",4,1,1)
    add("pipeline1",6,1,13,5);add("pipeline2",6,2,13,7);add("fence",8,1)
    add("src_dst",20,1,1,COMMON,DST);add("fill",23,1,1,0,64,0xff000000);add("src_src",20,1,1,DST,SRC)
    add("dst_dst",20,1,2,COMMON,DST);add("guard",23,1,2,0,144,0xdeadbeef)
    add("init",42,1,1,0,0,0,1);add("upload",43,1,1,0,0,1,0);add("color",42,1,1,0,0,1,2)
    add("root",9,1,2);add("bind1",10,1,1)
    add("draw1",55,1,1,0xff0000fc,0xfffc0000,pair(0,0),pair(2,4))
    add("readstate1",42,1,1,0,0,2,3);add("read1",45,1,1,0,0,2,8)
    add("close1",30,1);add("execute1",31,1);add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("reset_a",35,1);add("reset_l",36,1,1);add("root2",9,1,2);add("bind2",10,1,2)
    add("color2",42,1,1,0,0,3,2)
    add("draw2",55,1,1,0xff00fc00,0xfffc0000,pair(1,1),pair(2,2))
    add("readstate2",42,1,1,0,0,2,3);add("read2",45,1,1,0,0,2,72)
    add("close2",30,1);add("execute2",31,1);add("readback",40,2,0,144)
    return e,labels

def expected_wire():
    return pack(0x57484f4c,[
        words(1,1,64),words(1,2,144),words(5,1,4,4,1,1),
        words(16,1,0,64),words(10,1,0,64,0xff000000),words(16,1,0,64),
        words(16,2,0,144),words(10,2,0,144,0xdeadbeef),
        words(22,1,0,0,0,1),words(23,1,0,0,1,0),words(22,1,0,0,1,2),
        words(35,1,0xff0000fc,0xfffc0000,pair(0,0),pair(2,4),5),
        words(22,1,0,0,2,3),words(25,1,0,0,2,8),words(17),words(18),
        words(22,1,0,0,3,2),words(35,1,0xff00fc00,0xfffc0000,pair(1,1),pair(2,2),7),
        words(22,1,0,0,2,3),words(25,1,0,0,2,72),words(17),words(20,2,0,144)])

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    events,labels=fixture()
    packet=a.out/"msaa-stencil.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    assert lower.read_bytes()==expected_wire(),"independent multisample lowering mismatch"
    cases=[
        ("zero_mask","pipeline1",words(6,1,13,0),"unsupported pipeline definition"),
        ("reserved_mask","pipeline2",words(6,2,13,16),"unsupported pipeline definition"),
        ("scissor","draw1",words(55,1,1,0xff0000fc,0xfffc0000,pair(3,0),pair(2,4)),"scissor rectangle out of bounds"),
        ("fraction","draw2",words(55,1,1,0xff00fc00,0xffff0000,pair(1,1),pair(2,2)),"integral resolve channels"),
        ("root","root2",words(9,1,1),"multisample graphics pipeline/root required"),
        ("pipeline","pipeline1",words(6,1,4),"multisample graphics pipeline/root required"),
        ("layout","color",words(42,1,1,0,0,1,3),"image access state mismatch"),
    ]
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",a.shader_dir,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",a.shader_dir,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    assert "V05_MSAA_STENCIL resolves=2 samples=4 pipeline_variants=3 target_views=1" in r.stdout
    assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=144 commands=15 logical_bytes=272 physical_allocation_bytes=\d+ pipeline_builds=3 .*validation_errors=0$",r.stdout,re.M)
    mutation=a.out/"mutation";mutation.mkdir()
    shutil.copyfile(a.shader_dir/"fullscreen.vert.spv",mutation/"fullscreen.vert.spv")
    shutil.copyfile(a.shader_dir/"stencil_clip.frag.spv",mutation/"stencil_clip.frag.spv")
    wrong=mutation/"wrong.frag"
    wrong.write_text("#version 450\nlayout(location=0) out vec4 color;void main(){color=vec4(0,0,0,0);}\n")
    subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3",str(wrong),"-o",str(mutation/"solid.frag.spv")],check=True)
    r=invoke(["--command-stream",mutation,packet],"mutation.log")
    assert r.returncode!=0 and "backend readback mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_msaa_stencil_resolve","checked_bytes":144,
         "batches":2,"resolves":2,"samples":4,"pipeline_variants":3,"negative_controls":len(cases),"mutation_rejected":True,
         "wire_sha256":hashlib.sha256(lower.read_bytes()).hexdigest()},indent=2)+"\n")
    print("V05 MSAA STENCIL PASS samples=4 resolves=2 batches=2 stencil_replace_equal=1 masked_samples=1 rejected=7 mutation_rejected=1")
if __name__=="__main__":
    main()
