#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent V04 event stream, exact lowering oracle, physical GPU replay."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import struct
import subprocess

COMMON,RTV,UAV,SRV,DST,SRC=0,4,8,64,1024,2048
ADD,SUB,END=0x80008500,0x8000c100,0xbf810000

def words(*v):
    if len(v)>8: raise ValueError("record exceeds eight dwords")
    return tuple(v)+(0,)*(8-len(v))

def pack(magic,records):
    return struct.pack("<III",magic,1,len(records))+b"".join(struct.pack("<8I",*r) for r in records)

def fixture(translated):
    e=[];labels={}
    def add(label,*v):
        if label in labels:raise ValueError("duplicate event label")
        labels[label]=len(e);e.append(words(*v))
    for i in range(1,5):add(f"buffer{i}",1,i,256)
    add("alias_buffer",2,5,4,0,256)
    add("allocator",3,1);add("list",4,1,1)
    add("gpu_heap",5,1,1,3);add("cpu_heap",5,2,2,1)
    add("add",6,1,1,ADD,END);add("sub",6,2,1,SUB,END);add("solid",6,3,4)
    add("wave32",6,4,2);add("wave64",6,5,3)
    add("early_gpu",7,1,0,1,0,256)
    add("gpu_view1",7,1,1,5,128,128);add("gpu_view2",7,1,2,2,0,256)
    add("early_cpu",7,2,0,3,0,256,8,8)
    add("fence",8,1)
    # First list: GPU table captures a slot, not its current resource.
    add("b1_dst",20,1,1,COMMON,DST);add("fill1",23,1,1,0,256,100)
    add("b2_dst",20,1,2,COMMON,DST);add("upload2",27,1,2,0,256,10)
    add("b2_uav",20,1,2,DST,UAV)
    add("compute_root1",9,1,1);add("pipeline1",10,1,1);add("heap1",11,1,1);add("table1",12,1,0)
    add("dispatch1",25,1,64,1,1);add("uav2",21,1,2)
    add("pipeline2",10,1,2);add("dispatch2",25,1,64,1,1)
    add("b3_rtv",20,1,3,COMMON,RTV)
    add("graphics_root",9,1,2);add("graphics_pipeline",10,1,3)
    add("capture_rtv",13,1,2,0);add("green",14,1,0xff00ff00);add("draw",26,1)
    add("red_after_draw",14,1,0xff0000ff)
    add("b2_src",20,1,2,UAV,SRC);add("copy",24,1,2,0,1,0,256)
    add("close1",30,1)
    add("late_gpu",7,1,0,2,0,256)
    add("late_cpu",7,2,0,4,0,256,8,8)
    add("execute1",31,1)
    # Exercise 64-bit guest fence values, not just 32-bit counters.
    add("signal1",32,1,7,1);add("queue_wait",33,1,7,1);add("host_wait",34,1,7,1)
    add("reset_allocator",35,1);add("reset_list",36,1,1)
    # Second list: actual alias switch, address-based dispatch, then
    # translated or scalar compute. The first list's results remain live.
    add("b1_srv",20,1,1,DST,SRV)
    add("b4_dst",20,1,4,COMMON,DST);add("fill4",23,1,4,0,256,77)
    add("b4_common",20,1,4,DST,COMMON)
    add("alias_barrier",22,1,4,5);add("b5_uav",20,1,5,COMMON,UAV)
    add("address",28,1,1,0,5,0,256,2);add("uav5",21,1,5)
    add("compute_root2",9,1,1);add("heap2",11,1,1);add("table2",12,1,1)
    add("wave32_pipeline",10,1,4 if translated else 2)
    add("wave32_dispatch",25,1,1 if translated else 32,1,1)
    add("b2_uav_again",20,1,2,SRC,UAV)
    add("table3",12,1,2);add("wave64_pipeline",10,1,5 if translated else 1)
    add("wave64_dispatch",25,1,1 if translated else 64,1,1)
    add("close2",30,1);add("execute2",31,1);add("signal2",32,1,8,1)
    for i in (1,2,3,5):add(f"read{i}",40,i,0,256)
    return e,labels

def expected_wire(translated):
    # Independent explicit expected replay, including both recorded
    # pipeline snapshots and descriptor timing, not derived from events.
    r=[words(1,i,256) for i in range(1,5)]+[words(2,5,4,0,256)]
    r += [
        words(16,1,0,256),words(10,1,0,256,100),
        words(16,2,0,256),words(15,2,0,256,10),
        words(16,2,0,256),words(12,2,0,256,ADD,END),
        words(16,2,0,256),words(12,2,0,256,SUB,END),
        words(16,3,0,256),words(13,3,0,8,8,0xff00ff00),
        words(16,2,0,256),words(11,2,0,1,0,256),
        words(17),words(18),
        words(16,1,0,256),words(16,4,0,256),words(10,4,0,256,77),
        words(16,4,0,256),words(16,5,0,256),words(16,5,0,256),
        words(14,1,0,5,0,256,2),words(16,5,0,256),
        words(19,5,128,32) if translated else words(12,5,128,128,SUB,END),
        words(16,2,0,256),
        words(19,2,0,64) if translated else words(12,2,0,256,ADD,END),
        words(17),
    ]
    r += [words(20,i,0,256) for i in (1,2,3,5)]
    return pack(0x57484f4c,r)

