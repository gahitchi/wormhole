#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Repeat the pinned V07 placement observation with the physically qualified tuned bundle."""
import argparse
import json
import os
from pathlib import Path, PureWindowsPath
import re
import shutil
import subprocess
import sys
import time

import launch_supervisor as sup
import mvp_runtime as mvp
import observe_v07 as observation
import prepare_v07 as v07
import prepare_v07_integrated as integrated
import prepare_v07_support as support
import production_launch as production
import v07_runtime_control as runtime

REVISION = "f7f2ebfab668798bb00b08c276a6e8cb530f1b57"
SUMMARY = "7c6cbc26ef01cc8d2f958c7ea6bb199ac60c55b6f12d3f22e79e9afeba6a2073"
BASELINE_CONFIG = "1774740600ef74f1f1521517e5275410920912feb2e196afcabc714913686f94"
CONTROL = "a9615c5e2eb1c78ddc50173a28d459272dcb76ba4afa818fe4019e63f911246f"
PACKAGES = {
    "retail-pso.private.whpso": "9950eca36b86f66cdc39e1e553380ed8d42e88ccf72bf86730911f91cd068db4",
    "retail-compute.private.whcso": "2cfb6bbb1c67edc4bad1b34ba388db5e550f28c8f29d26b8fc3af057f7930701",
}
GPU = "selected_identity vendor=10de device=28e1 type=DISCRETE_GPU"
BACKEND = "MVP PROFILE accepted mask=18 backend=native-vulkan"


def metadata(path):
    return json.loads(path.read_text())


def verified_inputs(run, baseline, control):
    v07.require_hash(run/"summary.json", SUMMARY)
    summary = metadata(run/"summary.json")
    mvp.require(summary["passed"] and summary["revision"] == REVISION
                and summary["device"] == v07.DEVICE and summary["software"] is False
                and summary["cargo_profile"] == "native-tuned", "hardware qualification mismatch")
    for name, key in [("execution/receipt.json", "receipt_sha256"),
                      ("execution/execution/supervision.json", "supervision_sha256"),
                      ("production-probe/receipt.json", "production_probe_sha256")]:
        v07.require_hash(run/name, summary[key])
    receipt = metadata(run/"execution/receipt.json")
    probe = metadata(run/"production-probe/receipt.json")
    v07.require_hash(run/"production-probe/execution/supervision.json", probe["supervision_sha256"])
    v07.require_hash(run/"production-plan/plan.json", probe["plan_sha256"])
    v07.require_hash(run/"bundle/manifest.json", receipt["manifest_sha256"])
    for directory in [run/"execution/execution", run/"production-probe/execution"]:
        supervision = metadata(directory/"supervision.json")
        mvp.require(supervision["passed"] and supervision["phase"] == "complete"
                    and supervision["guest_exit"] == supervision["host_exit"] == 0, "supervisor failed")
        for name, digest in supervision["logs"].items():
            v07.require_hash(directory/name, digest)
    plan, bundle, compiler = production.verify_plan(run/"production-plan", accepted_revision=REVISION)
    mvp.require(bundle == run/"bundle" and plan["device"] == v07.DEVICE
                and probe["actual_xmem_loaded"] and probe["actual_xmem_transfer_verified"] is False,
                "physical provider mismatch")
    manifest = mvp.verify_bundle(bundle, REVISION, False)
    v07.require_hash(baseline/"observation/private-config.json", BASELINE_CONFIG)
    cfg = metadata(baseline/"observation/private-config.json")
    for name, digest in PACKAGES.items():
        v07.require_hash(baseline/name, digest)
    v07.require_hash(control/"retail-device.exe", CONTROL)
    v07.require_hash(control/"d3d12_xs.dll", manifest["files"]["d3d12_xs_native.dll"])
    mvp.require({p.name for p in control.iterdir()} == {"retail-device.exe", "d3d12_xs.dll"},
                "unexpected retail control input")
    mvp.require(Path(cfg["compiler"]) == compiler and cfg["capacity_profile"] == mvp.capacity_profile(4096,3072,2048,512,False),
                "title compiler or capacity changed")
    records = integrated.replace_providers(cfg["layout"], run/"production-plan/providers")
    hashes = dict(cfg["hashes"], **{"d3d12_xs.dll": manifest["files"]["d3d12_xs_native.dll"]})
    for row in records:
        source = Path(row["source"])
        stat = source.stat()
        mvp.require((stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns) ==
                    tuple(row[k] for k in ("device","inode","size","mtime_ns")), "baseline layout changed")
        if row["name"] in hashes:
            v07.require_hash(source, hashes[row["name"]])
    return cfg, records, hashes, bundle, compiler


