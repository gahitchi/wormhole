#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent RDNA2 vertex/pixel fixture; no guest code or proprietary container."""
import argparse
import json
import pathlib
import sys
from binary_input import assemble_fixture,decode_binary
from qualify_leonida_compiler import PIN,TREE,export,require,run,sha

# Integer operations build IEEE finite endpoint bit patterns from VertexID.
# Vertex 0=(-1,-1), 1=(3,-1), 2=(-1,3). Pixel color comes from s0..s3.
SOURCES={
    "vs_fixture": [
        "v_lshlrev_b32 v1, 31, v0",
        "v_ashrrev_i32 v1, 31, v1",
        "v_and_b32 v1, 0xffc00000, v1",
        "v_xor_b32 v1, 0xbf800000, v1",
        "v_lshlrev_b32 v2, 30, v0",
        "v_ashrrev_i32 v2, 31, v2",
        "v_and_b32 v2, 0xffc00000, v2",
        "v_xor_b32 v2, 0xbf800000, v2",
        "v_mov_b32 v3, 0",
        "v_mov_b32 v4, 0x3f800000",
        "exp pos0 v1, v2, v3, v4 done",
        "s_endpgm",
    ],
    "ps_fixture": [
        "v_mov_b32 v0, s0","v_mov_b32 v1, s1","v_mov_b32 v2, s2","v_mov_b32 v3, s3",
        "exp mrt0 v0, v1, v2, v3 done vm","s_endpgm",
    ],
}
SOURCES['ps_wrong']=list(SOURCES['ps_fixture'])
SOURCES['ps_wrong'][0]='v_mov_b32 v0, s2'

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
    for name,lines in SOURCES.items():
        code=root/(name+".bin");assemble_fixture(lines,32,code)
        decode_binary(upstream,code,32,listings/(name+".s"))
        (root/(name+".dxbc")).write_bytes(b"DXBC"+bytes(28))
        (root/"fspx"/(name+".json")).write_text(json.dumps({"wave32":True}))
    dest=out/"modules"
    args=[sys.executable,"-I",upstream/"tools/rdna2spirv.py",listings,"--out",dest,
          "--wave64-emulate","--wave64-graphics","error","--assembler","python","--pc-tail-ubo"]
    if a.software:args.append("--no-float-controls")
    run(args,out/"compile.log")
    index=json.loads((dest/"index.json").read_text());require(set(index)==set(SOURCES),"unexpected module index")
    records=[]
    for name in SOURCES:
        meta=index[name];mod=dest/(name+".spv");stage=name[:2]
        require("error" not in meta and meta.get("stage")==stage and meta.get("wave64") is False,"incorrect stage or wave")
        require(meta.get("push_constant_bytes")==128 and not meta.get("pc_tail") and meta.get("bindings")==[],"incorrect graphics ABI")
        require(set(meta.get("features",[]))==({"shaderDrawParameters"} if stage=="vs" else set()),"unexpected graphics features")
        allowed={"Shader","DrawParameters","DenormPreserve","SignedZeroInfNanPreserve"}
        require(set(meta["capabilities"])<=allowed,"unexpected graphics capability")
        require(not meta.get("inputs") and not meta.get("vertex_inputs") and not meta.get("writes_depth"),"unexpected stage interface")
        require(set(meta.get("float_controls",[]))==(set() if a.software else
            {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"}),"incorrect float mode")
        require(meta["src_sha256"]==sha(listings/(name+".s")),"listing identity mismatch")
        run(["spirv-val","--target-env","vulkan1.3",mod],dest/(name+"-validate.log"))
        run(["spirv-dis",mod,"-o",dest/(name+".dis")],dest/(name+"-dis.log"))
        dis=(dest/(name+".dis")).read_text()
        require(("BuiltIn Position" if stage=="vs" else "Location 0") in dis,"export missing")
        records.append({"shader":name,"sha256":sha(mod),"code_sha256":sha(root/(name+".bin")),"metadata":meta})
    (out/"receipt.json").write_text(json.dumps({"scope":"synthetic_binary_graphics","upstream_commit":PIN,"upstream_tree":TREE,
        "software":a.software,"records":records,"gpu_execution_verified":False},indent=2)+"\n")
    print("V05 GRAPHICS COMPILER PASS binary_modules=2 mutation_modules=1 abi=128 software="+str(a.software).lower())
if __name__=="__main__":main()
