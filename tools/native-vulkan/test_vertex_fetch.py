#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Actual guest buffer-backed vertex fetch and coverage changes."""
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

VERTEX=1
def fixture():
    e=[];labels={}
    def add(name,*v):
        labels[name]=len(e);e.append(words(*v))
    add("src",1,1,64);add("dst",1,2,80);add("geo",1,3,128);add("image",41,1,4,4,1,1)
    add("allocator",3,1);add("list",4,1,1);add("pipeline",6,1,9);add("fence",8,1)
    add("src_dst",20,1,1,COMMON,DST);add("clear",23,1,1,0,64,0xff000000)
    add("src_src",20,1,1,DST,SRC);add("dst_dst",20,1,2,COMMON,DST);add("guard",23,1,2,0,80,0xdeadbeef)
    add("geo_dst",20,1,3,COMMON,DST);add("geo_zero",23,1,3,0,128,0)
    # Two distinct triangles: full viewport and right half. Guarded
    # nonzero byte offsets exercise actual binding offsets.
    vertices=[(-1,-1,0,1, 3,-1,0,1, -1,3,0,1),(0,-1,0,1, 4,-1,0,1, 0,3,0,1)]
    for j,(offset,vs) in enumerate(zip((16,64),vertices)):
        for i,v in enumerate(vs):
            if v:add(f"vertex{j}_{i}",23,1,3,offset+i*4,4,struct.unpack("<I",struct.pack("<f",v))[0])
    add("geo_vertex",20,1,3,DST,VERTEX)
    add("init",42,1,1,0,0,0,1);add("upload",43,1,1,0,0,1,0);add("color",42,1,1,0,0,1,2)
    add("root",9,1,2);add("bind",10,1,1);add("draw1",51,1,1,0,0,3,16,0xff0000ff)
    add("close1",30,1);add("execute1",31,1);add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("reset_a",35,1);add("reset_l",36,1,1)
    add("root2",9,1,2);add("bind2",10,1,1);add("draw2",51,1,1,0,0,3,64,0xff00ff00)
    add("readstate",42,1,1,0,0,2,3);add("readimage",45,1,1,0,0,2,8)
    add("close2",30,1);add("execute2",31,1);add("readback",40,2,0,80)
    return e,labels

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--compiler",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    p.add_argument("--software",action="store_true")
    a=p.parse_args();a.out.mkdir(parents=True,exist_ok=False)
    root=a.compiler.resolve();modules=root/"modules"
    receipt=json.loads((root/"receipt.json").read_text())
    assert receipt["scope"]=="synthetic_binary_graphics" and receipt["upstream_commit"]==PIN and receipt["upstream_tree"]==TREE
    assert receipt["software"] is a.software and receipt["fetch"] is True
    assert {r["shader"] for r in receipt["records"]}=={"vs_fixture","ps_fixture","ps_wrong"}
    hashes={}
    for r in receipt["records"]:
        name=r["shader"];meta=r["metadata"];mod=modules/(name+".spv")
        assert sha(mod)==r["sha256"] and sha(root/"inputs"/(name+".bin"))==r["code_sha256"]
        assert sha(root/"inputs"/(name+".dxbc"))==r["container_sha256"]
        assert sha(root/"inputs/disasm"/(name+".s"))==meta["src_sha256"]
        assert meta["stage"]==name[:2] and meta["wave64"] is False
        assert meta.get("vertex_inputs",[])==([{"location":0,"type":"float"}] if name.startswith("vs") else [])
        assert meta["push_constant_bytes"]==128 and meta["bindings"]==[] and not meta.get("pc_tail")
        assert set(meta.get("float_controls",[]))==(set() if a.software else
            {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"})
        subprocess.run(["spirv-val","--target-env","vulkan1.3",str(mod)],check=True)
        hashes[name]=r["sha256"]
    shaders=a.out/"modules";shaders.mkdir()
    for stage in ("vs","ps"):shutil.copyfile(modules/(stage+"_fixture.spv"),shaders/(stage+"_fetch.spv"))
    events,labels=fixture()
    packet=a.out/"vertex.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    data=lower.read_bytes();recs=list(struct.iter_unpack("<8I",data[12:]))
    assert [r for r in recs if r[0]==31]==[words(31,1,0,0,3,16,0xff0000ff),words(31,1,0,0,3,64,0xff00ff00)]
    cases=[
        ("wrong_pipeline","pipeline",words(6,1,4),"vertex graphics pipeline/root required"),
        ("wrong_root","root2",words(9,1,1),"vertex graphics pipeline/root required"),
        ("wrong_state","geo_vertex",words(20,1,3,DST,SRC),"resource state mismatch"),
        ("offset","draw2",words(51,1,1,0,0,3,82,0xff00ff00),"resource range out of bounds"),
        ("alignment","draw2",words(51,1,1,0,0,3,65,0xff00ff00),"vertex buffer offset alignment"),
        ("non_endpoint","draw2",words(51,1,1,0,0,3,64,0xff008000),"translated fixture color requires endpoints"),
        ("wrong_layout","color",words(42,1,1,0,0,1,3),"image access state mismatch"),
    ]
    # Offset 84 would exceed range without triggering a four-byte alignment
    # guard. Unaligned case may be rejected by the common wire span check.
    cases[3]=("offset","draw2",words(51,1,1,0,0,3,84,0xff00ff00),"resource range out of bounds")
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",shaders,path],name+".log")
        assert r.returncode!=0 and (error in r.stdout or (name=="alignment" and "align" in r.stdout)) and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",shaders,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    assert "V05_VERTEX_FETCH draws=2 stride=16 vertices_per_draw=3" in r.stdout
    assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=80 commands=\d+ logical_bytes=336 physical_allocation_bytes=\d+ pipeline_builds=1 .*validation_errors=0$",r.stdout,re.M)
    mutation=a.out/"mutation";mutation.mkdir()
    shutil.copyfile(shaders/"vs_fetch.spv",mutation/"vs_fetch.spv")
    shutil.copyfile(modules/"ps_wrong.spv",mutation/"ps_fetch.spv")
    r=invoke(["--command-stream",mutation,packet],"mutation.log")
    assert r.returncode!=0 and "backend readback mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_binary_vertex_fetch","software":a.software,
        "checked_bytes":80,"draws":2,"batches":2,"module_sha256":hashes,"negative_controls":len(cases),"mutation_rejected":True,
        "wire_sha256":hashlib.sha256(data).hexdigest()},indent=2)+"\n")
    print("V05 VERTEX FETCH PASS draws=2 buffer_offsets=2 vertex_stride=16 coverage=1 rejected=7 mutation_rejected=1 software="+str(a.software).lower())
if __name__=="__main__":main()
