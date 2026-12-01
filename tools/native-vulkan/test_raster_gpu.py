#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""V04 group/split/descriptor lifetimes plus V05 real depth/indexed raster."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
from test_command_gpu import words, pack, COMMON, RTV, UAV, DST, SRC, ADD, END

def fixture():
    e=[];labels={}
    def add(name,*v):
        labels[name]=len(e);e.append(words(*v))
    add("buffer1",1,1,64);add("buffer2",1,2,64);add("target",1,3,288)
    add("allocator1",3,1);add("allocator2",3,2)
    add("list1",4,1,1);add("list2",4,2,2)
    add("gpu_heap",5,1,1,2);add("rtv_heap",5,2,2,1)
    add("scalar",6,1,1,ADD,END);add("raster",6,2,5)
    add("old_slot",7,1,0,2,0,64);add("new_slot",7,1,1,1,0,64)
    add("rtv",7,2,0,3,16,256,8,8);add("fence",8,1)
    add("b1_dst",20,1,1,COMMON,DST);add("fill1",23,1,1,0,64,4)
    add("split_begin",16,1,1,DST,UAV)
    add("b2_dst",20,1,2,COMMON,DST);add("fill2",23,1,2,0,64,9)
    add("b3_dst",20,1,3,COMMON,DST);add("guard_fill",23,1,3,0,288,0xdeadbeef)
    add("close1",30,1)
    add("split_end",17,2,1,DST,UAV)
    add("compute_root",9,2,1);add("compute_pipeline",10,2,1)
    add("bind_heap",11,2,1);add("bind_table",12,2,0)
    add("dispatch",25,2,16,1,1)
    add("target_rtv",20,2,3,DST,RTV)
    add("graphics_root",9,2,2);add("graphics_pipeline",10,2,2)
    add("capture_rtv",13,2,2,0);add("raster_draw",29,2);add("close2",30,2)
    add("copy_descriptor",15,1,1,1,0,1)
    add("group",37,2,1,2)
    add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("rewrite_after_wait",7,1,0,2,0,64)
    add("reset_allocator",35,1);add("reset_list",36,1,1)
    add("b1_src",20,1,1,UAV,SRC);add("copy",24,1,1,0,2,0,64)
    add("close3",30,1);add("execute",31,1)
    add("read1",40,1,0,64);add("read2",40,2,0,64);add("read3",40,3,0,288)
    return e,labels

def expected_wire():
    r=[words(1,1,64),words(1,2,64),words(1,3,288),
       words(16,1,0,64),words(10,1,0,64,4),words(16,1,0,64),
       words(16,2,0,64),words(10,2,0,64,9),words(16,3,0,288),words(10,3,0,288,0xdeadbeef),
       words(16,1,0,64),words(12,1,0,64,ADD,END),words(16,3,0,288),
       words(21,3,16,8,8),words(17),words(18),
       words(16,1,0,64),words(11,1,0,2,0,64),words(17),
       words(20,1,0,64),words(20,2,0,64),words(20,3,0,288)]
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
    packet=a.out/"raster.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    assert lower.read_bytes()==expected_wire(),"independent grouped/raster lowering mismatch"
    cases=[
        ("split_access","split_end",words(23,2,1,0,64,0),"resource has pending split transition"),
        ("split_wrong_end","split_end",words(17,2,1,DST,SRC),"unmatched split transition end"),
        ("duplicate_group","group",words(37,2,1,1),"empty or duplicate command list group"),
        ("open_group","close2",words(14,2,0),"cannot execute open"),
        ("descriptor_copy_oob","copy_descriptor",words(15,1,1,1,0,2),"descriptor copy range or heap kind mismatch"),
        ("descriptor_copy_kind","copy_descriptor",words(15,1,1,2,0,1),"descriptor copy range or heap kind mismatch"),
        ("descriptor_inflight","wait",words(7,1,0,2,0,64),"shader-visible descriptor is in flight"),
        ("descriptor_copy_inflight","wait",words(15,1,1,1,0,1),"shader-visible descriptor is in flight"),
        ("missing_raster_pipeline","graphics_pipeline",words(10,2,1),"raster pipeline/root not bound"),
        ("raster_extent","rtv",words(7,2,0,3,16,256,7,8),"invalid descriptor shape"),
    ]
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",a.shader_dir,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",a.shader_dir,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    assert "V05_RASTER recorded indexed=1 indirect=2 depth=1 blend=1 scissor=1 width=8 height=8" in r.stdout
    assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=416 commands=13 logical_bytes=416 physical_allocation_bytes=\d+ pipeline_builds=3 .*validation_errors=0$",r.stdout,re.M)
    assert "V04 COMMAND PASS submissions=2 commands=13" in r.stdout
    # Mutate the vertex stage depth. Equal depths prevent the final green
    # pass; a verifier that merely checks completion would miss this.
    mutation=a.out/"mutation";mutation.mkdir()
    shutil.copyfile(a.shader_dir/"solid.frag.spv",mutation/"solid.frag.spv")
    source=pathlib.Path(__file__).resolve().parents[2]/"crates/wormhole-vulkan/fixtures/indexed.vert"
    wrong=mutation/"wrong.vert";s=source.read_text();assert "pc.depth" in s
    wrong.write_text(s.replace("pc.depth","0.9"))
    subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3",str(wrong),"-o",str(mutation/"indexed.vert.spv")],check=True)
    r=invoke(["--command-stream",mutation,packet],"mutation.log")
    assert r.returncode!=0 and "backend readback mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
    receipt={"scope":"synthetic_grouped_indexed_raster","checked_bytes":416,"batches":2,
             "negative_controls":len(cases),"mutation_rejected":True,"wire_sha256":hashlib.sha256(lower.read_bytes()).hexdigest()}
    (a.out/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("V04 V05 PASS grouped_lists=2 split=1 descriptor_copy=1 indexed=1 indirect=2 depth=1 blend=1 scissor=1 rejected=10 mutation_rejected=1")
if __name__=="__main__":
    main()
