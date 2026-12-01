#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Compile an independent sampler lookup listing with the pinned compiler."""
import argparse
import json
import pathlib
import sys
from qualify_leonida_compiler import PIN,TREE,export,require,run,sha

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--source",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    a=p.parse_args()
    source,out=a.source.resolve(),a.out.resolve()
    require(source!=out and source not in out.parents,"output inside source")
    out.mkdir(parents=True,exist_ok=False)
    upstream=out/"upstream"
    export(source,upstream)
    root=out/"inputs";root.mkdir()
    listings=root/"disasm";listings.mkdir()
    (root/"fspx").mkdir()
    name="cs_sampler32"
    listing=listings/(name+".s")
    lines=["v_lshlrev_b32 v3, 2, v0","v_mov_b32 v1, 0xbf800000","v_mov_b32 v2, 0x3f000000",
           "image_sample_lz v4, v[1:2], s[4:11], s[12:15] dmask:0x1 dim:SQ_RSRC_IMG_2D",
           "global_store_dword v3, v4, s[0:1]","s_endpgm"]
    listing.write_text("; "+name+"\n"+"".join("\t"+x+"\n" for x in lines))
    (root/"fspx"/(name+".json")).write_text(json.dumps({"rsrc2":32,"threads":[32,1,1],"wave32":True}))
    (root/(name+".dxbc")).write_bytes(b"DXBC"+bytes(28))
    dest=out/"full"
    run([sys.executable,"-I",upstream/"tools/rdna2spirv.py",listings,"--out",dest,
         "--wave64-emulate","--wave64-graphics","error","--assembler","python"],out/"compile.log")
    index=json.loads((dest/"index.json").read_text())
    require(set(index)=={name},"unexpected compiler index")
    meta=index[name];module=dest/(name+".spv")
    require("error" not in meta and meta.get("stage")=="cs" and meta.get("wave64") is False
            and meta.get("local_size")==[32,1,1] and meta.get("user_sgprs")==16
            and meta.get("subgroup_size")==32,"incorrect shader stage/ABI")
    require(meta.get("bindings")==[0,1,2] and meta.get("push_constant_bytes")==144,"incorrect descriptor ABI")
    require(set(meta.get("features",[]))=={"bufferDeviceAddress","shaderInt64","runtimeDescriptorArray","shaderSampledImageArrayDynamicIndexing"},"unexpected feature requirements")
    require(set(meta.get("float_controls",[]))=={"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"},"incorrect float profile")
    require(meta.get("src_sha256")==sha(listing),"source identity mismatch")
    run(["spirv-val","--target-env","vulkan1.3",module],dest/"validate.log")
    run(["spirv-dis",module,"-o",dest/"image.dis"],dest/"dis.log")
    require("OpImageSampleExplicitLod" in (dest/"image.dis").read_text(),"sampling instruction not emitted")
    receipt={"scope":"synthetic_translated_sampler","upstream_commit":PIN,"upstream_tree":TREE,
             "sha256":sha(module),"metadata":meta,"gpu_execution_verified":False}
    (out/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("V03 SAMPLER COMPILER PASS bindings=0,1,2 gpu_execution_verified=false")
if __name__=="__main__":
    main()
