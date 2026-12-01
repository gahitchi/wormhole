#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""V02C real physical-storage-buffer load/store with guards and alias offsets."""
import argparse
import pathlib
import re
import struct
import subprocess

def packet(records):
    return struct.pack("<III",0x57484f4c,1,len(records))+b"".join(struct.pack("<8I",*r) for r in records)

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    # Alias offset 36 and relative offset 4 -> physical buffer byte 40.
    # Write into a different buffer, then non-overlapping range of same backing.
    topology=[(1,1,128,0,0,0,0,0),(1,2,128,0,0,0,0,0),
              (2,3,1,36,48,0,0,0),(2,4,2,20,48,0,0,0)]
    work=[(10,1,0,128,0xdeadbeef,0,0,0),(10,3,4,32,0xffffffff,0,0,0),
          (14,3,4,4,4,32,2,0),(14,4,4,1,96,32,7,0)]
    reads=[(20,1,0,128,0,0,0,0),(20,2,0,128,0,0,0,0)]
    def run(name,records,shaders):
        wire=a.out/(name+".wh");wire.write_bytes(packet(records))
        r=subprocess.run([str(a.binary.resolve()),"--foundation",str(shaders.resolve()),str(wire.resolve())],
                         text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=90)
        (a.out/(name+".log")).write_text(r.stdout)
        return r
    r=run("positive",topology+work+reads,a.shader_dir)
    print(r.stdout,end="")
    assert r.returncode==0
    assert "V02_ADDRESS dispatches=2 addressed_buffers=2" in r.stdout
    assert re.search(r"^FOUNDATION PASS scope=synthetic readback_bytes=256 commands=4 logical_bytes=256 physical_allocation_bytes=\d+ pipeline_builds=1 .*validation_errors=0$",r.stdout,re.M)
    bad=run("overlap",topology+[(14,3,4,1,44,32,2,0)]+reads,a.shader_dir)
    assert bad.returncode!=0 and "overlapping address dispatch" in bad.stdout and "FOUNDATION PASS" not in bad.stdout
    # Compile a valid but semantically incorrect shader. The real readback must reject it.
    mutation=a.out/"mutation";mutation.mkdir()
    source=pathlib.Path(__file__).resolve().parents[2]/"crates/wormhole-vulkan/fixtures/address-add.comp"
    mutated=mutation/"wrong.comp"
    text=source.read_text()
    assert "+args.delta" in text
    mutated.write_text(text.replace("+args.delta","+args.delta+1u"))
    subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3",str(mutated),"-o",str(mutation/"address-add.comp.spv")],check=True)
    wrong=run("mutation",topology+work+reads,mutation)
    assert wrong.returncode!=0 and "backend readback mismatch" in wrong.stdout and "FOUNDATION PASS" not in wrong.stdout
    print("V02 ADDRESS PASS physical_load_store=2 alias_offset=1 overlap_rejected=1 mutation_rejected=1")
if __name__=="__main__":
    main()
