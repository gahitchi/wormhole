#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import argparse
import hashlib
import json
import pathlib
import subprocess

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--compiler",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    r=json.loads((a.compiler/"receipt.json").read_text())
    m=r["metadata"];module=a.compiler/"full/cs_sampler32.spv"
    assert r["scope"]=="synthetic_translated_sampler" and r["upstream_commit"]=="05b8a67a96c16eb026177cc0d9278a9fba4d7a39"
    assert r["upstream_tree"]=="0f038ae6c6fdb4fd2ef765367a7bd4593e05b997"
    assert hashlib.sha256(module.read_bytes()).hexdigest()==r["sha256"]
    assert m["stage"]=="cs" and m["wave64"] is False and m["local_size"]==[32,1,1] and m["user_sgprs"]==16
    assert m["bindings"]==[0,1,2] and m["push_constant_bytes"]==144
    assert set(m["features"])=={"bufferDeviceAddress","shaderInt64","runtimeDescriptorArray","shaderSampledImageArrayDynamicIndexing"}
    subprocess.run(["spirv-val","--target-env","vulkan1.3",str(module)],check=True)
    run=subprocess.run([str(a.binary.resolve()),"--translated-sampler",str(module.resolve())],
                       stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
    (a.out/"image.log").write_text(run.stdout);print(run.stdout,end="")
    assert run.returncode==0
    assert "V03 SAMPLER PASS registered=2 fallback=1 checked_bytes=1024 validation_errors=0" in run.stdout
    (a.out/"receipt.json").write_text(json.dumps({"scope":r["scope"],"module_sha256":r["sha256"],"checked_bytes":1024,"registered":2,"fallback":1},indent=2)+"\n")
if __name__=="__main__":
    main()
