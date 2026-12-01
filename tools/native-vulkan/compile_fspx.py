#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Compile local FSPX/PSV0 compute DXBC through the checked Rust extractor.
Wave and USER_SGPR count are explicit reviewed inputs; no config interpretation.
No GPU execution or title authorization. Inputs and outputs remain local.
"""
import argparse,hashlib,json,pathlib,subprocess,sys,tempfile
from qualify_leonida_compiler import require,sha

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source",type=pathlib.Path,required=True)
    p.add_argument("--inspector",type=pathlib.Path,required=True)
    p.add_argument("--container",type=pathlib.Path,required=True)
    p.add_argument("--wave",type=int,choices=(32,64),required=True)
    p.add_argument("--user-sgprs",type=int,required=True)
    p.add_argument("--abi",choices=("full","tail"),required=True)
    p.add_argument("--software-integer",action="store_true")
    p.add_argument("--out",type=pathlib.Path,required=True)
    a=p.parse_args()
    source,out=a.source.resolve(),a.out.resolve()
    require(source!=out and source not in out.parents,"output inside source")
    require(not out.exists(),"output already exists")
    require(0<a.container.stat().st_size<=16*1024*1024,"container size limit")
    out.parent.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".wormhole-fspx-",dir=out.parent) as tmp:
        t=pathlib.Path(tmp)
        with a.container.open("rb") as f:data=f.read(16*1024*1024+1)
        require(0<len(data)<=16*1024*1024,"container changed size")
        snapshot=t/"input.dxbc";snapshot.write_bytes(data)
        code=t/"code.bin"
        meta=json.loads(subprocess.check_output([str(a.inspector.resolve()),str(snapshot),str(code)],text=True,timeout=30))
        require(meta["waves"] is None or meta["waves"][0]<=a.wave<=meta["waves"][1],"wave conflicts with PSV0")
        package=t/"package"
        cmd=[sys.executable,str(pathlib.Path(__file__).with_name("compile_rdna2.py")),"--source",str(source),
             "--code",str(code),"--wave",str(a.wave),"--threads",*map(str,meta["threads"]),
             "--user-sgprs",str(a.user_sgprs),"--abi",a.abi,"--out",str(package)]
        if a.software_integer:cmd.append("--software-integer")
        subprocess.run(cmd,check=True,timeout=240)
        receipt=json.loads((package/"receipt.json").read_text())
        require(receipt["key"]["code_sha256"]==sha(code),"extracted code mismatch")
        (package/"container-receipt.json").write_text(json.dumps({"scope":"local_fspx_compute_compilation",
             "container_sha256":hashlib.sha256(data).hexdigest(),"extractor_sha256":sha(a.inspector),
             "metadata":meta,"wave":a.wave,"user_sgprs":a.user_sgprs,"compiler_identity":receipt["identity"],
             "module_sha256":receipt["module_sha256"],"gpu_execution_verified":False},indent=2)+"\n")
        package.rename(out)
    print("V06 FSPX COMPILE PASS")
if __name__=="__main__":main()
