#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Actual translated graphics across submits with SGPR snapshots and mutation."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
from test_command_gpu import words,pack,COMMON,DST,SRC
from qualify_leonida_compiler import PIN,TREE,sha

def pair(x,y):return x|(y<<16)

def fixture(smooth=False):
    e=[];labels={}
    def add(name,*v):
        labels[name]=len(e);e.append(words(*v))
    add("src",1,1,64);add("dst",1,2,80);add("image",41,1,4,4,1,1)
    add("allocator",3,1);add("list",4,1,1);add("pipeline",6,1,8,int(smooth));add("fence",8,1)
    add("src_dst",20,1,1,COMMON,DST);add("fill",23,1,1,0,64,0xff000000)
    add("src_src",20,1,1,DST,SRC);add("dst_dst",20,1,2,COMMON,DST)
    add("guard",23,1,2,0,80,0xdeadbeef)
    add("init",42,1,1,0,0,0,1);add("upload",43,1,1,0,0,1,0);add("color",42,1,1,0,0,1,2)
    add("root",9,1,2);add("bind",10,1,1)
    add("red",50,1,1,0,0,0xff0000ff,pair(0,0),pair(4,4))
    add("green",50,1,1,0,0,0xff00ff00,pair(1,1),pair(2,2))
    add("close1",30,1);add("execute1",31,1);add("signal",32,1,1,0);add("wait",34,1,1,0)
    add("reset_a",35,1);add("reset_l",36,1,1)
    add("root2",9,1,2);add("bind2",10,1,1)
    add("blue",50,1,1,0,0,0xffff0000,pair(2,0),pair(2,2))
    add("readstate",42,1,1,0,0,2,3);add("readimage",45,1,1,0,0,2,8)
    add("close2",30,1);add("execute2",31,1);add("readback",40,2,0,80)
    return e,labels

