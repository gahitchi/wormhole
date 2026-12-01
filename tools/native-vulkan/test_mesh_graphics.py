#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Actual native mesh draw, output counts, persistent readback and mutation."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import struct
import subprocess
from test_command_gpu import words,pack
from test_translated_graphics import fixture as graphics_fixture,expected_wire as graphics_wire,pair
from qualify_leonida_compiler import PIN,TREE,sha

def fixture():
    e,labels=graphics_fixture()
    e[labels["pipeline"]]=words(6,1,11)
    for name in ("red","green","blue"):e[labels[name]]=words(53,*e[labels[name]][1:])
    return e,labels

def expected_wire():
    data=graphics_wire()
    r=[words(33,*x[1:]) if x[0]==30 else x for x in struct.iter_unpack("<8I",data[12:])]
    return pack(0x57484f4c,r)

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--compiler",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="device")
    p.add_argument("--lower-only",action="store_true")
    p.add_argument("--software",action="store_true")
    p.add_argument("--allow-known-llvmpipe-abort",action="store_true")
    a=p.parse_args();a.out.mkdir(parents=True,exist_ok=False)
    assert not a.allow_known_llvmpipe_abort or a.software
    root=a.compiler.resolve();modules=root/"modules"
    receipt=json.loads((root/"receipt.json").read_text())
    assert receipt["scope"]=="synthetic_binary_mesh_graphics" and receipt["upstream_commit"]==PIN and receipt["upstream_tree"]==TREE
    assert receipt.get("software",False) is a.software
    assert {r["shader"] for r in receipt["records"]}=={"ms_fixture","ps_mesh","ps_wrong"}
    hashes={}
    for r in receipt["records"]:
        name=r["shader"];meta=r["metadata"];mod=modules/(name+".spv")
        assert sha(mod)==r["sha256"] and sha(root/"inputs"/(name+".bin"))==r["code_sha256"]
        assert sha(root/"inputs"/(name+".dxbc"))==r["container_sha256"]
        assert sha(root/"inputs/disasm"/(name+".s"))==meta["src_sha256"]
        assert meta["stage"]==name[:2] and meta["wave64"] is name.startswith("ms")
        assert meta["push_constant_bytes"]==128 and meta["bindings"]==[] and not meta.get("pc_tail")
        assert set(meta.get("float_controls",[]))==(set() if a.software else
            {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"})
        if name.startswith("ms"):
            assert meta["local_size"]==[64,1,1] and meta["max_vertices"]==3 and meta["max_primitives"]==1
            assert meta["wave64_exchange"]=="workgroup" and meta.get("lds_bytes")==568
        subprocess.run(["spirv-val","--target-env","vulkan1.3",str(mod)],check=True)
        hashes[name]=r["sha256"]
    events,labels=fixture()
    packet=a.out/"mesh.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    assert lower.read_bytes()==expected_wire(),"independent mesh lowering mismatch"
    cases=[
        ("wrong_pipeline","pipeline",words(6,1,4),"mesh graphics pipeline/root required"),
        ("wrong_root","root2",words(9,1,1),"mesh graphics pipeline/root required"),
        ("non_endpoint","red",words(53,1,1,0,0,0xff00007f,0,pair(4,4)),"translated fixture color requires endpoints"),
        ("scissor","blue",words(53,1,1,0,0,0xffff0000,pair(3,0),pair(2,2)),"scissor rectangle out of bounds"),
        ("wrong_layout","color",words(42,1,1,0,0,1,3),"image access state mismatch"),
    ]
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",modules,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    result={"scope":"synthetic_binary_mesh_execution","software":a.software,"module_sha256":hashes,"negative_controls":len(cases),
            "wire_sha256":hashlib.sha256(lower.read_bytes()).hexdigest(),"gpu_execution_verified":False}
    if not a.lower_only:
        r=invoke(["--command-stream",modules,packet],"gpu.log")
        print(r.stdout,end="")
        if (a.allow_known_llvmpipe_abort and r.returncode==-6 and
            "selected=llvmpipe (LLVM 20.1.2" in r.stdout and
            "LLVM ERROR: Cannot emit physreg copy instruction" in r.stdout and
            "V05_MESH_LIMITS" in r.stdout and "V05_GRAPHICS_LINK" in r.stdout and
            "FOUNDATION PASS" not in r.stdout):
            result.update(status="blocked",blocker="llvmpipe LLVM 20.1.2 pipeline compiler abort",returncode=r.returncode)
            (a.out/"receipt.json").write_text(json.dumps(result,indent=2)+"\n")
            print("V05 MESH GPU BLOCKED driver=llvmpipe-LLVM-20.1.2 gpu_execution_verified=false")
            return
        assert r.returncode==0
        assert "V05_MESH_GRAPHICS draws=3 groups_per_draw=1 local_size=64 max_vertices=3 max_primitives=1" in r.stdout
        assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
        assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=80 commands=13 logical_bytes=208 physical_allocation_bytes=\d+ pipeline_builds=1 .*validation_errors=0$",r.stdout,re.M)
        mutation=a.out/"mutation";mutation.mkdir()
        shutil.copyfile(modules/"ms_fixture.spv",mutation/"ms_fixture.spv")
        shutil.copyfile(modules/"ps_wrong.spv",mutation/"ps_mesh.spv")
        r=invoke(["--command-stream",mutation,packet],"mutation.log")
        assert r.returncode!=0 and "backend readback mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
        result.update(gpu_execution_verified=True,checked_bytes=80,draws=3,batches=2,mutation_rejected=True)
        print("V05 MESH GRAPHICS PASS wave64_emulated=1 draws=3 vertices=3 primitives=1 rejected=5 mutation_rejected=1 software="+str(a.software).lower())
    else:print("V05 MESH LOWER PASS draws=3 rejected=5 gpu_execution_verified=false")
    (a.out/"receipt.json").write_text(json.dumps(result,indent=2)+"\n")
if __name__=="__main__":main()
