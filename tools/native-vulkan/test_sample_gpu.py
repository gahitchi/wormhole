#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Cross-batch render-target sampling, descriptor reuse, exact independent wire."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
from test_command_gpu import words, pack, COMMON, DST, SRC

def fixture():
    e=[];labels={}
    def add(name,*v):
        labels[name]=len(e);e.append(words(*v))
    add("src",1,1,160);add("dst",1,2,192)
    add("image1",41,1,4,2,2,2);add("image2",41,2,8,4,2,1)
    add("allocator",3,1);add("list",4,1,1);add("solid",6,1,4);add("sample",6,2,6);add("fence",8,1)
    add("src_dst",20,1,1,COMMON,DST)
    add("upload",27,1,1,0,32,0xff400010)
    add("fill",23,1,1,32,128,0xff000000)
    add("src_src",20,1,1,DST,SRC)
    add("dst_dst",20,1,2,COMMON,DST);add("guards",23,1,2,0,192,0xdeadbeef)
    add("init_source",42,1,1,0,1,0,1);add("upload_source",43,1,1,0,1,1,0)
    add("init_dest0",42,1,2,0,0,0,1);add("upload_dest0",43,1,2,0,0,1,32)
    add("init_dest1",42,1,2,1,0,0,1);add("upload_dest1",43,1,2,1,0,1,0)
    add("source_color",42,1,1,0,1,1,2)
    add("root",9,1,2);add("pipeline",10,1,1)
    add("draw",44,1,1,0,1,0xff00ff00,1)
    add("source_sampled",42,1,1,0,1,2,4)
    add("close1",30,1);add("execute1",31,1);add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("reset_a",35,1);add("reset_l",36,1,1)
    add("dest0_color",42,1,2,0,0,1,2);add("dest1_color",42,1,2,1,0,1,2)
    add("root2",9,1,2);add("pipeline2",10,1,2)
    add("sample0",47,1,1,0,1,2,0,0)
    add("sample1",47,1,1,0,1,2,1,0)
    add("dest0_read",42,1,2,0,0,2,3);add("dest1_read",42,1,2,1,0,2,3)
    add("read0",45,1,2,0,0,2,16);add("read1",45,1,2,1,0,2,144)
    add("close2",30,1);add("execute2",31,1);add("readback",40,2,0,192)
    return e,labels

def expected_wire():
    r=[words(1,1,160),words(1,2,192),words(5,1,4,2,2,2),words(5,2,8,4,2,1),
       words(16,1,0,160),words(15,1,0,32,0xff400010),words(10,1,32,128,0xff000000),
       words(16,1,0,160),words(16,2,0,192),words(10,2,0,192,0xdeadbeef),
       words(22,1,0,1,0,1),words(23,1,0,1,1,0),words(22,2,0,0,0,1),words(23,2,0,0,1,32),
       words(22,2,1,0,0,1),words(23,2,1,0,1,0),words(22,1,0,1,1,2),
       words(24,1,0,1,0xff00ff00,1),words(22,1,0,1,2,4),words(17),words(18),
       words(22,2,0,0,1,2),words(22,2,1,0,1,2),words(27,1,0,1,2,0,0),words(27,1,0,1,2,1,0),
       words(22,2,0,0,2,3),words(22,2,1,0,2,3),words(25,2,0,0,2,16),words(25,2,1,0,2,144),
       words(17),words(20,2,0,192)]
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
    packet=a.out/"sample.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    assert lower.read_bytes()==expected_wire(),"independent sampling lowering mismatch"
    cases=[
        ("wrong_source_state","source_sampled",words(42,1,1,0,1,2,3),"image access state mismatch"),
        ("wrong_layer","sample0",words(47,1,1,0,0,2,0,0),"image access state mismatch"),
        ("wrong_dest_state","dest0_color",words(42,1,2,0,0,1,3),"image access state mismatch"),
        ("feedback","sample0",words(47,1,1,0,1,1,0,1),"image sampling feedback loop"),
        ("wrong_pipeline","pipeline2",words(10,1,1),"image sample requires sampled graphics pipeline/root"),
        ("wrong_scale","image2",words(41,2,8,2,2,1),"unsupported image sampling scale"),
    ]
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",a.shader_dir,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",a.shader_dir,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    assert "V05_SAMPLING draws=2 source_views=1 target_views=2 descriptor_sets=1 sampler_count=1" in r.stdout
    assert "V05_PERSISTENT images=2 subresources=6 batches=2 image_bytes=240" in r.stdout
    assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=192 commands=23 logical_bytes=592 physical_allocation_bytes=\d+ pipeline_builds=2 .*validation_errors=0$",r.stdout,re.M)
    mutation=a.out/"mutation";mutation.mkdir()
    for name in ("fullscreen.vert.spv","solid.frag.spv"):shutil.copyfile(a.shader_dir/name,mutation/name)
    wrong=mutation/"wrong.frag"
    wrong.write_text("#version 450\nlayout(location=0) out vec4 color;void main(){color=vec4(1,0,0,1);}\n")
    subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3",str(wrong),"-o",str(mutation/"sample.frag.spv")],check=True)
    r=invoke(["--command-stream",mutation,packet],"mutation.log")
    assert r.returncode!=0 and "backend readback mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
    receipt={"scope":"synthetic_persistent_sampling","checked_bytes":192,"batches":2,"sample_draws":2,
             "descriptor_sets":1,"negative_controls":len(cases),"mutation_rejected":True,
             "wire_sha256":hashlib.sha256(lower.read_bytes()).hexdigest()}
    (a.out/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("V05 SAMPLE PASS draws=2 descriptor_sets=1 batches=2 scale_1x=1 scale_2x=1 rejected=6 mutation_rejected=1")
if __name__=="__main__":
    main()