def sample(directory):
    observation.guard(directory)
    with (directory/"process-samples.jsonl").open("a") as out:
        processes = []
        for stat in Path("/proc").glob("[0-9]*/stat"):
            try:
                raw = stat.read_text()
                name, fields = raw.rsplit(") ", 1)
                name = name.split(" (", 1)[1]
                if name not in ("native-host", "wineserver") and ".exe" not in name and not name.startswith("game_scarlett"):
                    continue
                f = fields.split()
                processes.append([int(stat.parent.name), name, int(f[11])+int(f[12]), int(f[21])*os.sysconf("SC_PAGE_SIZE")])
            except (FileNotFoundError, ProcessLookupError, PermissionError):
                continue
        gpu = subprocess.check_output(["nvidia-smi", "--query-gpu=pci.device_id,memory.free,utilization.gpu",
                                       "--format=csv,noheader,nounits"], text=True, timeout=5)
        rows = [line.split(",") for line in gpu.splitlines() if line.lower().startswith("0x28e110de,")]
        mvp.require(len(rows) == 1, "RTX telemetry unavailable")
        free = int(rows[0][1])
        out.write(json.dumps({"monotonic_ns":time.monotonic_ns(),"clock_ticks_per_second":os.sysconf("SC_CLK_TCK"),
                              "process_pid_comm_cpu_ticks_rss_bytes":processes,"gpu_free_mib":free,
                              "gpu_utilization_pct":int(rows[0][2])})+"\n")
        mvp.require(free >= 256, "low available VRAM")


