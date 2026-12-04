#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Resume an interrupted prelaunch after physical qualification, without rebuilding."""
import argparse
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path
from observe_v07_general_engine import (
    DEVICE, PRIOR_RECEIPT, KEYS, require, verified, digest, load,
    replace_host, capture_environment, write_observer_instance,
)
from core_hardware_receipt import REVISION, hardware_inputs, validate_gpu_log

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for key in ("hardware","candidate","qualified","prior","prior-observer"):
        p.add_argument("--"+key,type=Path,required=True)
    p.add_argument("--revision",required=True)
    p.add_argument("--host-sha256",required=True)
    p.add_argument("--provider-sha256",required=True)
    p.add_argument("--timeout",type=int,default=300)
    a=p.parse_args()
    require(10<=a.timeout<=300,"invalid timeout")
    hw,candidate,out,prior,observer=(x.resolve(strict=True) for x in
        (a.hardware,a.candidate,a.qualified,a.prior,a.prior_observer))
    require(not (out/"title").exists() and not (out/"launch.log").exists(),"not an interrupted prelaunch")
    require(shutil.disk_usage(out).free>=8*1024**3,"insufficient disk headroom for title")
    def git(*args):
        return subprocess.check_output(["git","-C",str(candidate),*args],text=True).strip()
    require(re.fullmatch(r"[a-f0-9]{40}",a.revision) and git("rev-parse","HEAD")==a.revision
            and not git("status","--porcelain","--untracked-files=no"),"candidate source identity")
    _,core=hardware_inputs(hw,hw/"source",REVISION)
    previous=prior/"native-color-integration-receipt.json"
    old=load(verified(previous,PRIOR_RECEIPT))
    receipt=out/"general-engine-integration.json"
    data=load(receipt)
    require(data["scope"]=="local_general_engine_hardware_to_title" and
            data["revision"]==REVISION and data["host_revision"]==a.revision and
            data["guest_revision"]==a.revision and data["device"]==DEVICE and
            data["integer_candidate"] is True and data["depth_candidate"] is True and
            data["production_authorized"] is False and data["prior_receipt_sha256"]==PRIOR_RECEIPT and
            data["prior_provider_sha256"]==old["provider_sha256"],"candidate receipt identity")
    host=out/"candidate-target/release/native-host"
    provider=out/"core-provider/d3d12_xs.dll"
    hashes=data["sha256"]
    require(data["native_host_sha256"]==hashes[str(host)]==a.host_sha256 and
            data["provider_sha256"]==hashes[str(provider)]==a.provider_sha256,"observed binary identity")
    require(all(hashes.get(k)==v for k,v in core.items()),"historical hardware evidence mismatch")
    for name,sha in hashes.items():verified(Path(name),sha)
    for f in (host,provider,out/"candidate-integer.log",out/"guest-microtile/supervision.json",
              out/"guest-microtile/guest.log",out/"guest-microtile/host.log"):
        require(str(f) in hashes,"missing qualification evidence "+str(f))
    log=(out/"candidate-integer.log").read_text()
    validate_gpu_log(log,"candidate integer attachment")
    require("V07 INTEGER_ATTACHMENT_MATRIX PASS supported=18 unsupported=0 pixels=924201 exact_r32=1" in log,
            "observed integer qualification mismatch")
    control=load(out/"guest-microtile/supervision.json")
    require(control["passed"] is True and control["phase"]=="complete" and control["guest_exit"]==0 and
            control["host_exit"]==0,"guest qualification incomplete")
    validate_gpu_log((out/"guest-microtile/host.log").read_text(),"guest qualification")
    cfg=load(prior/"title/private-config.json")
    source=observer.read_text()
    require(str(previous) in source and PRIOR_RECEIPT in source,"incorrect prior observer")
    for key in KEYS:require(Path(cfg[key]).is_absolute() and Path(cfg[key]).exists(),"missing prior input "+key)
    argv=[sys.executable,"-E","-B",str(observer)]
    for key in KEYS:argv.extend(["--"+key,cfg[key]])
    subprocess.run(argv+["--check-inputs"],check=True)
    receipt_sha=digest(receipt)
    anchor="    return cfg,records,hashes,bundle,compiler"
    require(source.count(anchor)==1,"observer admission anchor not unique")
    addition=f'''
    general_receipt=load(verified(Path({str(receipt)!r}),{receipt_sha!r}))
    require(general_receipt["scope"]=="local_general_engine_hardware_to_title"
        and general_receipt["host_revision"]=={a.revision!r}
        and general_receipt["guest_revision"]=={a.revision!r}
        and general_receipt["production_authorized"] is False
        and general_receipt["prior_provider_sha256"]==hashes["d3d12_xs.dll"],
        "general engine integration identity mismatch")
    for name,sha in general_receipt["sha256"].items():
        verified(Path(name),sha)
    candidate=verified(Path({str(provider)!r}),general_receipt["provider_sha256"])
    indices=[i for i,row in enumerate(records) if row["name"].casefold()=="d3d12_xs.dll"]
    require(len(indices)==1 and records[indices[0]]["kind"]=="provider",
            "general engine provider inventory mismatch")
    st=candidate.stat()
    records[indices[0]]=dict(name="d3d12_xs.dll",kind="provider",
        source=str(candidate),device=st.st_dev,inode=st.st_ino,
        size=st.st_size,mtime_ns=st.st_mtime_ns)
    hashes["d3d12_xs.dll"]=general_receipt["provider_sha256"]
'''
    script=source.replace(anchor,addition+"\n"+anchor,1)
    script=replace_host(script,f"verified(Path({str(host)!r}),{a.host_sha256!r})")
    script=capture_environment(script)
    target=write_observer_instance(observer,script)
    argv[3]=str(target)
    argv+=["--timeout",str(a.timeout)]
    subprocess.run(argv+["--check-inputs"],check=True)
    print("RESUMED_QUALIFIED_PREFLIGHT PASS receipt="+receipt_sha,flush=True)
    title=out/"title"
    with (out/"launch.log").open("x") as log:
        proc=subprocess.run(argv+["--out",str(title),"--authorize-initialization"],stdout=log,stderr=subprocess.STDOUT)
    print("TITLE_OBSERVATION_EXIT="+str(proc.returncode),flush=True)
    print("TITLE_RECEIPTS="+str(title),flush=True)
    if (title/"initialization.json").is_file():print((title/"initialization.json").read_text())
    else:print("\n".join((out/"launch.log").read_text(errors="replace").splitlines()[-40:]))
    captures=title/"private-pipeline-captures"
    print("CAPTURE_COUNT="+str(sum(1 for _ in captures.rglob("*.whpc")) if captures.is_dir() else 0))
    return proc.returncode

if __name__=="__main__":
    sys.exit(main())
