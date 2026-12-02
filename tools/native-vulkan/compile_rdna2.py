#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Compile a bounded raw compute shader with explicit dispatch metadata.

Local content-addressed package. This is not a title container extractor,
not a GPU execution command, and not a general shader validator. Unknown
ISA words or compiler/validator errors fail closed. No upload or networking.
"""
import argparse
import hashlib
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
from binary_input import decode_binary, MAX_CODE
from qualify_leonida_compiler import PIN,TREE,export,require,run,sha

def package_key(code_sha256, wave, threads, user_sgprs, abi, software_integer, validator):
    return {"schema":1,"pin":PIN,"tree":TREE,"code_sha256":code_sha256,"wave":wave,
            "threads":list(threads),"user_sgprs":user_sgprs,"abi":abi,
            "profile":"software-integer-compute-gfx1030" if software_integer else "strict-compute-gfx1030",
            "python":sys.version.split()[0],"validator":validator}

def package_identity(key):
    return hashlib.sha256(json.dumps(key,sort_keys=True,separators=(",",":")).encode()).hexdigest()

def validate_cached_package(out, key):
    """Same exact identity and SPIR-V validation on CLI and bridge hits."""
    r=json.loads((out/"receipt.json").read_text())
    require(r["key"]==key and r["identity"]==package_identity(key) and
            r["module_sha256"]==sha(out/"shader.spv"),"existing package identity mismatch")
    run(["spirv-val","--target-env","vulkan1.3",out/"shader.spv"],out/"cache-validate.log")
    return r

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source",type=pathlib.Path,required=True)
    p.add_argument("--code",type=pathlib.Path,required=True)
    p.add_argument("--wave",type=int,choices=(32,64),required=True)
    p.add_argument("--threads",type=int,nargs=3,required=True)
    p.add_argument("--user-sgprs",type=int,required=True)
    p.add_argument("--abi",choices=("full","tail"),required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--software-integer",action="store_true",help="Explicit software-only integer profile; never accepted as strict")
    a=p.parse_args()
    source,code,out=a.source.resolve(),a.code.resolve(),a.out.resolve()
    require(source!=out and source not in out.parents,"output inside source")
    require(0<code.stat().st_size<=MAX_CODE and code.stat().st_size%4==0,"invalid code size")
    x,y,z=a.threads
    require(all(0<n<=1024 for n in a.threads) and x*y*z<=1024,"invalid workgroup size")
    require(0<=a.user_sgprs<=31,"unsupported USER_SGPR count")
    for tool in ("git","spirv-val","spirv-dis"):require(shutil.which(tool),f"missing {tool}")
    key=package_key(sha(code),a.wave,a.threads,a.user_sgprs,a.abi,a.software_integer,
                    subprocess.check_output(["spirv-val","--version"],text=True,timeout=15))
    identity=package_identity(key)
    if out.exists():
        validate_cached_package(out,key)
        print("V03 BINARY PACKAGE PASS cache_hit=true identity="+identity)
        return
    out.parent.mkdir(parents=True,exist_ok=True)
    # Publish only a fully validated package; failed builds remain uncommitted.
    with tempfile.TemporaryDirectory(prefix=".wormhole-compile-",dir=out.parent) as temp:
        t=pathlib.Path(temp)
        upstream=t/"upstream";export(source,upstream)
        root=t/"input";root.mkdir()
        listings=root/"disasm";listings.mkdir()
        (root/"fspx").mkdir()
        local_code=root/"shader.bin";shutil.copyfile(code,local_code)
        require(sha(local_code)==key["code_sha256"],"code changed during acquisition")
        listing=listings/"cs_shader.s";decode_binary(upstream,local_code,a.wave,listing)
        (root/"fspx/cs_shader.json").write_text(json.dumps({"rsrc2":a.user_sgprs<<1,"threads":a.threads,"wave32":a.wave==32}))
        (root/"cs_shader.dxbc").write_bytes(b"DXBC"+bytes(28))
        dest=t/"compiled"
        cmd=[sys.executable,"-I",upstream/"tools/rdna2spirv.py",listings,"--out",dest,
             "--wave64-emulate","--wave64-graphics","error","--assembler","python"]
        if a.abi=="tail":cmd.append("--pc-tail-ubo")
        if a.software_integer:cmd.append("--no-float-controls")
        run(cmd,t/"compile.log")
        index=json.loads((dest/"index.json").read_text());require(set(index)=={"cs_shader"},"unexpected index")
        meta=index["cs_shader"];module=dest/"cs_shader.spv"
        require("error" not in meta and meta.get("stage")=="cs" and meta.get("wave64") is (a.wave==64)
                and meta.get("local_size")==a.threads and meta.get("user_sgprs")==a.user_sgprs
                and meta.get("src_sha256")==sha(listing),"compiler metadata mismatch")
        require(meta.get("push_constant_bytes")== (128 if a.abi=="tail" else 144),"ABI mismatch")
        require(set(meta.get("float_controls",[]))==(set() if a.software_integer else {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"}),"float profile mismatch")
        require(20<=module.stat().st_size<=16*1024*1024,"invalid SPIR-V size")
        package=t/"package";package.mkdir()
        run(["spirv-val","--target-env","vulkan1.3",module],package/"validate.log")
        shutil.copyfile(module,package/"shader.spv");shutil.copyfile(listing,package/"shader.s")
        shutil.copyfile(t/"compile.log",package/"compile.log")
        receipt={"scope":"raw_compute_shader_compilation","key":key,"identity":identity,
                 "module_sha256":sha(module),"metadata":meta,"gpu_execution_verified":False}
        (package/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
        package.rename(out)
    print("V03 BINARY PACKAGE PASS cache_hit=false identity="+identity)
if __name__=="__main__":
    main()
