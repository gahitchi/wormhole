#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare trusted synthetic PSO package from pinned compiler receipt."""
import argparse,hashlib,json,pathlib,struct,subprocess
from qualify_leonida_compiler import PIN,TREE
def container(code,stage):
    # Independent synthetic DXBC wrapper. WHRD is explicitly a Wormhole
    # fixture part, NOT an observed retail graphics container format.
    parts=[b"WHRD"+struct.pack("<I",len(code)+4)+struct.pack("<I",stage)+code]
    return b"DXBC"+bytes(16)+struct.pack("<4I",1,36+sum(map(len,parts)),1,36)+b"".join(parts)
def main():
    p=argparse.ArgumentParser();p.add_argument("--compiler",type=pathlib.Path,required=True);p.add_argument("--out",type=pathlib.Path,required=True);p.add_argument("--software",action="store_true");a=p.parse_args()
    receipt=json.loads((a.compiler/"receipt.json").read_text())
    assert receipt["scope"]=="synthetic_binary_graphics" and receipt["upstream_commit"]==PIN and receipt["upstream_tree"]==TREE
    assert receipt["software"]==a.software and not any(receipt[k] for k in ("linked","smooth","fetch"))
    root=b"DXBC"+bytes(16)+struct.pack("<4I",1,92,1,36)+b"RTS0"+struct.pack("<I",48)+struct.pack("<12I",1,1,24,0,48,0,1,5,36,0,0,4)
    code=[];modules=[];records={r["shader"]:r for r in receipt["records"]}
    for name in ("vs_fixture","ps_fixture"):
        r=records[name];meta=r["metadata"];stage=name[:2]
        assert meta["stage"]==stage and meta["wave64"] is False and meta["push_constant_bytes"]==128 and not meta.get("pc_tail")
        assert meta["bindings"]==[] and not meta.get("inputs") and not meta.get("vertex_inputs") and not meta.get("writes_depth")
        assert meta.get("outputs",[])==([0] if stage=="ps" else [])
        assert set(meta.get("features",[]))==({"shaderDrawParameters"} if stage=="vs" else set())
        assert set(meta.get("float_controls",[]))==(set() if a.software else {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"})
        c=(a.compiler/"inputs"/(name+".bin")).read_bytes();m=a.compiler/"modules"/(name+".spv");data=m.read_bytes()
        assert hashlib.sha256(c).hexdigest()==r["code_sha256"] and hashlib.sha256(data).hexdigest()==r["sha256"]
        assert 0<len(c)<=1048576 and 0<len(data)<=1048576
        subprocess.run(["spirv-val","--target-env","vulkan1.3",str(m)],check=True)
        code.append(c);modules.append(data)
    a.out.mkdir(parents=True,exist_ok=False);(a.out/"pso-library").mkdir()
    parts=[root,container(code[0],1),container(code[1],0),*modules]
    package=b"WHPSO1\0\0"+struct.pack("<5I",*(len(x) for x in parts))+b"".join(parts)
    (a.out/"pso-library"/"fixture.whpso").write_bytes(package)
    for name,data in zip(("root.guest","vs.guest","ps.guest"),parts):(a.out/name).write_bytes(data)
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_ps_root_constants","identity":"full_synthetic_dxbc_container","software":a.software,"package_sha256":hashlib.sha256(package).hexdigest(),"compiler":receipt},indent=2)+"\n")
    print("V06I PSO PACKAGE PASS")
if __name__=="__main__":main()
