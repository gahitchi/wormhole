#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Integrated staging path. Device mode requires non-host-visible backing."""
import argparse
import os
import pathlib
import re
import struct
import subprocess

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("device","staged"),required=True)
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    # 3 backing buffers; uploaded nonuniform words wrap at UINT32_MAX.
    # GPU pointer dispatch reads alias+4 at byte 40, writes byte 24 in B,
    # then descriptor dispatch adds 5 across B, and B copies to C.
    # Final reads include untouched guards and nonzero offset.
    records=[
        (1,1,128,0,0,0,0,0),(1,2,128,0,0,0,0,0),(1,3,128,0,0,0,0,0),
        (2,4,1,36,48,0,0,0),(15,4,4,32,0xfffffffc,0,0,0),
        (14,4,4,2,24,32,7,0),(12,2,0,128,0x80008500,0xbf810000,0,0),
        (11,2,16,3,48,64,0,0),
        (20,1,0,128,0,0,0,0),(20,2,0,128,0,0,0,0),
        (20,3,0,128,0,0,0,0),(20,3,48,64,0,0,0,0),
    ]
    wire=a.out/"staging.wh"
    wire.write_bytes(struct.pack("<III",0x57484f4c,1,len(records))+b"".join(struct.pack("<8I",*r) for r in records))
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=a.mode)
    env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
    argv=[str(a.binary.resolve()),"--foundation",str(a.shader_dir.resolve()),str(wire.resolve())]
    r=subprocess.run(argv,env=env,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=90)
    (a.out/"staging.log").write_text(r.stdout)
    print(r.stdout,end="")
    assert r.returncode==0
    paths=re.findall(r"^V02_BUFFER_PATH mode=(\w+) memory_type=(\d+) host_visible=(true|false) mapped=(true|false)$",r.stdout,re.M)
    assert paths and all(x[0]==a.mode and x[3]=="false" for x in paths),paths
    if a.mode=="device":
        assert all(x[2]=="false" for x in paths),paths
    assert f"V02_STAGING mode={a.mode} zero_copied=384 upload_bytes=32 readback_bytes=448 staging_buffer_bytes=608" in r.stdout
    assert "V02_ADDRESS dispatches=1 addressed_buffers=3" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=448 commands=4 logical_bytes=384 physical_allocation_bytes=\d+ pipeline_builds=2 .*validation_errors=0$",r.stdout,re.M)
    # Real byte comparison must reject a valid but incorrect GPU shader.
    mutation=a.out/"mutation";mutation.mkdir()
    src=pathlib.Path(__file__).resolve().parents[2]/"crates/wormhole-vulkan/fixtures/address-add.comp"
    wrong=mutation/"wrong.comp"
    text=src.read_text();assert "+args.delta" in text
    wrong.write_text(text.replace("+args.delta","+args.delta+1u"))
    subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3",str(wrong),"-o",str(mutation/"address-add.comp.spv")],check=True)
    result=subprocess.run([argv[0],"--foundation",str(mutation.resolve()),argv[3]],env=env,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=90)
    (a.out/"mutation.log").write_text(result.stdout)
    assert result.returncode!=0 and "backend readback mismatch" in result.stdout and "FOUNDATION PASS" not in result.stdout
    print(f"V02 STAGING PASS mode={a.mode} upload=32 readback=448 direct_mapping=0 mutation_rejected=1")
if __name__=="__main__":
    main()
