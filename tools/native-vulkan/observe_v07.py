#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Bounded initialization observation for a locally authorized PE application.

No synthetic success marker, no access-control modifications, no fallback.
The accepted engine and selected provider files remain read-only.
"""
import argparse
import json
import os
import pathlib
import re
import shutil
import stat
import subprocess
import sys

import launch_supervisor as sup
import mvp_runtime as mvp
import prepare_v07 as v07
import prepare_v07_support as support
import production_launch as production
import v07_runtime_control as runtime_control

SUPPORT_REV="3b0cd4a02ea2931aa4e7a978670861f58b4cc6f2"

def load_inputs(a):
    run=a.accepted_run.resolve(strict=True)
    prior=production.resolved_file(a.preparation)
    receipt=production.resolved_file(a.support_receipt)
    p,entry,records,providers,bundle,compiler=support.accepted_preparation(prior,run)
    extra,maps,hashes=support.select_support(a.support_root.resolve(strict=True),records)
    records+=extra
    r=json.loads(receipt.read_text())
    mvp.require(r.get("format")==support.FORMAT and r.get("revision")==SUPPORT_REV
                and r.get("passed") is True and r.get("phase")=="complete"
                and r.get("preparation_sha256")==sup.digest(prior)
                and r.get("accepted_bundle_revision")==v07.ACCEPTED
                and r.get("device")==v07.DEVICE
                and r.get("capacity_profile")==p["capacity_profile"]
                and r.get("layout")==records and r.get("support_hashes")==hashes
                and r.get("title_execution_authorized") is False
                and r.get("title_execution_verified") is False,
                "support receipt identity mismatch")
    deps=r["dependencies"]
    mvp.require(set(support.SUPPORT)<=set(deps["module_hashes"])
                and not set(support.SUPPORT).intersection(deps["external_unresolved_at_static_stage"]),
                "support closure incomplete")
    # Verify the bytes and mount identities without rerunning the accepted
    # dependency parser or performing another GPU qualification.
    by_name={q["name"]:q for q in records}
    expected=p["dependencies"]["module_hashes"]|hashes
    mvp.require(deps["module_hashes"]==expected,"unexpected dependency identity")
    for name,digest in expected.items():
        v07.require_hash(pathlib.Path(by_name[name]["source"]),digest)
    if a.runtime_control is not None:
        records.append(runtime_control.select(a.runtime_control,records))
        expected[runtime_control.NAME]=runtime_control.SHA256
    if getattr(a,"runtime_qualification",None) is not None:
        mvp.require(a.runtime_control is None,"select exactly one runtime candidate")
        records.append(runtime_control.select_integrated(a.runtime_qualification,records))
        expected[runtime_control.NAME]=runtime_control.INTEGRATED_SHA256
    return p,entry,records,bundle,compiler,expected

def guard(out):
    available=None
    for line in pathlib.Path("/proc/meminfo").read_text().splitlines():
        if line.startswith("MemAvailable:"):
            available=int(line.split()[1])
            break
    if available is None or available<1536*1024:
        raise sup.LaunchFailure("initialization stopped: low available system RAM")
    if shutil.disk_usage(out).free<2*1024**3:
        raise sup.LaunchFailure("initialization stopped: low free storage")
    if any(p.stat().st_size>128*1024**2 for p in out.glob("*.log")):
        raise sup.LaunchFailure("initialization stopped: diagnostic log limit")

def check_stage(stage,records,hashes):
    mvp.require(os.statvfs(stage).f_flag & os.ST_RDONLY,"application stage writable")
    mvp.require({p.name for p in stage.iterdir()}=={r["name"] for r in records},"mount inventory mismatch")
    for r in records:
        p=stage/r["name"];s=p.stat()
        mvp.require(not p.is_symlink() and os.statvfs(p).f_flag & os.ST_RDONLY,
                    "invalid mounted entry")
        mvp.require((s.st_dev,s.st_ino,s.st_size,s.st_mtime_ns)==
                    (r["device"],r["inode"],r["size"],r["mtime_ns"]),"mounted entry changed")
        if r["name"] in hashes:
            v07.require_hash(p,hashes[r["name"]])

def diagnostic_environment(out,env,enabled):
    # The runtime can attach a scratch drive using its existing Wine
    # storage interface. Use only a new private writable directory.
    # Do not inherit a package drive or any external scratch location.
    env.pop("TUXBOX_WINE_TITLE_TEMP",None)
    env.pop("TUXBOX_WINE_PACKAGE_DRIVE",None)
    if enabled:
        scratch=out/"diagnostics"
        scratch.mkdir(mode=0o700,exist_ok=False)
        env["TUXBOX_WINE_TITLE_TEMP"]=str(scratch)
    return env

def worker(config):
    cfg=json.loads(config.read_text())
    out=config.parent
    stage=out/"application"
    check_stage(stage,cfg["layout"],cfg["hashes"])
    bundle=pathlib.Path(cfg["bundle"]);source=pathlib.Path(cfg["compiler"])
    revision=cfg.get("bundle_revision",v07.ACCEPTED)
    if revision!=v07.ACCEPTED:
        import prepare_v07_integrated as integrated
        mvp.require(revision==integrated.REVISION,"unqualified optimized bundle revision")
        mvp.require(cfg["hashes"].get(runtime_control.NAME)==runtime_control.INTEGRATED_SHA256,
                    "optimized bundle requires the qualified runtime")
        v07.require_hash(bundle/"manifest.json",cfg["bundle_manifest_sha256"])
    manifest=mvp.verify_bundle(bundle,revision,False)
    mvp.require(cfg["hashes"]["d3d12_xs.dll"]==manifest["files"]["d3d12_xs_native.dll"],
                "mounted graphics provider differs from bundle")
    mvp.compiler_identity(source)
    execution=out/"execution"
    env=mvp.environment(os.environ,execution,bundle,source,False,v07.DEVICE)
    if os.environ.get("WH_CAPTURE_TITLE_PIPELINES")=="1":
        capture=out/"private-pipeline-captures"
        capture.mkdir(mode=0o700,exist_ok=False)
        env["WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR"]=str(capture)
    env.update(cfg["capacity_profile"],WORMHOLE_NATIVE_DYNAMIC_PRESENT="1",
               WORMHOLE_NATIVE_MVP_XMEM="1",WORMHOLE_NATIVE_XMEM_ACCESS="1",
               WORMHOLE_NATIVE_XMEM_WRITEBACK="1",WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS="1",
               WINEDLLOVERRIDES=";".join(n[:-4]+"=n" for n in sorted(support.SUPPORT))
                               +";d3d12_xs=n;xmem=n;d3d12=b",
               XDG_CACHE_HOME=str(out/"cache"),XDG_CONFIG_HOME=str(out/"config"))
    enabled=runtime_control.NAME in cfg["hashes"]
    if enabled:
        mvp.require(cfg["hashes"][runtime_control.NAME] in (runtime_control.SHA256,runtime_control.INTEGRATED_SHA256),"runtime identity mismatch")
    runtime_control.configure(env,enabled)
    diagnostic_environment(out,env,enabled)
    try:
        sup.run_peer(bundle/"native-host",stage/cfg["entry"],bundle,execution,env,
                     cfg["wine"],cfg["wineserver"],marker=None,observe=True,
                     guard=guard,timeout=cfg["timeout"])
    finally:
        check_stage(stage,cfg["layout"],cfg["hashes"])
        mvp.verify_bundle(bundle,revision,False)
        if revision!=v07.ACCEPTED:
            v07.require_hash(bundle/"manifest.json",cfg["bundle_manifest_sha256"])

def mount_command(out,records,config,display,*,worker_script=__file__):
    bwrap=shutil.which("bwrap")
    mvp.require(bwrap,"bubblewrap unavailable")
    # Isolate mount, network and process lifetimes. This is not a full
    # hostile-code sandbox: GPU device and desktop socket access are needed.
    stage=out/"application"
    args=[bwrap,"--die-with-parent","--new-session","--unshare-net","--unshare-pid",
          "--ro-bind","/","/","--proc","/proc","--dev","/dev",
          "--dir","/dev/shm","--tmpfs","/dev/shm","--tmpfs","/tmp",
          "--ro-bind","/tmp/.X11-unix","/tmp/.X11-unix",
          "--bind",str(out),str(out),"--tmpfs",str(stage),
          "--setenv","DISPLAY",display]
    # Give the native driver access to GPU nodes, not arbitrary host disks.
    for node in sorted(pathlib.Path("/dev").glob("nvidia*")):
        if node.name in ("nvidiactl","nvidia-modeset","nvidia-uvm","nvidia-uvm-tools","nvidia-caps") or re.fullmatch(r"nvidia[0-9]+",node.name):
            if stat.S_ISCHR(node.stat().st_mode) or node.name=="nvidia-caps" and node.is_dir():
                args.extend(["--dev-bind",str(node),str(node)])
    if pathlib.Path("/dev/dri").is_dir():
        args.extend(["--dev-bind","/dev/dri","/dev/dri"])
    for r in records:
        args.extend(["--ro-bind",r["source"],str(stage/r["name"])])
    args.extend(["--remount-ro",str(stage),"--chdir",str(out),"--",sys.executable,
                 "-E","-B",str(pathlib.Path(worker_script).resolve()),"--worker",str(config),"--authorize-initialization"])
    return args

def launch(a):
    mvp.check_revision(a.revision)
    mvp.require(a.authorize_initialization,"explicit authorized local initialization required")
    mvp.require(10<=a.timeout<=300,"initialization observation must be 10..300 seconds")
    optimized=getattr(a,"optimized_run",None)
    bundle_revision=v07.ACCEPTED
    if optimized is not None:
        import prepare_v07_integrated as integrated
        p,entry,records,bundle,compiler,hashes,_=integrated.resolve_inputs(a)
        bundle_revision=integrated.REVISION
    else:
        p,entry,records,bundle,compiler,hashes=load_inputs(a)
    out=a.out.resolve()
    if optimized is not None:
        root=optimized.resolve(strict=True)
        mvp.require(out!=root and root not in out.parents and out not in root.parents,
                    "output overlaps optimized qualification")
    selected_control=a.runtime_control or getattr(a,"runtime_qualification",None)
    if selected_control is not None:
        control=selected_control.resolve(strict=True)
        mvp.require(out!=control and control not in out.parents and out not in control.parents,
                    "output overlaps runtime control")
    for path in (entry.parent,bundle,compiler,mvp.ROOT,a.accepted_run.resolve(),
                 a.support_root.resolve(),a.preparation.resolve().parent,a.support_receipt.resolve().parent,
                 pathlib.Path("/tmp")):
        mvp.require(out!=path and path not in out.parents and out not in path.parents,"output overlaps input")
    display=os.environ.get("DISPLAY","")
    match=re.fullmatch(r":([0-9]+)(?:\.[0-9]+)?",display)
    mvp.require(match and pathlib.Path("/tmp/.X11-unix/X"+match[1]).is_socket(),
                "local X11/Xwayland pathname display required")
    auth=os.environ.get("XAUTHORITY")
    if auth:
        mvp.require(not pathlib.Path(auth).resolve().is_relative_to("/tmp"),
                    "Xauthority under isolated /tmp requires explicit review")
    wine=shutil.which("wine")
    mvp.require(wine,"system Wine unavailable")
    server=pathlib.Path(wine).parent/"wineserver"
    mvp.require(server.is_file() and os.access(server,os.X_OK),"matching wineserver unavailable")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    (out/"application").mkdir()
    cap=p["capacity_profile"]
    headroom=v07.headroom(out,cap)
    cfg={"bundle":str(bundle),"compiler":str(compiler),"entry":entry.name,"layout":records,
         "hashes":hashes,"capacity_profile":cap,"wine":wine,"wineserver":str(server),
         "timeout":a.timeout,"bundle_revision":bundle_revision,
         "bundle_manifest_sha256":sup.digest(bundle/"manifest.json")}
    config=out/"private-config.json"
    sup.atomic_json(config,cfg)
    report={"scope":"initialization_observation","revision":a.revision,
            "accepted_bundle_revision":bundle_revision,"device":v07.DEVICE,
            "bundle_manifest_sha256":cfg["bundle_manifest_sha256"],
            "headroom":headroom,"support_receipt_sha256":sup.digest(a.support_receipt),
            "initialization_approved_by_local_invocation":True,
            "runtime_control_sha256":hashes.get(runtime_control.NAME),
            "runtime_scope":("lifecycle_shared_ports_diagnostics_only"
                             if hashes.get(runtime_control.NAME)==runtime_control.INTEGRATED_SHA256
                             else "lifecycle_queue_only" if runtime_control.NAME in hashes else "not_selected"),
            "runtime_service_emulation":False,"runtime_probe":False,
            "private_scratch_requested":runtime_control.NAME in hashes,
            "title_execution_verified":False,"gameplay_verified":False,"actual_xmem_transfer_verified":False}
    try:
        args=mount_command(out,records,config,display)
        with (out/"namespace.log").open("wb") as stream:
            result=subprocess.run(args,stdout=stream,stderr=subprocess.STDOUT,
                                  timeout=a.timeout+300)
        report["namespace_exit"]=result.returncode
    except (Exception,KeyboardInterrupt) as exc:
        report["failure"]=type(exc).__name__
        raise
    finally:
        receipt=out/"execution/supervision.json"
        if receipt.is_file():
            obs=json.loads(receipt.read_text())
            report.update(supervision_sha256=sup.digest(receipt),
                          guest_started=obs.get("guest_started",False),
                          phase=obs["phase"],guest_exit=obs["guest_exit"],host_exit=obs["host_exit"],
                          observation_complete=obs.get("observation_complete",False),
                          diagnostic=obs.get("diagnostic"),failure=obs.get("failure",report.get("failure")))
        else:
            report.update(guest_started=False,phase="namespace_preflight")
        sup.atomic_json(out/"initialization.json",report)
    print(json.dumps({k:v for k,v in report.items() if k!="headroom"},indent=2))
    if not report.get("guest_started"):
        raise RuntimeError("V07 prelaunch blocker; inspect namespace.log and initialization.json")
    print("V07 OBSERVATION RECORDED gameplay_verified=0")

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker",type=pathlib.Path,help=argparse.SUPPRESS)
    for k in ("accepted-run","preparation","support-receipt","support-root","out"):
        parser.add_argument("--"+k,type=pathlib.Path)
    runtime=parser.add_mutually_exclusive_group()
    runtime.add_argument("--runtime-control",type=pathlib.Path,
                        help="Directory containing exact independently qualified legacy runtime and control log")
    runtime.add_argument("--runtime-qualification",type=pathlib.Path,
                        help="Exact locally qualified V07K runtime and three control receipts")
    parser.add_argument("--optimized-run",type=pathlib.Path,
                        help="Use the exact V07L optimized graphics qualification, together with V07K runtime")
    parser.add_argument("--revision")
    parser.add_argument("--timeout",type=int,default=120)
    parser.add_argument("--authorize-initialization",action="store_true")
    a=parser.parse_args()
    if a.worker:
        if not a.authorize_initialization:parser.error("explicit initialization authorization required")
        worker(a.worker.resolve(strict=True))
    else:
        if not all(getattr(a,k) for k in ("accepted_run","preparation","support_receipt","support_root","out","revision")):
            parser.error("all explicit local launch inputs are required")
        launch(a)

if __name__=="__main__":
    main()
