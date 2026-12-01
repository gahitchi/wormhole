#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent RDNA2 NGG mesh export and PSV0 contract."""
import argparse
import json
import pathlib
import struct
import sys
from binary_input import assemble_fixture,decode_binary
from qualify_leonida_compiler import PIN,TREE,export,require,run,sha
from qualify_leonida_graphics import SOURCES

def mesh_container():
    r=bytearray(48)
    struct.pack_into("<HH",r,12,3,1)
    r[24]=13;r[27]=2
    struct.pack_into("<III",r,36,64,1,1)
    payload=struct.pack("<I",len(r))+r
    chunk=b"PSV0"+struct.pack("<I",len(payload))+payload
    return b"DXBC"+bytes(16)+struct.pack("<4I",1,36+len(chunk),1,36)+chunk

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
    # All lanes calculate positions; pinned epilogue writes only the first
    # three vertices and the first primitive (counts from m0).
    mesh=["s_mov_b32 m0, 0x1003","s_sendmsg sendmsg(MSG_GS_ALLOC_REQ)"]
    mesh += [x.replace(", v0",", v5") for x in SOURCES["vs_fixture"][:-2]]
    mesh += ["exp pos0 v1, v2, v3, v4","v_mov_b32 v6, 0x00200400",
             "exp prim v6, off, off, off done","s_endpgm"]
    sources={"ms_fixture":mesh,"ps_mesh":SOURCES["ps_fixture"],"ps_wrong":SOURCES["ps_wrong"]}
    for name,lines in sources.items():
        wave=64 if name.startswith("ms") else 32
        code=root/(name+".bin");assemble_fixture(lines,wave,code);decode_binary(upstream,code,wave,listings/(name+".s"))
        (root/(name+".dxbc")).write_bytes(mesh_container() if wave==64 else b"DXBC"+bytes(28))
        (root/"fspx"/(name+".json")).write_text(json.dumps({"wave32":wave==32}))
    dest=out/"modules"
    args=[sys.executable,"-I",upstream/"tools/rdna2spirv.py",listings,"--out",dest,"--wave64-emulate",
        "--wave64-graphics","error","--assembler","python","--pc-tail-ubo"]
    if a.software:args.append("--no-float-controls")
    run(args,out/"compile.log")
    index=json.loads((dest/"index.json").read_text());require(set(index)==set(sources),"unexpected module index")
    records=[]
    for name in sources:
        meta=index[name];mod=dest/(name+".spv");stage=name[:2]
        require("error" not in meta and meta.get("stage")==stage and meta.get("wave64") is (stage=="ms"),"wrong stage")
        require(meta.get("push_constant_bytes")==128 and not meta.get("pc_tail") and meta.get("bindings")==[],"wrong mesh ABI")
        require(set(meta.get("features",[]))==({"meshShader"} if stage=="ms" else set()),"unexpected features")
        require(set(meta.get("float_controls",[]))==(set() if a.software else {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"}),"wrong float profile")
        require(meta["src_sha256"]==sha(listings/(name+".s")),"listing identity")
        if stage=="ms":
            require(meta.get("local_size")==[64,1,1] and meta.get("max_vertices")==3 and meta.get("max_primitives")==1
                and meta.get("wave64_exchange")=="workgroup" and meta.get("lds_bytes")==568,f"wrong mesh limits: {meta}")
        run(["spirv-val","--target-env","vulkan1.3",mod],dest/(name+"-validate.log"))
        run(["spirv-dis",mod,"-o",dest/(name+".dis")],dest/(name+"-dis.log"))
        if stage=="ms":
            dis=(dest/(name+".dis")).read_text()
            require(all(x in dis for x in ("OpSetMeshOutputsEXT","PrimitiveTriangleIndicesEXT","OutputTrianglesEXT")),"missing mesh export")
        records.append({"shader":name,"sha256":sha(mod),"code_sha256":sha(root/(name+".bin")),
            "container_sha256":sha(root/(name+".dxbc")),"metadata":meta})
    (out/"receipt.json").write_text(json.dumps({"scope":"synthetic_binary_mesh_graphics","upstream_commit":PIN,"upstream_tree":TREE,
        "software":a.software,"records":records,"gpu_execution_verified":False},indent=2)+"\n")
    print("V05 MESH COMPILER PASS wave64_emulated=1 local_size=64 vertices=3 primitives=1")
if __name__=="__main__":main()
