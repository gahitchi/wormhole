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
    p.add_argument("--retry-out",type=Path,help="fresh output for a retry of the raw observation feature-mask startup rejection")
    p.add_argument("--integration-sha256",help="exact previous integration receipt SHA-256, required for retry")
    a=p.parse_args()
    require(10<=a.timeout<=300,"invalid timeout")
    hw,candidate,out,prior,observer=(x.resolve(strict=True) for x in
        (a.hardware,a.candidate,a.qualified,a.prior,a.prior_observer))
    retry=a.retry_out is not None
    if retry:
        attempt=a.retry_out.resolve()
        require(attempt.parent==out.parent and not attempt.exists(),
                "retry output must be a fresh sibling of the qualified directory")
        require(re.fullmatch(r"[a-f0-9]{64}",a.integration_sha256 or "") is not None,
                "retry requires exact integration receipt hash")
    else:
        require(not (out/"title").exists() and not (out/"launch.log").exists(),"not an interrupted prelaunch")
        attempt=out
    require(shutil.disk_usage(out).free>=8*1024**3,"insufficient disk headroom for title")
    def git(*args):
        return subprocess.check_output(["git","-C",str(candidate),*args],text=True).strip()
    require(re.fullmatch(r"[a-f0-9]{40}",a.revision) and git("rev-parse","HEAD")==a.revision
            and not git("status","--porcelain","--untracked-files=no"),"candidate source identity")
    _,core=hardware_inputs(hw,hw/"source",REVISION)
    previous=prior/"native-color-integration-receipt.json"
    old=load(verified(previous,PRIOR_RECEIPT))
    receipt=out/"general-engine-integration.json"
    data=load(verified(receipt,a.integration_sha256) if retry else receipt)
    raw=data.get("raw_first_draw") is True
    if retry:
        require(raw,"retry is limited to the raw first-draw configuration failure")
        failure=load(out/"raw-first-draw.json")
        require(failure.get("scope")=="private_ordered_raw_first_draw" and
            failure.get("integration_receipt_sha256")==a.integration_sha256 and
            failure.get("revision")==a.revision and failure.get("host_sha256")==a.host_sha256 and
            failure.get("provider_sha256")==a.provider_sha256 and
            failure.get("boundary_reached") is False and failure.get("observation_psos")==0 and
            failure.get("runtime_admitted") is False and failure.get("gameplay_verified") is False,
            "previous raw observation identity or outcome mismatch")
        execution=out/"title/execution"
        for name in ("guest.log","host.log"):
            verified(execution/name,failure["log_sha256"][name])
        previous_log=(execution/"host.log").read_text(errors="replace")
        require("invalid consolidated MVP feature mask 18" in previous_log and
            "private recording requires explicit input assembly and capture directory" in previous_log and
            "MVP RPC FATAL request=1 opcode=1 status=-3" in previous_log,
            "retry requires the specific observed configuration rejection")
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
    if raw:
        from raw_graphics_observation import validate_native_graphics_control
        raster_control=out/"candidate-prepared-graphics.log"
        require(str(raster_control) in hashes,"missing prepared graphics qualification")
        validate_native_graphics_control(verified(raster_control,hashes[str(raster_control)]).read_text(errors="replace"))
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
    script=capture_environment(script,raw)
    target=write_observer_instance(observer,script)
    argv[3]=str(target)
    argv+=["--timeout",str(a.timeout)]
    subprocess.run(argv+["--check-inputs"],check=True)
    print("RESUMED_QUALIFIED_PREFLIGHT PASS receipt="+receipt_sha,flush=True)
    if retry:
        attempt.mkdir(mode=0o700)
    title=attempt/"title"
    with (attempt/"launch.log").open("x") as log:
        proc=subprocess.run(argv+["--out",str(title),"--authorize-initialization"],stdout=log,stderr=subprocess.STDOUT)
    print("TITLE_OBSERVATION_EXIT="+str(proc.returncode),flush=True)
    print("TITLE_RECEIPTS="+str(title),flush=True)
    if (title/"initialization.json").is_file():print((title/"initialization.json").read_text())
    else:print("\n".join((attempt/"launch.log").read_text(errors="replace").splitlines()[-40:]))
    if raw:
        from raw_graphics_observation import summarize
        observation=summarize(title/"execution")
        observation.update(revision=a.revision,host_sha256=a.host_sha256,
            provider_sha256=a.provider_sha256,integration_receipt_sha256=receipt_sha)
        target=attempt/"raw-first-draw.json"
        with target.open("x") as stream:
            json.dump(observation,stream,indent=2);stream.write("\n")
        print("RAW_FIRST_DRAW_RECEIPT="+str(target),flush=True)
        print(json.dumps(observation,indent=2),flush=True)
    captures=title/"private-pipeline-captures"
    print("CAPTURE_COUNT="+str(sum(1 for _ in captures.rglob("*.whpc")) if captures.is_dir() else 0))
    return proc.returncode

if __name__=="__main__":
    sys.exit(main())