def verify_binary_modules(root,shaders):
    receipt=json.loads((root/"receipt.json").read_text())
    assert receipt["input_kind"]=="rdna2_binary" and receipt["software_integer"] is False
    assert receipt["upstream_commit"]=="05b8a67a96c16eb026177cc0d9278a9fba4d7a39"
    assert receipt["upstream_tree"]=="0f038ae6c6fdb4fd2ef765367a7bd4593e05b997"
    hashes={}
    for wave in (32,64):
        name=f"cs_wave{wave}"
        matches=[r for r in receipt["records"] if r["mode"]=="full" and r["shader"]==name]
        assert len(matches)==1
        row=matches[0];meta=row["metadata"];mod=shaders/(name+".spv")
        assert hashlib.sha256(mod.read_bytes()).hexdigest()==row["sha256"]
        assert hashlib.sha256((root/"inputs"/(name+".bin")).read_bytes()).hexdigest()==row["code_sha256"]
        assert meta["stage"]=="cs" and meta["wave64"] is (wave==64) and meta["local_size"]==[wave,1,1]
        assert meta["user_sgprs"]==2 and meta["push_constant_bytes"]==144 and meta["bindings"]==[]
        assert set(meta["features"])<= {"bufferDeviceAddress","shaderInt64"}
        assert set(meta["float_controls"])=={"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"}
        if wave==64:assert meta["wave64_exchange"]=="workgroup" and meta["subgroup_size"] is None
        else:assert meta["subgroup_size"]==32
        subprocess.run(["spirv-val","--target-env","vulkan1.3",str(mod)],check=True)
        hashes[name]=row["sha256"]
    return hashes

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    p.add_argument("--compiler",type=pathlib.Path,help="Binary-origin compiler receipt; enable actual translated dispatch")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    translated=a.compiler is not None
    hashes=verify_binary_modules(a.compiler,a.shader_dir) if translated else {}
    records,labels=fixture(translated)
    packet=a.out/"commands.bin";packet.write_bytes(pack(0x5748434c,records))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lowered=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lowered],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    assert lowered.read_bytes()==expected_wire(translated),"independent lowering oracle mismatch"
    # Invalid operations must fail before any Vulkan device is selected.
    cases=[
        ("open_execute","close1",words(14,1,0),"cannot execute open"),
        ("premature_reset","host_wait",words(33,1,7,1),"allocator recording or in flight"),
        ("future_fence","queue_wait",words(33,1,8,1),"unsatisfied fence wait"),
        ("stale_allocator","reset_list",words(31,1),"allocator generation stale"),
        ("late_gpu_wrong_size","late_gpu",words(7,1,0,2,0,128),"scalar dispatch group/view mismatch"),
        ("late_gpu_wrong_state","late_gpu",words(7,1,0,1,0,256),"resource state mismatch"),
        ("wrong_cpu_snapshot","early_cpu",words(7,2,0,4,0,256,8,8),"resource state mismatch"),
        ("missing_alias","alias_barrier",words(9,1,1),"overlapping alias requires alias barrier"),
        ("unsupported_event","fill1",words(999),"unsupported or malformed command event"),
        ("copy_oob","copy",words(24,1,2,0,1,0,260),"resource range out of bounds"),
        ("table_oob","table1",words(12,1,3),"descriptor table slot out of range"),
        ("fence_regression","signal2",words(32,1,7,1),"nonmonotonic fence"),
        ("closed_list_record","late_gpu",words(23,1,1,0,256,0),"command list not recording"),
    ]
    for name,label,replacement,error in cases:
        bad=list(records);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",a.shader_dir,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout and "V04 COMMAND PASS" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",a.shader_dir,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    count=2 if translated else 0
    stats=f"submissions=2 commands=23 host_waits=1 queue_waits=1 fence_signals=2 allocator_resets=1 list_resets=1 gpu_resolves=4 cpu_snapshots=1 translated={count} alias_barriers=1"
    assert "V04 LOWER PASS "+stats in (a.out/"lower.log").read_text()
    assert f"V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches={count}" in r.stdout
    assert "V04 COMMAND PASS "+stats in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=1024 commands=23 logical_bytes=1024 physical_allocation_bytes=\d+ pipeline_builds="+str(6 if translated else 4)+r" .*validation_errors=0$",r.stdout,re.M)
    receipt={"scope":"synthetic_command_list_replay","submissions":2,"host_waits":1,"translated_dispatches":count,
             "checked_bytes":1024,"commands":23,"negative_controls":len(cases),"module_sha256":hashes,
             "lowered_sha256":hashlib.sha256(lowered.read_bytes()).hexdigest()}
    (a.out/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print(f"V04 FULL PASS batches=2 translated={count} negative_controls={len(cases)} checked_bytes=1024")
if __name__=="__main__":
    main()
