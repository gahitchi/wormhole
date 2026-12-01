#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare exact bounded compute fixture identity from a pinned binary receipt."""
import argparse,hashlib,json,pathlib,struct,subprocess
from qualify_leonida_compiler import PIN,TREE
from prepare_pso_library import container
def main():
    p=argparse.ArgumentParser();p.add_argument("--compiler",type=pathlib.Path,required=True);p.add_argument("--out",type=pathlib.Path,required=True);p.add_argument("--software",action="store_true");a=p.parse_args()
    receipt=json.loads((a.compiler/"receipt.json").read_text())
    assert receipt["upstream_commit"]==PIN and receipt["upstream_tree"]==TREE and receipt["input_kind"]=="rdna2_binary" and receipt["software_integer"]==a.software
    r=next(r for r in receipt["records"] if r["shader"]=="cs_wave64" and r["mode"]=="tail")
    m=r["metadata"];assert m["wave64"] and m["local_size"]==[64,1,1] and m["user_sgprs"]==2 and m["pc_tail"]=={"set":1,"binding":0,"bytes":16} and m["bindings"]==[] and r["expected_words"]==[40]*64
    code=(a.compiler/"inputs/cs_wave64.bin").read_bytes();spv=a.compiler/"tail/cs_wave64.spv";module=spv.read_bytes()
    assert hashlib.sha256(code).hexdigest()==r["code_sha256"] and hashlib.sha256(module).hexdigest()==r["sha256"]
    assert 0<len(code)<=1048576 and 0<len(module)<=1048576
    subprocess.run(["spirv-val","--target-env","vulkan1.3",str(spv)],check=True)
    root=b"DXBC"+bytes(16)+struct.pack("<4I",1,88,1,36)+b"RTS0"+struct.pack("<I",44)+struct.pack("<11I",1,1,24,0,44,0,4,0,36,0,0)
    guest=container(code,5);parts=[root,guest,module]
    a.out.mkdir(parents=True,exist_ok=False)
    package=b"WHCPSO1\0"+struct.pack("<3I",*(len(x) for x in parts))+b"".join(parts)
    (a.out/"compute.whcso").write_bytes(package);(a.out/"root.guest").write_bytes(root);(a.out/"cs.guest").write_bytes(guest)
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_wave64_root_uav","package_sha256":hashlib.sha256(package).hexdigest(),"compiler":receipt},indent=2)+"\n")
    print("V06Q COMPUTE PACKAGE PASS")
if __name__=="__main__":main()
