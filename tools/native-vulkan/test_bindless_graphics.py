#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Fragment bindless resource selection over persistent native images."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import struct
import subprocess
from test_command_gpu import words,pack,COMMON,DST,SRC
from qualify_leonida_compiler import PIN,TREE,sha

def fixture():
    e=[];labels={}
    def add(name,*v):
        labels[name]=len(e);e.append(words(*v))
    add("src",1,1,48);add("dst",1,2,80)
    for i in range(1,7):add(f"image{i}",41,i,2,2,1,1)
    add("allocator",3,1);add("list",4,1,1)
    for i in range(3):add(f"pipeline{i}",6,i+1,10,i)
    add("fence",8,1)
    add("src_dst",20,1,1,COMMON,DST)
    for offset,value in [(0,0xff0000ff),(16,0xff00ff00),(32,0xff000000)]:
        add(f"fill{offset}",23,1,1,offset,16,value)
    add("src_src",20,1,1,DST,SRC)
    add("dst_dst",20,1,2,COMMON,DST);add("guard",23,1,2,0,80,0xdeadbeef)
    for i in range(1,7):
        add(f"init{i}",42,1,i,0,0,0,1)
        add(f"upload{i}",43,1,i,0,0,1,(i-1)*16 if i<=2 else 32)
        add(f"state{i}",42,1,i,0,0,1,4 if i<=2 else 2)
    add("root",9,1,2);add("bind0",10,1,1)
    add("red",52,1,1,0,0,3,0,0)
    add("bind1",10,1,2);add("white",52,1,1,0,0,4,0,0)
    add("close1",30,1);add("execute1",31,1);add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("reset_a",35,1);add("reset_l",36,1,1)
    add("root2",9,1,2);add("bind2",10,1,3)
    add("blue",52,1,1,0,0,5,0,0)
    add("bind3",10,1,1);add("green",52,1,2,0,0,6,0,0)
    for i in range(3,7):
        add(f"readstate{i}",42,1,i,0,0,2,3)
        add(f"read{i}",45,1,i,0,0,2,8+(i-3)*16)
    add("close2",30,1);add("execute2",31,1);add("readback",40,2,0,80)
    return e,labels

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--compiler",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="device")
    p.add_argument("--lower-only",action="store_true")
    p.add_argument("--software",action="store_true")
    a=p.parse_args();a.out.mkdir(parents=True,exist_ok=False)
    root=a.compiler.resolve();modules=root/"modules"
    receipt=json.loads((root/"receipt.json").read_text())
    assert receipt["scope"]=="synthetic_binary_bindless_graphics" and receipt["upstream_commit"]==PIN and receipt["upstream_tree"]==TREE
    assert receipt.get("software",False) is a.software
    assert {r["shader"] for r in receipt["records"]}=={"vs_bindless","ps_bindless","ps_wrong"}
    hashes={}
    for r in receipt["records"]:
        name=r["shader"];meta=r["metadata"];mod=modules/(name+".spv")
        assert sha(mod)==r["sha256"] and sha(root/"inputs"/(name+".bin"))==r["code_sha256"]
        assert sha(root/"inputs/disasm"/(name+".s"))==meta["src_sha256"]
        assert meta["stage"]==name[:2] and meta["wave64"] is False
        assert meta["push_constant_bytes"]==128 and meta["bindings"]==([0,1,2] if name.startswith("ps") else []) and not meta.get("pc_tail")
        assert set(meta.get("float_controls",[]))==(set() if a.software else {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"})
        subprocess.run(["spirv-val","--target-env","vulkan1.3",str(mod)],check=True)
        hashes[name]=r["sha256"]
    events,labels=fixture()
    packet=a.out/"bindless.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    data=lower.read_bytes();recs=list(struct.iter_unpack("<8I",data[12:]))
    assert [r for r in recs if r[0]==32]==[words(32,1,0,0,3,0,0,0),words(32,1,0,0,4,0,0,1),
        words(32,1,0,0,5,0,0,2),words(32,2,0,0,6,0,0,0)]
    cases=[
        ("wrong_pipeline","pipeline0",words(6,1,4),"bindless graphics pipeline/root required"),
        ("wrong_root","root2",words(9,1,1),"bindless graphics pipeline/root required"),
        ("wrong_source","state1",words(42,1,1,0,0,1,3),"image access state mismatch"),
        ("wrong_target","state3",words(42,1,3,0,0,1,3),"image access state mismatch"),
        ("feedback","red",words(52,1,1,0,0,1,0,0),"image sampling feedback loop"),
        ("mode","pipeline2",words(6,3,10,3),"unsupported pipeline definition"),
        ("source_format","image1",words(41,1,2,2,1,1,1),"bindless fixture requires RGBA8 source"),
    ]
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",modules,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    result={"scope":"synthetic_binary_bindless_graphics_execution","software":a.software,"module_sha256":hashes,"negative_controls":len(cases),
            "wire_sha256":hashlib.sha256(data).hexdigest(),"gpu_execution_verified":False}
    if not a.lower_only:
        r=invoke(["--command-stream",modules,packet],"gpu.log")
        print(r.stdout,end="");assert r.returncode==0
        assert "V05_BINDLESS_GRAPHICS draws=4 source_sets=2 target_views=4 samplers=2 table=1" in r.stdout
        assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
        assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=80 commands=\d+ logical_bytes=224 physical_allocation_bytes=\d+ pipeline_builds=1 .*validation_errors=0$",r.stdout,re.M)
        mutation=a.out/"mutation";mutation.mkdir()
        shutil.copyfile(modules/"vs_bindless.spv",mutation/"vs_bindless.spv")
        shutil.copyfile(modules/"ps_wrong.spv",mutation/"ps_bindless.spv")
        r=invoke(["--command-stream",mutation,packet],"mutation.log")
        assert r.returncode!=0 and "backend readback mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
        result.update(gpu_execution_verified=True,checked_bytes=80,draws=4,batches=2,mutation_rejected=True)
        print("V05 BINDLESS GRAPHICS PASS draws=4 source_sets=2 image_fallback=1 sampler_fallback=1 registered_sampler=1 rejected=7 mutation_rejected=1")
    else:print("V05 BINDLESS LOWER PASS draws=4 rejected=7 gpu_execution_verified=false")
    (a.out/"receipt.json").write_text(json.dumps(result,indent=2)+"\n")
if __name__=="__main__":main()
