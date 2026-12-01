#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Exercise strict host and host-visible device-local placement, using V02A's packet."""
import argparse
import os
import pathlib
import re
import subprocess
import sys
import json

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--shader-dir",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    args=[sys.executable,str(pathlib.Path(__file__).with_name("test_pool_gpu.py")),
          "--binary",str(a.binary.resolve()),"--shader-dir",str(a.shader_dir.resolve()),"--require-shared"]
    summary={}
    for mode,local in (("host","false"),("local","true")):
        env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT=mode)
        env.pop("WORMHOLE_HEAP_CAP_BYTES",None)
        dest=a.out/mode
        r=subprocess.run(args+["--out",str(dest.resolve())],env=env,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=120)
        (a.out/(mode+".log")).write_text(r.stdout)
        print(r.stdout,end="")
        if r.returncode: raise SystemExit(r.returncode)
        rows=re.findall(r"^V02_PLACEMENT mode=(\w+) memory_type=(\d+) heap=(\d+) device_local=(true|false) bytes=(\d+)$",r.stdout,re.M)
        assert rows and all(row[0]==mode and row[3]==local for row in rows),rows
        usage={int(h):int(n) for h,n in re.findall(r"^V02_HEAP_USED heap=(\d+) bytes=(\d+)$",r.stdout,re.M)}
        totals={}
        for _,_,h,_,n in rows: totals[int(h)]=totals.get(int(h),0)+int(n)
        assert {k:v for k,v in usage.items() if v}==totals,(usage,totals)
        summary[mode]={"heap_bytes":totals,"blocks":len(rows)}
    # Negative control: reject a tiny cap, without pretending submission succeeded.
    env=dict(os.environ,WORMHOLE_BUFFER_PLACEMENT="local",WORMHOLE_HEAP_CAP_BYTES="64")
    bad=subprocess.run([str(a.binary.resolve()),"--foundation",str(a.shader_dir.resolve()),str((a.out/"local/pool.wh").resolve())],
                       env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
    (a.out/"budget-reject.log").write_text(bad.stdout)
    assert bad.returncode!=0 and "heap allocation budget exceeded" in bad.stdout and "FOUNDATION PASS" not in bad.stdout
    summary["budget_rejection"]=True
    (a.out/"receipt.json").write_text(json.dumps(summary,indent=2)+"\n")
    print(json.dumps(summary,indent=2))
    print("V02 PLACEMENT PASS strict_host=1 strict_local=1 budget_rejected=1")
if __name__=="__main__":
    main()
