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
import time
from binary_input import decode_binary, MAX_CODE
from qualify_leonida_compiler import PIN,TREE,export,reusable_export,require,run,sha

def package_key(code_sha256, wave, threads, user_sgprs, abi, software_integer, validator):
    return {"schema":1,"pin":PIN,"tree":TREE,"code_sha256":code_sha256,"wave":wave,
            "threads":list(threads),"user_sgprs":user_sgprs,"abi":abi,
            "profile":"software-integer-compute-gfx1030" if software_integer else "strict-compute-gfx1030",
            "python":sys.version.split()[0],"validator":validator}

def package_identity(key):
    return hashlib.sha256(json.dumps(key,sort_keys=True,separators=(",",":")).encode()).hexdigest()

def remaining(deadline, ceiling):
    if deadline is None:
        return ceiling
    seconds = min(ceiling, deadline - time.monotonic())
    require(seconds > 0, "shader compilation deadline exceeded")
    return seconds

def read_bounded(path, limit):
    with path.open("rb") as stream:
        data=stream.read(limit+1)
    require(len(data)<=limit,"compiler package file exceeds size limit")
    return data

def validate_cached_package(out, key, *, deadline=None, module_limit=None):
    """Validate exact identity; optionally return the already hashed module.

    Runtime callers hold the private package lock for validation and use.
    The CLI retains its receipt-only interface and larger module allowance.
    """
    r=json.loads(read_bounded(out/"receipt.json",16*1024*1024))
    require(r["key"]==key and r["identity"]==package_identity(key),
            "existing package identity mismatch")
    module=read_bounded(out/"shader.spv",module_limit if module_limit is not None else 16*1024*1024)
    require(r["module_sha256"]==hashlib.sha256(module).hexdigest(),
            "existing package identity mismatch")
    require(20<=len(module) and len(module)%4==0,"invalid cached SPIR-V size")
    args = ["spirv-val","--target-env","vulkan1.3",out/"shader.spv"]
    if deadline is None:
        run(args,out/"cache-validate.log")
    else:
        run(args,out/"cache-validate.log",timeout=remaining(deadline,180))
    return (r,module) if module_limit is not None else r

def compile_package(source, raw, out, *, wave, threads, user_sgprs, abi,
                    software_integer=False, validator=None, deadline=None, source_cache=None):
    """Compile or validate one exact package from bounded bytes.

    The caller may reuse a validator version obtained for the outer cache key.
    Translation and validation remain separate bounded child processes.
    """
    source,out=source.resolve(),out.resolve()
    require(source!=out and source not in out.parents,"output inside source")
    require(0<len(raw)<=MAX_CODE and len(raw)%4==0,"invalid code size")
    require(wave in (32,64) and abi in ("full","tail"),"unsupported compile profile")
    threads=list(threads)
    x,y,z=threads
    require(all(0<n<=1024 for n in threads) and x*y*z<=1024,"invalid workgroup size")
    require(0<=user_sgprs<=31,"unsupported USER_SGPR count")
    for tool in ("git","spirv-val","spirv-dis"):require(shutil.which(tool),f"missing {tool}")
    if validator is None:
        validator=subprocess.check_output(["spirv-val","--version"],text=True,timeout=remaining(deadline,15))
    key=package_key(hashlib.sha256(raw).hexdigest(),wave,threads,user_sgprs,abi,software_integer,validator)
    identity=package_identity(key)
    if out.exists():
        return validate_cached_package(out,key,deadline=deadline)
    out.parent.mkdir(parents=True,exist_ok=True)
    # Publish only a fully validated package; failed builds remain uncommitted.
    with tempfile.TemporaryDirectory(prefix=".wormhole-compile-",dir=out.parent) as temp:
        t=pathlib.Path(temp)
        if source_cache is None:
            upstream=t/"upstream";export(source,upstream,deadline=deadline)
        else:
            upstream,reused=reusable_export(source,source_cache,deadline=deadline)
            print("V06 COMPILER_SOURCE_REUSE hit="+str(int(reused)))
        root=t/"input";root.mkdir()
        listings=root/"disasm";listings.mkdir()
        (root/"fspx").mkdir()
        local_code=root/"shader.bin";local_code.write_bytes(raw)
        require(sha(local_code)==key["code_sha256"],"code changed during acquisition")
        listing=listings/"cs_shader.s";decode_binary(upstream,local_code,wave,listing,timeout=remaining(deadline,60))
        (root/"fspx/cs_shader.json").write_text(json.dumps({"rsrc2":user_sgprs<<1,"threads":threads,"wave32":wave==32}))
        (root/"cs_shader.dxbc").write_bytes(b"DXBC"+bytes(28))
        dest=t/"compiled"
        cmd=[sys.executable,"-I","-B",upstream/"tools/rdna2spirv.py",listings,"--out",dest,
             "--wave64-emulate","--wave64-graphics","error","--assembler","python"]
        if abi=="tail":cmd.append("--pc-tail-ubo")
        if software_integer:cmd.append("--no-float-controls")
        run(cmd,t/"compile.log",timeout=remaining(deadline,180))
        index=json.loads((dest/"index.json").read_text());require(set(index)=={"cs_shader"},"unexpected index")
        meta=index["cs_shader"];module=dest/"cs_shader.spv"
        require("error" not in meta and meta.get("stage")=="cs" and meta.get("wave64") is (wave==64)
                and meta.get("local_size")==threads and meta.get("user_sgprs")==user_sgprs
                and meta.get("src_sha256")==sha(listing),"compiler metadata mismatch")
        require(meta.get("push_constant_bytes")== (128 if abi=="tail" else 144),"ABI mismatch")
        require(set(meta.get("float_controls",[]))==(set() if software_integer else {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"}),"float profile mismatch")
        require(20<=module.stat().st_size<=16*1024*1024,"invalid SPIR-V size")
        package=t/"package";package.mkdir()
        run(["spirv-val","--target-env","vulkan1.3",module],package/"validate.log",timeout=remaining(deadline,180))
        shutil.copyfile(module,package/"shader.spv");shutil.copyfile(listing,package/"shader.s")
        shutil.copyfile(t/"compile.log",package/"compile.log")
        receipt={"scope":"raw_compute_shader_compilation","key":key,"identity":identity,
                 "module_sha256":sha(module),"metadata":meta,"gpu_execution_verified":False}
        (package/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
        remaining(deadline,180)
        package.rename(out)
    return receipt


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
    code=a.code.resolve()
    require(0<code.stat().st_size<=MAX_CODE and code.stat().st_size%4==0,"invalid code size")
    with code.open("rb") as stream:
        raw=stream.read(MAX_CODE+1)
    out=a.out.resolve()
    hit=out.exists()
    receipt=compile_package(a.source,raw,out,wave=a.wave,threads=a.threads,
                            user_sgprs=a.user_sgprs,abi=a.abi,software_integer=a.software_integer)
    print("V03 BINARY PACKAGE PASS cache_hit="+str(hit).lower()+" identity="+receipt["identity"])
if __name__=="__main__":
    main()
