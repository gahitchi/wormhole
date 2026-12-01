#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent XDAT/FSSM compute program through the pinned decoder/compiler."""
import argparse,hashlib,json,pathlib,struct,subprocess,sys,tempfile
from binary_input import assemble_fixture
from test_xdat_helper import fssm,container
from build_xdat_helper import PIN,TREE,DXBC,sha

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--source",type=pathlib.Path,required=True);p.add_argument("--helper",type=pathlib.Path,required=True);p.add_argument("--out",type=pathlib.Path,required=True);p.add_argument("--software",action="store_true");a=p.parse_args()
    helper=a.helper.resolve();binary=helper/"native-xdat-inspect";build=json.loads((helper/"build-receipt.json").read_text())
    assert build["pin"]==PIN and build["tree"]==TREE and build["dxbc_tree"]==DXBC and build["binary_sha256"]==sha(binary)
    with tempfile.TemporaryDirectory(prefix="wormhole-xdat-compile-") as tmp:
        t=pathlib.Path(tmp);code=t/"fixture.bin"
        assemble_fixture(["v_lshlrev_b32 v1, 2, v0","v_readlane_b32 s2, v0, 41","v_mov_b32 v2, s2","global_store_dword v1, v2, s[0:1]","s_endpgm"],64,code)
        guest=container([fssm(code.read_bytes())]);source=t/"input.dxbc";source.write_bytes(guest);decoded=t/"decoded"
        subprocess.run([str(binary),str(source),str(decoded)],check=True,timeout=30)
        m=json.loads((decoded/"manifest.json").read_text());v=m["variants"]
        assert m["stage"]==5 and len(v)==1 and v[0]["threads"]==[64,1,1] and v[0]["lds_bytes"]==0 and v[0]["isa_bytes"]==v[0]["data_bytes"]
        actual=decoded/"0.isa.bin";assert actual.read_bytes()==code.read_bytes()
        dest=t/"compiled"
        cmd=[sys.executable,str(pathlib.Path(__file__).with_name("compile_rdna2.py")),"--source",str(a.source),"--code",str(actual),"--wave","64","--threads","64","1","1","--user-sgprs","2","--abi","tail","--out",str(dest)]
        if a.software:cmd.append("--software-integer")
        subprocess.run(cmd,check=True,timeout=300)
        receipt=json.loads((dest/"receipt.json").read_text());meta=receipt["metadata"];module=(dest/"shader.spv").read_bytes()
        assert receipt["key"]["code_sha256"]==sha(actual) and receipt["module_sha256"]==hashlib.sha256(module).hexdigest()
        assert meta["wave64"] and meta["local_size"]==[64,1,1] and meta["user_sgprs"]==2 and meta["pc_tail"]=={"set":1,"binding":0,"bytes":16} and meta["bindings"]==[]
        root=(a.out/"root.guest").read_bytes();parts=[root,guest,module]
        assert all(0<len(x)<=1048576 for x in parts)
        lib=a.out/"compute-library";lib.mkdir(exist_ok=False)
        package=b"WHCPSO1\0"+struct.pack("<3I",*(len(x) for x in parts))+b"".join(parts)
        (lib/"xdat.whcso").write_bytes(package);(a.out/"cs2.guest").write_bytes(guest)
        (a.out/"xdat-receipt.json").write_text(json.dumps({"scope":"synthetic_xdat_compute_root_uav","decoder":build,"extract":m,"compiler":receipt,"container_sha256":hashlib.sha256(guest).hexdigest(),"package_sha256":hashlib.sha256(package).hexdigest()},indent=2)+"\n")
    print("V06 XDAT COMPUTE PACKAGE PASS")
if __name__=="__main__":main()
