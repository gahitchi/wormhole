#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent RDNA2 vertex/pixel fixture; no guest code or proprietary container."""
import argparse
import json
import pathlib
import sys
import struct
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

def linked_sources():
    # Vertex 0 exports the original SGPR color, vertex 1 flips red,
    # vertex 2 flips green. The flat pixel input must use vertex 0;
    # an accidental smooth interface does not reproduce the oracle.
    vs=SOURCES["vs_fixture"][:-2]+[
        "v_lshlrev_b32 v5, 31, v0",
        "v_ashrrev_i32 v5, 31, v5",
        "v_and_b32 v5, 0x3f800000, v5",
        "v_xor_b32 v5, s0, v5",
        "v_lshlrev_b32 v6, 30, v0",
        "v_ashrrev_i32 v6, 31, v6",
        "v_and_b32 v6, 0x3f800000, v6",
        "v_xor_b32 v6, s1, v6",
        "v_mov_b32 v7, s2","v_mov_b32 v8, s3",
        "exp param0 v5, v6, v7, v8",
        "exp pos0 v1, v2, v3, v4 done","s_endpgm",
    ]
    ps=[f"v_interp_mov_f32 v{i}, p0, attr0.{c}" for i,c in enumerate("xyzw")]
    ps+=["exp mrt0 v0, v1, v2, v3 done vm","s_endpgm"]
    wrong=list(ps);wrong[0]="v_interp_mov_f32 v0, p0, attr0.z"
    return {"vs_fixture":vs,"ps_fixture":ps,"ps_wrong":wrong}

def smooth_sources():
    # Pixel-center gradients from a fullscreen triangle (w=1).
    vs=[x for x in linked_sources()["vs_fixture"] if not x.startswith(("v_xor_b32 v5,","v_xor_b32 v6,"))]
    ps=[]
    for i,c in enumerate("xy",2):
        ps += [f"v_interp_p1_f32 v{i}, v0, attr0.{c}",f"v_interp_p2_f32 v{i}, v1, attr0.{c}"]
    ps+=["v_mov_b32 v4, s2","v_mov_b32 v5, s3","exp mrt0 v2, v3, v4, v5 done vm","s_endpgm"]
    wrong=[x.replace("attr0.x","attr0.y") for x in ps]
    return {"vs_fixture":vs,"ps_fixture":ps,"ps_wrong":wrong}

def fetch_sources():
    # A synthetic driver fetch call, exactly the pinned compiler's ISG1
    # mapping: input register 0 -> v4..v7. No private container data.
    vs=["s_swappc_b64 s[0:1], s[2:3]","exp pos0 v4, v5, v6, v7 done","s_endpgm"]
    return {"vs_fixture":vs,"ps_fixture":SOURCES["ps_fixture"],"ps_wrong":SOURCES["ps_wrong"]}

def fetch_container():
    entry=struct.pack("<6I",0,40,0,0,3,0)+bytes([15,15])+bytes(6)
    payload=struct.pack("<2I",1,8)+entry+b"POSITION\0"
    chunk=b"ISG1"+struct.pack("<I",len(payload))+payload
    return b"DXBC"+bytes(16)+struct.pack("<4I",1,36+len(chunk),1,36)+chunk

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--software",action="store_true")
    p.add_argument("--linked",action="store_true")
    p.add_argument("--smooth",action="store_true")
    p.add_argument("--fetch",action="store_true")
    a=p.parse_args();source,out=a.source.resolve(),a.out.resolve()
    if a.fetch and (a.linked or a.smooth):p.error("--fetch is a separate profile")
    if a.smooth:a.linked=True
    sources=fetch_sources() if a.fetch else smooth_sources() if a.smooth else linked_sources() if a.linked else SOURCES
    require(source!=out and source not in out.parents,"output inside source")
    out.mkdir(parents=True,exist_ok=False)
    upstream=out/"upstream";export(source,upstream)
    root=out/"inputs";root.mkdir();listings=root/"disasm";listings.mkdir();(root/"fspx").mkdir()
    for name,lines in sources.items():
        code=root/(name+".bin");assemble_fixture(lines,32,code)
        decode_binary(upstream,code,32,listings/(name+".s"))
        (root/(name+".dxbc")).write_bytes(fetch_container() if a.fetch and name=="vs_fixture" else b"DXBC"+bytes(28))
        (root/"fspx"/(name+".json")).write_text(json.dumps({"wave32":True}))
    dest=out/"modules"
    args=[sys.executable,"-I",upstream/"tools/rdna2spirv.py",listings,"--out",dest,
          "--wave64-emulate","--wave64-graphics","error","--assembler","python","--pc-tail-ubo"]
    if a.software:args.append("--no-float-controls")
    run(args,out/"compile.log")
    index=json.loads((dest/"index.json").read_text());require(set(index)==set(sources),"unexpected module index")
    records=[]
    for name in sources:
        meta=index[name];mod=dest/(name+".spv");stage=name[:2]
        require("error" not in meta and meta.get("stage")==stage and meta.get("wave64") is False,"incorrect stage or wave")
        require(meta.get("push_constant_bytes")==128 and not meta.get("pc_tail") and meta.get("bindings")==[],"incorrect graphics ABI")
        require(set(meta.get("features",[]))==({"shaderDrawParameters"} if stage=="vs" else set()),"unexpected graphics features")
        allowed={"Shader","DrawParameters","DenormPreserve","SignedZeroInfNanPreserve"}
        require(set(meta["capabilities"])<=allowed,"unexpected graphics capability")
        require(meta.get("inputs",[])==([0] if a.linked and stage=="ps" else [])
                and meta.get("vertex_inputs",[])==([{"location":0,"type":"float"}] if a.fetch and stage=="vs" else [])
                and not meta.get("writes_depth"),"unexpected stage interface")
        require(meta.get("outputs",[])==([0] if stage=="ps" or a.linked else []),"unexpected output locations")
        require(set(meta.get("float_controls",[]))==(set() if a.software else
            {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"}),"incorrect float mode")
        require(meta["src_sha256"]==sha(listings/(name+".s")),"listing identity mismatch")
        run(["spirv-val","--target-env","vulkan1.3",mod],dest/(name+"-validate.log"))
        run(["spirv-dis",mod,"-o",dest/(name+".dis")],dest/(name+"-dis.log"))
        dis=(dest/(name+".dis")).read_text()
        require(("BuiltIn Position" if stage=="vs" else "Location 0") in dis,"export missing")
        if a.linked and stage=="ps":
            flat=any(" Flat" in line and "OpDecorate" in line for line in dis.splitlines())
            require(flat != a.smooth,"wrong interpolation decoration")
        if a.linked and stage=="vs":
            require("Location 0" in dis,"vertex varying missing")
        records.append({"shader":name,"sha256":sha(mod),"code_sha256":sha(root/(name+".bin")),"container_sha256":sha(root/(name+".dxbc")),"metadata":meta})
    (out/"receipt.json").write_text(json.dumps({"scope":"synthetic_binary_graphics","upstream_commit":PIN,"upstream_tree":TREE,
        "software":a.software,"linked":a.linked,"smooth":a.smooth,"fetch":a.fetch,"records":records,"gpu_execution_verified":False},indent=2)+"\n")
    print("V05 GRAPHICS COMPILER PASS binary_modules=2 mutation_modules=1 abi=128 software="+str(a.software).lower()+" linked="+str(a.linked).lower()+" smooth="+str(a.smooth).lower()+" fetch="+str(a.fetch).lower())
if __name__=="__main__":main()