def worker(config):
    args = metadata(config)
    run, baseline, control = (Path(args[k]) for k in ("run","baseline","control"))
    cfg, records, hashes, bundle, compiler = verified_inputs(run,baseline,control)
    out = config.parent
    stage = out/"application"
    observation.check_stage(stage,records,hashes)
    env = mvp.environment(os.environ,out/"execution",bundle,compiler,False,v07.DEVICE)
    env.update(cfg["capacity_profile"], WORMHOLE_NATIVE_DYNAMIC_PRESENT="1", WORMHOLE_NATIVE_MVP_XMEM="1",
               WORMHOLE_NATIVE_XMEM_ACCESS="1", WORMHOLE_NATIVE_XMEM_WRITEBACK="1", WORMHOLE_NATIVE_RAYTRACE="1",
               WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS="1", XDG_CACHE_HOME=str(out/"cache"), XDG_CONFIG_HOME=str(out/"config"),
               WINEDLLOVERRIDES=";".join(n[:-4]+"=n" for n in sorted(support.SUPPORT))+";d3d12_xs=n;xmem=n;d3d12=b;XboxBvhBuilder=n")
    runtime.configure(env, True)
    observation.diagnostic_environment(out,env,True)
    env["TUXBOX_WINE_PACKAGE_DRIVE"] = str(stage)
    control_env = dict(env, WORMHOLE_NATIVE_XG_CONTROL="1", WORMHOLE_RETAIL_CONTROL_XMEM="Z:"+str(PureWindowsPath(stage/"xmem.dll")))
    control_env["WINEDLLOVERRIDES"] += ";mscoree=d;mshtml=d"
    host_markers = [GPU,BACKEND]
    for alignment in (0,4096):
        for direction in ("UPLOAD","READBACK"):
            host_markers.append(f"V07 MVP_LINEAR_1D_{direction} format=29 requested={alignment} storage=1024")
    try:
        sup.run_peer(bundle/"native-host",control/"retail-device.exe",bundle,out/"retail-control",control_env,
                     cfg["wine"],cfg["wineserver"],marker="V07 retail addressed raw SRV and UAV passed",
                     guest_markers=("V07_MVP_LINEAR_1D_CONTROL=PASS requested=0,4096 payload_each=1024",
                                    "V07_LINEAR_1D_ADDRESS_SRV=PASS kind=8 bytes=32 requested=0,4096"),
                     host_markers=host_markers,guard=sample,timeout=600)
        env.update(WORMHOLE_NATIVE_RETAIL_PSO=str(baseline/"retail-pso.private.whpso"),
                   WORMHOLE_NATIVE_RETAIL_COMPUTE=str(baseline/"retail-compute.private.whcso"),
                   WORMHOLE_NATIVE_COMPILER_TIMINGS="1", WORMHOLE_NATIVE_PIPELINE_TIMINGS="1")
        sup.run_peer(bundle/"native-host",stage/cfg["entry"],bundle,out/"execution",env,
                     cfg["wine"],cfg["wineserver"],marker=None,observe=True,
                     guard=sample,host_markers=(GPU,BACKEND),timeout=cfg["timeout"])
    finally:
        observation.check_stage(stage,records,hashes)
        mvp.verify_bundle(bundle,REVISION,False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker", type=Path, help=argparse.SUPPRESS)
    for k in ("run","baseline","control","out"):
        parser.add_argument("--"+k,type=Path)
    parser.add_argument("--authorize-initialization", action="store_true")
    parser.add_argument("--check-inputs", action="store_true")
    args = parser.parse_args()
    if args.worker:
        mvp.require(args.authorize_initialization, "explicit local authorization required")
        worker(args.worker.resolve(strict=True))
        return
    mvp.require(args.run and args.baseline and args.control, "explicit inputs required")
    inputs = {k:getattr(args,k).resolve(strict=True) for k in ("run","baseline","control")}
    cfg,records,_,_,_ = verified_inputs(**inputs)
    if args.check_inputs:
        print("V07 title inputs verified")
        return
    mvp.require(args.authorize_initialization and args.out, "explicit initialization and output required")
    out = args.out.resolve()
    for path in [*inputs.values(),mvp.ROOT,Path("/tmp"),*(Path(r["source"]) for r in records)]:
        mvp.require(out != path and path not in out.parents and out not in path.parents, "output overlaps inputs")
    display = os.environ.get("DISPLAY","")
    match = re.fullmatch(r":([0-9]+)(?:\.[0-9]+)?",display)
    mvp.require(match and Path("/tmp/.X11-unix/X"+match[1]).is_socket(), "local X display required")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    (out/"application").mkdir()
    sup.atomic_json(out/"headroom.json",v07.headroom(out,cfg["capacity_profile"]))
    config = out/"private-config.json"
    sup.atomic_json(config,{k:str(v) for k,v in inputs.items()})
    command = observation.mount_command(out,records,config,display,worker_script=__file__)
    report = {"scope":"v07_title_observation","engine_revision":REVISION,
              "qualified_summary_sha256":SUMMARY,"title_started":False,"gameplay_verified":False}
    try:
        with (out/"namespace.log").open("wb") as log:
            proc = subprocess.run(command,stdout=log,stderr=subprocess.STDOUT,timeout=cfg["timeout"]+900)
        report["namespace_exit"] = proc.returncode
    finally:
        for directory in ("retail-control","execution"):
            supervisor = out/directory/"supervision.json"
            if supervisor.is_file():
                peer = metadata(supervisor)
                report[directory] = {k:peer.get(k) for k in ("passed","phase","guest_exit","host_exit","failure")}
                report[directory]["supervision_sha256"] = sup.digest(supervisor)
                if directory == "execution":
                    report["title_started"] = peer.get("guest_started") is True
        host = out/"execution/host.log"
        if host.is_file():
            _, counts, _ = sup.scan_log(host,fragments=(GPU,BACKEND,"V06S PRESENT PASS","Vulkan validation ERROR"))
            report["native_rtx_workload_observed"] = counts[GPU]>0 and counts[BACKEND]>0
            report["successful_presents"] = counts["V06S PRESENT PASS"]
            report["vulkan_validation_errors"] = counts["Vulkan validation ERROR"]
        devices = out/"execution/wine-prefix/dosdevices"
        for drive, target in [("g:","application"),("t:","diagnostics")]:
            link = devices/drive
            report[drive[0]+"_mapping_verified"] = link.is_symlink() and link.resolve() == out/target
        sup.atomic_json(out/"initialization.json", report)
        print("V07 observation directory",out,flush=True)
    raise SystemExit(proc.returncode)


if __name__ == "__main__":
    main()
