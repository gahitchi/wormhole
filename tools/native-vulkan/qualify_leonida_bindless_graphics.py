#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Translated fragment-stage sampled-image and sampler-table contract."""
import argparse
import json
import pathlib
import sys
from binary_input import assemble_fixture,decode_binary
from qualify_leonida_compiler import PIN,TREE,export,require,run,sha
from qualify_leonida_graphics import SOURCES

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--software",action="store_true")
    a=p.parse_args();source,out=a.source.resolve(),a.out.resolve()
    require(source!=out and source not in out.parents,"output inside source")
    out.mkdir(parents=True,exist_ok=False)
    upstream=out/"upstream";export(source,upstream)
    root=out/"inputs";root.mkdir();listings=root/"disasm";listings.mkdir();(root/"fspx").mkdir()
    ps=["v_mov_b32 v1, 0xbf800000","v_mov_b32 v2, 0",
        "image_sample_lz v[4:7], v[1:2], s[4:11], s[12:15] dmask:0xf dim:SQ_RSRC_IMG_2D",
        "exp mrt0 v4, v5, v6, v7 done vm","s_endpgm"]
    wrong=list(ps);wrong[-2]="exp mrt0 v6, v5, v4, v7 done vm"
    sources={"vs_bindless":SOURCES["vs_fixture"],"ps_bindless":ps,"ps_wrong":wrong}
    for name,lines in sources.items():
        code=root/(name+".bin");assemble_fixture(lines,32,code);decode_binary(upstream,code,32,listings/(name+".s"))
        (root/(name+".dxbc")).write_bytes(b"DXBC"+bytes(28))
        (root/"fspx"/(name+".json")).write_text(json.dumps({"wave32":True}))
    dest=out/"modules"
    args=[sys.executable,"-I",upstream/"tools/rdna2spirv.py",listings,"--out",dest,"--wave64-emulate",
        "--wave64-graphics","error","--assembler","python","--pc-tail-ubo"]
    if a.software:args.append("--no-float-controls")
    run(args,out/"compile.log")
    index=json.loads((dest/"index.json").read_text());require(set(index)==set(sources),"unexpected module index")
    records=[]
    for name in sources:
        meta=index[name];mod=dest/(name+".spv");stage=name[:2]
        require("error" not in meta and meta.get("stage")==stage and meta.get("wave64") is False,"wrong stage")
        print(f"V05 BINDLESS MODULE {name} capabilities={meta.get('capabilities')}")
        caps={"Shader","DrawParameters"} if stage=="vs" else {"Shader","GroupNonUniform","GroupNonUniformBallot","GroupNonUniformShuffle","RuntimeDescriptorArray","SampledImageArrayDynamicIndexing"}
        if not a.software:caps.update(("DenormPreserve","SignedZeroInfNanPreserve"))
        require(set(meta.get("capabilities",[]))==caps,"unexpected SPIR-V capability contract")
        require(meta.get("push_constant_bytes")==128 and not meta.get("pc_tail"),"wrong graphics ABI")
        require(meta.get("bindings")==([0,1,2] if stage=="ps" else []),"wrong descriptor ABI")
        require(set(meta.get("features",[]))==({"shaderDrawParameters"} if stage=="vs" else
            {"runtimeDescriptorArray","shaderSampledImageArrayDynamicIndexing"}),"unexpected features")
        require(set(meta.get("float_controls",[]))==(set() if a.software else {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"}),"wrong float profile")
        require(meta["src_sha256"]==sha(listings/(name+".s")),"listing identity")
        run(["spirv-val","--target-env","vulkan1.3",mod],dest/(name+"-validate.log"))
        run(["spirv-dis",mod,"-o",dest/(name+".dis")],dest/(name+"-dis.log"))
        if stage=="ps":require("OpImageSampleExplicitLod" in (dest/(name+".dis")).read_text(),"missing sample")
        records.append({"shader":name,"sha256":sha(mod),"code_sha256":sha(root/(name+".bin")),"metadata":meta})
    (out/"receipt.json").write_text(json.dumps({"scope":"synthetic_binary_bindless_graphics","upstream_commit":PIN,"upstream_tree":TREE,
        "records":records,"software":a.software,"gpu_execution_verified":False},indent=2)+"\n")
    print("V05 BINDLESS COMPILER PASS binary_stages=2 bindings=0,1,2 abi=128")
if __name__=="__main__":main()
