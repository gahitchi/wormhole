#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""BGRA8 source, RGBA8 target, padded rows and guard-preserving readback."""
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
    add("src",1,1,80);add("dst",1,2,128)
    add("bgra",41,1,4,2,1,1,1);add("rgba",41,2,4,2,1,1,0)
    add("allocator",3,1);add("list",4,1,1);add("sample_pipeline",6,1,6);add("fence",8,1)
    add("src_dst",20,1,1,COMMON,DST);add("fill",23,1,1,0,80,0xff000000)
    add("upload",27,1,1,0,40,0xff401010)
    add("src_src",20,1,1,DST,SRC)
    add("dst_dst",20,1,2,COMMON,DST);add("guards",23,1,2,0,128,0xdeadbeef)
    add("bgra_init",42,1,1,0,0,0,1);add("bgra_upload",43,1,1,0,0,1,0,24)
    add("bgra_sampled",42,1,1,0,0,1,4)
    add("rgba_init",42,1,2,0,0,0,1);add("rgba_upload",43,1,2,0,0,1,48,0)
    add("rgba_color",42,1,2,0,0,1,2)
    add("close1",30,1);add("execute1",31,1);add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("reset_a",35,1);add("reset_l",36,1,1)
    add("root",9,1,2);add("pipeline",10,1,1);add("sample",47,1,1,0,0,2,0,0)
    add("bgra_read",42,1,1,0,0,4,3);add("rgba_read",42,1,2,0,0,2,3)
    add("raw",45,1,1,0,0,2,16,24);add("converted",45,1,2,0,0,2,64,24)
    add("close2",30,1);add("execute2",31,1);add("readback",40,2,0,128)
    return e,labels

def expected_wire():
    return pack(0x57484f4c,[
        words(1,1,80),words(1,2,128),words(5,1,4,2,1,1,1),words(5,2,4,2,1,1,0),
        words(16,1,0,80),words(10,1,0,80,0xff000000),words(15,1,0,40,0xff401010),
        words(16,1,0,80),words(16,2,0,128),words(10,2,0,128,0xdeadbeef),
        words(22,1,0,0,0,1),words(23,1,0,0,1,0,24),words(22,1,0,0,1,4),
        words(22,2,0,0,0,1),words(23,2,0,0,1,48),words(22,2,0,0,1,2),
        words(17),words(18),words(27,1,0,0,2,0,0),words(22,1,0,0,4,3),
        words(22,2,0,0,2,3),words(25,1,0,0,2,16,24),words(25,2,0,0,2,64,24),
        words(17),words(20,2,0,128)])

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    events,labels=fixture()
    packet=a.out/"format.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    assert lower.read_bytes()==expected_wire(),"independent format lowering mismatch"
    cases=[
        ("small_pitch","bgra_upload",words(43,1,1,0,0,1,0,12),"invalid image row pitch"),
        ("unaligned_pitch","bgra_upload",words(43,1,1,0,0,1,0,18),"invalid image row pitch"),
        ("overflow_pitch","bgra_upload",words(43,1,1,0,0,1,0,0xfffffffc),"image transfer size overflow"),
        ("unsupported_format","bgra",words(41,1,4,2,1,1,99),"unsupported image format"),
        ("bgra_rtv","bgra_sampled",words(42,1,1,0,0,1,2),"format is not a supported render target"),
        ("read_pitch_oob","converted",words(45,1,2,0,0,2,64,64),"resource range out of bounds"),
    ]
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",a.shader_dir,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",a.shader_dir,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    assert "V05_SAMPLING draws=1 source_views=1 target_views=1 descriptor_sets=1 sampler_count=1" in r.stdout
    assert "V05_PERSISTENT images=2 subresources=2 batches=2 image_bytes=64" in r.stdout
    assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=128 commands=17 logical_bytes=272 physical_allocation_bytes=\d+ pipeline_builds=1 .*validation_errors=0$",r.stdout,re.M)
    mutation=a.out/"mutation";mutation.mkdir()
    shutil.copyfile(a.shader_dir/"fullscreen.vert.spv",mutation/"fullscreen.vert.spv")
    source=pathlib.Path(__file__).resolve().parents[2]/"crates/wormhole-vulkan/fixtures/sample.frag"
    wrong=mutation/"wrong.frag";s=source.read_text()
    old="textureLod(source_image,gl_FragCoord.xy/vec2(pc.extent),0.0)"
    assert s.count(old)==1
    wrong.write_text(s.replace(old,old+".bgra"))
    subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3",str(wrong),"-o",str(mutation/"sample.frag.spv")],check=True)
    r=invoke(["--command-stream",mutation,packet],"mutation.log")
    assert r.returncode!=0 and "backend readback mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
    receipt={"scope":"synthetic_bgra_pitched_transfer","checked_bytes":128,"row_bytes":16,"row_pitch":24,
             "negative_controls":len(cases),"mutation_rejected":True,"wire_sha256":hashlib.sha256(lower.read_bytes()).hexdigest()}
    (a.out/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("V05 FORMAT PASS bgra8=1 rgba8=1 pitched_upload=1 pitched_readbacks=2 padding_preserved=1 rejected=6 mutation_rejected=1")
if __name__=="__main__":
    main()
