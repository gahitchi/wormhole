#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare exact bounded compute fixture identity from a pinned binary receipt."""
import argparse,hashlib,json,pathlib,struct,subprocess,sys,tempfile
from qualify_leonida_compiler import PIN,TREE
from prepare_pso_library import container

def fspx_container(code, *, configured=False):
    # Synthetic bytes in the documented native layouts; configured mode uses
    # the real ACCC part spelling and a kind-0 state record.
    if configured:
        state=struct.pack("<7I",0,0,0,0x00010040,1,0x402c0000,4)
        fspx=b"FSPX"+struct.pack("<11I",1,2,76+len(code),0,48,len(state),0,6,76,len(code),0)+state+code
        tag=b"ACCC"
    else:
        fspx=b"FSPX"+struct.pack("<7I",1,1,32+len(code),6,32,len(code),0)+code
        tag=b"FSPX"
    runtime=bytearray(48)
    if not configured:struct.pack_into("<2I",runtime,16,64,64)
    runtime[24]=5;struct.pack_into("<3I",runtime,36,64,1,1)
    psv=struct.pack("<I",len(runtime))+runtime
    parts=[tag+struct.pack("<I",len(fspx))+fspx,b"PSV0"+struct.pack("<I",len(psv))+psv]
    return b"DXBC"+bytes(16)+struct.pack("<5I",1,40+sum(map(len,parts)),2,40,40+len(parts[0]))+b"".join(parts)

def main():
    p=argparse.ArgumentParser();p.add_argument("--compiler",type=pathlib.Path,required=True);p.add_argument("--out",type=pathlib.Path,required=True);p.add_argument("--software",action="store_true");p.add_argument("--fspx-source",type=pathlib.Path);p.add_argument("--inspector",type=pathlib.Path);a=p.parse_args()
    assert bool(a.fspx_source)==bool(a.inspector)
    receipt=json.loads((a.compiler/"receipt.json").read_text())
    assert receipt["upstream_commit"]==PIN and receipt["upstream_tree"]==TREE and receipt["input_kind"]=="rdna2_binary" and receipt["software_integer"]==a.software
    r=next(r for r in receipt["records"] if r["shader"]=="cs_wave64" and r["mode"]=="tail")
    m=r["metadata"];assert m["wave64"] and m["local_size"]==[64,1,1] and m["user_sgprs"]==2 and m["pc_tail"]=={"set":1,"binding":0,"bytes":16} and m["bindings"]==[] and r["expected_words"]==[40]*64
    code=(a.compiler/"inputs/cs_wave64.bin").read_bytes();spv=a.compiler/"tail/cs_wave64.spv";module=spv.read_bytes()
    assert hashlib.sha256(code).hexdigest()==r["code_sha256"] and hashlib.sha256(module).hexdigest()==r["sha256"]
    assert 0<len(code)<=1048576 and 0<len(module)<=1048576
    subprocess.run(["spirv-val","--target-env","vulkan1.3",str(spv)],check=True)
    root=b"DXBC"+bytes(16)+struct.pack("<4I",1,88,1,36)+b"RTS0"+struct.pack("<I",44)+struct.pack("<11I",1,1,24,0,44,0,4,0,36,0,0)
    guest=container(code,5);container_receipt=None
    if a.fspx_source:
        guest=fspx_container(code)
        with tempfile.TemporaryDirectory(prefix="wormhole-fspx-fixture-") as tmp:
            t=pathlib.Path(tmp);input=t/"shader.dxbc";input.write_bytes(guest);out=t/"compiled"
            cmd=[sys.executable,str(pathlib.Path(__file__).with_name("compile_fspx.py")),"--source",str(a.fspx_source),
                 "--inspector",str(a.inspector),"--container",str(input),"--wave","64","--user-sgprs","2","--abi","tail","--out",str(out)]
            if a.software:cmd.append("--software-integer")
            subprocess.run(cmd,check=True,timeout=300)
            container_receipt=json.loads((out/"container-receipt.json").read_text())
            new=json.loads((out/"receipt.json").read_text());m=new["metadata"]
            assert new["key"]["code_sha256"]==r["code_sha256"] and m["wave64"] and m["local_size"]==[64,1,1]
            assert m["user_sgprs"]==2 and m["pc_tail"]=={"set":1,"binding":0,"bytes":16} and m["bindings"]==[]
            module=(out/"shader.spv").read_bytes()
            assert hashlib.sha256(module).hexdigest()==container_receipt["module_sha256"]
            # Invalid declared wave must reject before any compiler/package publication.
            bad=cmd.copy();bad[bad.index("--wave")+1]="32";bad[bad.index("--out")+1]=str(t/"invalid")
            rejected=subprocess.run(bad,capture_output=True,text=True,timeout=60)
            assert rejected.returncode!=0 and "wave conflicts with PSV0" in rejected.stderr and not (t/"invalid").exists()
    parts=[root,guest,module]
    a.out.mkdir(parents=True,exist_ok=False)
    package=b"WHCPSO1\0"+struct.pack("<3I",*(len(x) for x in parts))+b"".join(parts)
    (a.out/"compute.whcso").write_bytes(package);(a.out/"root.guest").write_bytes(root);(a.out/"cs.guest").write_bytes(guest)
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_wave64_root_uav","package_sha256":hashlib.sha256(package).hexdigest(),"compiler":receipt,"container_compilation":container_receipt},indent=2)+"\n")
    print("V06Q COMPUTE PACKAGE PASS")
if __name__=="__main__":main()
