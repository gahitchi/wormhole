#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent BC1/BC3 block fixtures, partial edge blocks, pitched copies."""
import argparse
import hashlib
import json
import os
import pathlib
import re
import subprocess
from test_command_gpu import words, pack

def fixture():
    r=[];labels={}
    def add(name,*v):
        labels[name]=len(r);r.append(words(*v))
    add("src",1,1,256);add("dst",1,2,320)
    add("bc1",5,1,7,5,2,1,2);add("bc3",5,2,4,4,1,1,3)
    add("rgba1",5,3,7,5,1,1);add("rgba2",5,4,4,4,1,1);add("rgba3",5,5,3,2,1,1)
    add("zero",10,1,0,256,0);add("guards",10,2,0,320,0xdeadbeef)
    # BC1 7x5: two block columns, two block rows, 8-byte row padding.
    # Red/blue alternating, solid green, transparent, solid white.
    blocks=[(0,0x001ff800,0x44444444),(8,0x000007e0,0),
            (24,0xffff0000,0xffffffff),(32,0x0000ffff,0),
            (48,0x001ff800,0x55555555)]
    for i,(offset,colors,indices) in enumerate(blocks):
        add(f"colors{i}",10,1,offset,4,colors)
        add(f"indices{i}",10,1,offset+4,4,indices)
    # BC3: exact alpha endpoints 255/0, alternating per texel (0,1).
    # color endpoint red/blue, same alternating indices.
    alpha=sum((i%2)<<(3*i) for i in range(16))
    add("bc3alpha0",10,1,64,4,0xff|((alpha&0xffff)<<16))
    add("bc3alpha1",10,1,68,4,alpha>>16)
    add("bc3color",10,1,72,4,0x001ff800)
    add("bc3index",10,1,76,4,0x44444444)
    for name,id,mip,offset,pitch in [("edge",1,0,0,24),("small",1,1,48,0),("alpha",2,0,64,0)]:
        add(name+"init",22,id,mip,0,0,1)
        add(name+"upload",23,id,mip,0,1,offset,pitch)
        add(name+"sampled",22,id,mip,0,1,4)
    for id in (3,4,5):
        add(f"init{id}",22,id,0,0,0,1)
        add(f"upload{id}",23,id,0,0,1,96,0)
        add(f"color{id}",22,id,0,0,1,2)
    add("submit1",17);add("wait",18)
    add("sample1",27,1,0,0,3,0,0)
    add("sample2",27,2,0,0,4,0,0)
    add("sample3",27,1,1,0,5,0,0)
    for name,id,mip,state,offset,pitch in [
        ("raw1",1,0,4,0,24),("rawmip",1,1,4,48,0),("raw3",2,0,4,64,0),
        ("pixels1",3,0,2,80,0),("pixels2",4,0,2,224,0),("pixels3",5,0,2,288,0)]:
        add(name+"state",22,id,mip,0,state,3)
        add(name,25,id,mip,0,2,offset,pitch)
    add("submit2",17);add("read",20,2,0,320)
    return r,labels

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),default="staged")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    records,labels=fixture()
    packet=a.out/"bc.wh";packet.write_bytes(pack(0x57484f4c,records))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode);env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    exe=str(a.binary.resolve())
    def invoke(path,log):
        r=subprocess.run([exe,"--foundation",str(a.shader_dir),str(path)],env=env,
                         stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/log).write_text(r.stdout);return r
    cases=[
        ("pitch","edgeupload",words(23,1,0,0,1,0,20),"invalid image row pitch"),
        ("offset","edgeupload",words(23,1,0,0,1,4,24),"image block offset alignment"),
        ("alpha_offset","alphaupload",words(23,2,0,0,1,72,0),"image block offset alignment"),
        ("bad_color","edgesampled",words(22,1,0,0,1,2),"format is not a supported render target"),
        ("bad_mip","smallinit",words(22,1,2,0,0,1),"image subresource out of range"),
        ("wrong_copy_format","sample2",words(26,2,0,0,4,0,0),"image access state mismatch"),
    ]
    for name,label,replacement,error in cases:
        bad=list(records);bad[labels[label]]=replacement
        path=a.out/(name+".wh");path.write_bytes(pack(0x57484f4c,bad))
        r=invoke(path,name+".log")
        assert r.returncode!=0 and error in r.stdout and "selected=" not in r.stdout,(name,r.stdout)
    r=invoke(packet,"gpu.log")
    print(r.stdout,end="");assert r.returncode==0
    assert "V05_SAMPLING draws=3 source_views=3 target_views=3 descriptor_sets=3 sampler_count=1" in r.stdout
    assert "V05_PERSISTENT images=5 subresources=6 batches=2 image_bytes=284" in r.stdout
    assert "V04_QUEUE_SUBMITS batches=2 timeline_start=1 timeline_end=3 host_waits=1 translated_dispatches=0" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=320 commands=\d+ logical_bytes=860 physical_allocation_bytes=\d+ pipeline_builds=1 .*validation_errors=0$",r.stdout,re.M)
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_bc1_bc3","checked_bytes":320,"edge_extent":[7,5],
         "small_mip":[3,2],"negative_controls":len(cases),"packet_sha256":hashlib.sha256(packet.read_bytes()).hexdigest()},indent=2)+"\n")
    print("V05 BC PASS bc1=1 bc3=1 edge_blocks=1 small_mip=1 pitched_blocks=1 alpha=1 readback_bytes=320 rejected=6")
if __name__=="__main__":
    main()