def expected_wire(smooth=False):
    return pack(0x57484f4c,[
        words(1,1,64),words(1,2,80),words(5,1,4,4,1,1),
        words(16,1,0,64),words(10,1,0,64,0xff000000),words(16,1,0,64),
        words(16,2,0,80),words(10,2,0,80,0xdeadbeef),
        words(22,1,0,0,0,1),words(23,1,0,0,1,0),words(22,1,0,0,1,2),
        words(30,1,0,0,0xff0000ff,pair(0,0),pair(4,4),int(smooth)),
        words(30,1,0,0,0xff00ff00,pair(1,1),pair(2,2),int(smooth)),words(17),words(18),
        words(30,1,0,0,0xffff0000,pair(2,0),pair(2,2),int(smooth)),
        words(22,1,0,0,2,3),words(25,1,0,0,2,8),words(17),words(20,2,0,80)])

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--compiler",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    p.add_argument("--software",action="store_true")
    p.add_argument("--linked",action="store_true")
    p.add_argument("--smooth",action="store_true")
    p.add_argument("--unlinked-compiler",type=pathlib.Path)
    a=p.parse_args()
    if a.smooth:a.linked=True
    a.out.mkdir(parents=True,exist_ok=False)
    root=a.compiler.resolve();modules=root/"modules"
    receipt=json.loads((root/"receipt.json").read_text())
    assert receipt["scope"]=="synthetic_binary_graphics" and receipt["upstream_commit"]==PIN and receipt["upstream_tree"]==TREE
    assert receipt["software"] is a.software and receipt.get("linked",False) is a.linked
    assert receipt.get("smooth",False) is a.smooth
    assert not a.linked or a.unlinked_compiler is not None
    assert {r["shader"] for r in receipt["records"]}=={"vs_fixture","ps_fixture","ps_wrong"}
    hashes={}
    for r in receipt["records"]:
        name=r["shader"];meta=r["metadata"];mod=modules/(name+".spv")
        assert sha(mod)==r["sha256"] and sha(root/"inputs"/(name+".bin"))==r["code_sha256"]
        assert sha(root/"inputs/disasm"/(name+".s"))==meta["src_sha256"]
        assert meta["stage"]==name[:2] and meta["wave64"] is False
        assert meta.get("inputs",[])==([0] if a.linked and name.startswith("ps") else [])
        assert meta.get("outputs",[])==([0] if a.linked or name.startswith("ps") else [])
        assert meta["push_constant_bytes"]==128 and meta["bindings"]==[] and not meta.get("pc_tail")
        assert set(meta["capabilities"])<={"Shader","DrawParameters","DenormPreserve","SignedZeroInfNanPreserve"}
        assert set(meta["float_controls"] if "float_controls" in meta else [])==(set() if a.software else
            {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"})
        subprocess.run(["spirv-val","--target-env","vulkan1.3",str(mod)],check=True)
        hashes[name]=r["sha256"]
    events,labels=fixture(a.smooth)
    if a.smooth:
        profile=a.out/"smooth-modules";profile.mkdir()
        for stage in ("vs","ps"):shutil.copyfile(modules/(stage+"_fixture.spv"),profile/(stage+"_smooth.spv"))
        execution_modules=profile
    else:execution_modules=modules
    vertex_name="vs_smooth.spv" if a.smooth else "vs_fixture.spv"
    pixel_name="ps_smooth.spv" if a.smooth else "ps_fixture.spv"
    packet=a.out/"graphics.bin";packet.write_bytes(pack(0x5748434c,events))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(args,log):
        r=subprocess.run([exe,*map(str,args)],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    lower=a.out/"lowered.wh"
    r=invoke(["--lower-command-stream",packet,lower],"lower.log")
    print(r.stdout,end="");assert r.returncode==0
    assert lower.read_bytes()==expected_wire(a.smooth),"independent translated graphics lowering mismatch"
    cases=[
        ("wrong_pipeline","pipeline",words(6,1,4),"translated graphics pipeline/root required"),
        ("wrong_root","root2",words(9,1,1),"translated graphics pipeline/root required"),
        ("non_endpoint","red",words(50,1,1,0,0,0xff00007f,0,pair(4,4)),"translated fixture color requires endpoints"),
        ("scissor","blue",words(50,1,1,0,0,0xffff0000,pair(3,0),pair(2,2)),"scissor rectangle out of bounds"),
        ("wrong_layout","color",words(42,1,1,0,0,1,3),"image access state mismatch"),
    ]
    for name,label,replacement,error in cases:
        bad=list(events);bad[labels[label]]=replacement
        path=a.out/(name+".bin");path.write_bytes(pack(0x5748434c,bad))
        r=invoke(["--command-stream",execution_modules,path],name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(["--command-stream",execution_modules,packet],"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    assert f"V05_GRAPHICS_LINK locations={int(a.linked)} flat={int(a.linked and not a.smooth)}" in r.stdout
    assert "V05_TRANSLATED_GRAPHICS draws=3 pipeline_variants=1 target_views=1 pc_bytes=128" in r.stdout
    assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=80 commands=13 logical_bytes=208 physical_allocation_bytes=\d+ pipeline_builds=1 .*validation_errors=0$",r.stdout,re.M)
    mutation=a.out/"mutation";mutation.mkdir()
    shutil.copyfile(modules/"vs_fixture.spv",mutation/vertex_name)
    shutil.copyfile(modules/"ps_wrong.spv",mutation/pixel_name)
    r=invoke(["--command-stream",mutation,packet],"mutation.log")
    assert r.returncode!=0 and "backend readback mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
    if a.linked:
        mismatch=a.out/"mismatch";mismatch.mkdir()
        original=json.loads((a.unlinked_compiler/"receipt.json").read_text())
        assert original["software"] is a.software and not original.get("linked",False)
        assert original["upstream_commit"]==PIN and original["upstream_tree"]==TREE
        vs=a.unlinked_compiler/"modules/vs_fixture.spv"
        assert sha(vs)==next(r["sha256"] for r in original["records"] if r["shader"]=="vs_fixture")
        shutil.copyfile(vs,mismatch/vertex_name)
        shutil.copyfile(modules/"ps_fixture.spv",mismatch/pixel_name)
        r=invoke(["--command-stream",mismatch,packet],"mismatch.log")
        assert r.returncode!=0 and "translated graphics location mismatch" in r.stdout and "FOUNDATION PASS" not in r.stdout,r.stdout
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_binary_graphics_execution","software":a.software,
        "linked":a.linked,"smooth":a.smooth,"interface_mismatch_rejected":a.linked,
        "checked_bytes":80,"draws":3,"batches":2,"module_sha256":hashes,"negative_controls":len(cases),"mutation_rejected":True,
        "wire_sha256":hashlib.sha256(lower.read_bytes()).hexdigest()},indent=2)+"\n")
    print("V05 TRANSLATED GRAPHICS PASS binary_stages=2 draws=3 batches=2 pc_bytes=128 rejected=5 mutation_rejected=1 software="+str(a.software).lower())
    if a.smooth:print("V05 SMOOTH LINK PASS varying_locations=1 gradient=1 mismatch_rejected=1")
    elif a.linked:print("V05 FLAT LINK PASS varying_locations=1 distinct_vertices=3 mismatch_rejected=1")
if __name__=="__main__":main()
