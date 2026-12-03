#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Observe V07 initialization with the freshly qualified slot 71 candidate bundle."""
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

REVISION = "f8483bdb97997f83e24b5d5cd1f21b6e022d106c"
FIXTURE_BLOB = "8c9c054b114f0a56ed149ae8741b7847f89436f7"
DWORD_MARKERS = tuple(f"V07 GUEST DWORD NATIVE PASS type={type_id} exact=2 invalid=2" for type_id in (0, 2))
DWORD_PROVIDER_MARKERS = tuple(f"V07 DWORD_WRITE_RECORDED domain=native type={type_id}" for type_id in (0, 2))
DWORD_DOMAINS = tuple(f"V07 DWORD_WRITE_RECORDED domain={domain}" for domain in ("native","addressed","xmem-arena"))
DWORD_REJECT = "V07 DWORD_WRITE_REJECT domain=unknown"

TIMESTAMP_MARKER = "V07 RETAIL TIMESTAMP CONTROL PASS"
TIMESTAMP_GUEST_MARKERS = tuple(
    f"V07 GUEST_TIMESTAMP_{kind} PASS type={type_id} {suffix}"
    for type_id in (0, 2)
    for kind, suffix in (("QUERY", "invalid=3 retained=4"), ("ADDRESS", "passes=2 invalid=3"))
)
ALLOCATOR_MARKERS = tuple(f"V07 ALLOCATOR CALLBACK NATIVE PASS type={type_id} invoked=0" for type_id in (0, 2))
ALLOCATOR_PROVIDER_MARKERS = tuple(f"V07 ALLOCATOR_CALLBACK_REGISTERED type={type_id} storage=native" for type_id in (0, 2))
POOL_MARKERS = tuple(f"V07 RETAIL POOL RESET CONTROL PASS type={type_id} invalid=4 unsupported=2 resets=4" for type_id in (0, 2))
POOL_PROVIDER_MARKERS = tuple(f"V07 RETAIL_POOL_RESET_139 type={type_id} storage=native" for type_id in (0, 2))
BASELINE_CONFIG = "1774740600ef74f1f1521517e5275410920912feb2e196afcabc714913686f94"
CONTROL = "12cb71fd27fe06d8bcf51cb44892be339d14a50459d107d04ffdbf37be11e9d6"
PACKAGES = {
    "retail-pso.private.whpso": "9950eca36b86f66cdc39e1e553380ed8d42e88ccf72bf86730911f91cd068db4",
    "retail-compute.private.whcso": "2cfb6bbb1c67edc4bad1b34ba388db5e550f28c8f29d26b8fc3af057f7930701",
}
GPU = "selected_identity vendor=10de device=28e1 type=DISCRETE_GPU"
BACKEND = "MVP PROFILE accepted mask=18 backend=native-vulkan"


def metadata(path):
    return json.loads(path.read_text())


def verified_inputs(run, baseline, control, summary_sha256, manifest_sha256):
    # Fresh local receipts must be explicitly pinned by the caller. All
    # workload, bundle, baseline and provider checks below remain mandatory.
    mvp.require(all(isinstance(x,str) and re.fullmatch(r"[a-f0-9]{64}",x)
                    for x in (summary_sha256,manifest_sha256)), "exact local receipt digests required")
    v07.require_hash(run/"summary.json", summary_sha256)
    summary = metadata(run/"summary.json")
    mvp.require(summary["passed"] is True and summary["scope"] == "consolidated_launch_qualification"
                and summary["dynamic_present"] is True
                and summary["capacity_profile"] == mvp.capacity_profile(256,192,96,512,False)
                and summary["actual_xmem_transfer_verified"] is False
                and summary["title_execution_verified"] is False and summary["title_execution_authorized"] is False
                and summary["revision"] == REVISION
                and summary["device"] == v07.DEVICE and summary["software"] is False
                and summary["cargo_profile"] == "native-tuned", "hardware qualification mismatch")
    for name, key in [("execution/receipt.json", "receipt_sha256"),
                      ("execution/execution/supervision.json", "supervision_sha256"),
                      ("production-probe/receipt.json", "production_probe_sha256")]:
        v07.require_hash(run/name, summary[key])
    receipt = metadata(run/"execution/receipt.json")
    probe = metadata(run/"production-probe/receipt.json")
    mvp.require(receipt["passed"] is True and receipt["scope"] == "synthetic_consolidated_mvp_xmem"
                and receipt["revision"] == probe["revision"] == REVISION
                and receipt["supervision_sha256"] == summary["supervision_sha256"]
                and receipt["capacity_profile"] == summary["capacity_profile"]
                and receipt["dynamic_present"] is True and receipt["device"] == v07.DEVICE
                and receipt["software"] is False and receipt["backend"] == "native-vulkan"
                and receipt["cargo_profile"] == "native-tuned" and probe["passed"] is True
                and probe["scope"] == "production_provider_loader_probe", "physical workload receipt mismatch")
    # The explicitly pinned fresh summary binds receipt and supervision hashes.
    for directory, markers in (
        (run/"execution/execution", (mvp.GUEST_MARKER,
         "MVP XMEM DATAFLOW PASS compute_words=16 cross_page_bytes=64 writes=2 guards=2 leases_balanced=1")),
        (run/"production-probe/execution", (production.MARKER, production.XMEM_MARKER)),
    ):
        supervision = metadata(directory/"supervision.json")
        mvp.require({"guest.log", "host.log"}.issubset(supervision["logs"]), "missing workload logs")
        for name in ("guest.log", "host.log"):
            v07.require_hash(directory/name, supervision["logs"][name])
        counts, _, _ = sup.scan_log(directory/"guest.log", exact=markers)
        mvp.require(all(count == 1 for count in counts.values()), "missing or repeated qualification markers")
    v07.require_hash(run/"production-probe/execution/supervision.json", probe["supervision_sha256"])
    v07.require_hash(run/"production-plan/plan.json", probe["plan_sha256"])
    mvp.require(receipt["manifest_sha256"] == manifest_sha256, "physical receipt references another build")
    v07.require_hash(run/"bundle/manifest.json", manifest_sha256)
    for directory in [run/"execution/execution", run/"production-probe/execution"]:
        supervision = metadata(directory/"supervision.json")
        mvp.require(supervision["passed"] and supervision["phase"] == "complete"
                    and supervision["guest_exit"] == supervision["host_exit"] == 0, "supervisor failed")
        for name, digest in supervision["logs"].items():
            v07.require_hash(directory/name, digest)
        _, counts, _ = sup.scan_log(directory/"host.log", fragments=(GPU,BACKEND,"Vulkan validation ERROR"))
        mvp.require(counts[GPU] and counts[BACKEND] and not counts["Vulkan validation ERROR"],
                    "qualification host or validation mismatch")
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


def build_timestamp_control(out, bundle):
    source = mvp.ROOT/"crates/wormhole-vulkan/fixtures/xbox-queue-timestamp-guest.c"
    blob = subprocess.check_output(["git", "hash-object", str(source)], text=True).strip()
    mvp.require(blob == FIXTURE_BLOB, "timestamp fixture source changed")
    compiler = shutil.which("x86_64-w64-mingw32-gcc")
    mvp.require(compiler, "MinGW compiler unavailable")
    directory = out/"timestamp-input"
    directory.mkdir(mode=0o700)
    exe = directory/"xbox-queue-timestamp-guest.exe"
    subprocess.run([compiler, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror",
                    "-static-libgcc", str(source), "-luuid", "-o", str(exe)], check=True)
    shutil.copyfile(bundle/"d3d12_xs_native.dll", directory/"d3d12_xs.dll")
    hashes = {p.name: sup.digest(p) for p in directory.iterdir()}
    verify_timestamp_control(out, bundle, hashes)
    sup.atomic_json(out/"timestamp-build.json", {
        "source_blob": blob, "engine_revision": REVISION, "files": hashes,
        "compiler_version": subprocess.check_output([compiler, "--version"], text=True).splitlines()[0],
    })
    return hashes

def verify_timestamp_control(out, bundle, hashes):
    directory = out/"timestamp-input"
    mvp.require(set(hashes) == {"xbox-queue-timestamp-guest.exe", "d3d12_xs.dll"},
                "unexpected timestamp control inventory")
    mvp.require({p.name for p in directory.iterdir()} == set(hashes), "timestamp inputs changed")
    for name, digest in hashes.items():
        v07.require_hash(directory/name, digest)
    mvp.require(hashes["d3d12_xs.dll"] == sup.digest(bundle/"d3d12_xs_native.dll"),
                "timestamp provider differs from qualified engine")

def verify_timestamp_results(directory):
    lines = (directory/"guest.log").read_text(errors="replace").splitlines()
    mvp.require(all(lines.count(marker)==1 for marker in ALLOCATOR_MARKERS+ALLOCATOR_PROVIDER_MARKERS),
                "missing or repeated retail allocator control")
    mvp.require(all(lines.count(marker)==1 for marker in POOL_MARKERS),
                "missing or repeated pool reset control")
    mvp.require(all(lines.count(marker)==4 for marker in POOL_PROVIDER_MARKERS),
                "incorrect native pool reset count")
    mvp.require(all(lines.count(marker)==1 for marker in DWORD_MARKERS), "missing or repeated DWORD controls")
    mvp.require(all(lines.count(marker)==2 for marker in DWORD_PROVIDER_MARKERS), "incorrect native DWORD write count")
    frequencies = [re.fullmatch(r"V07 RETAIL_TIMESTAMP_FREQUENCY PASS queues=6 hz=([1-9][0-9]*)", line) for line in lines]
    frequencies = [int(m[1]) for m in frequencies if m]
    mvp.require(len(frequencies)==1, "missing or repeated guest frequency")
    calibrations = [re.fullmatch(r"V07 GUEST_CLOCK_CALIBRATION (PASS|UNSUPPORTED) queue=([0-5])", line) for line in lines]
    calibrations = [(int(m[2]),m[1]) for m in calibrations if m]
    mvp.require(sorted(i for i,_ in calibrations)==list(range(6)), "missing or repeated queue calibration")
    mvp.require(len({result for _,result in calibrations})==1, "inconsistent calibration support")
    host = (directory/"host.log").read_text(errors="replace").splitlines()
    native = [re.fullmatch(r"V07 QUEUE_TIMESTAMP_FREQUENCY family=[0-9]+ valid_bits=([0-9]+) period_ns=[^ ]+ hz=([0-9]+)", line) for line in host]
    native = [(int(m[1]),int(m[2])) for m in native if m]
    mvp.require(len(native)==12 and all(1<=bits<=64 and hz==frequencies[0] for bits,hz in native),
                "native and guest timestamp frequency mismatch")
    mvp.require(len({bits for bits,_ in native})==1, "inconsistent timestamp width")
    return {"frequency_hz":frequencies[0],"valid_bits":native[0][0],
            "calibration":calibrations[0][1],"queues":6,
            "native_allocator_registration_verified":True,"callback_invocation_verified":False,
            "native_pool_reset_control_verified":True,"pool_reset_counts":{"direct":4,"compute":4},
            "native_dword_control_verified":True,"dword_counts":{"direct":2,"compute":2}}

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
    cfg, records, hashes, bundle, compiler = verified_inputs(run,baseline,control,args["summary_sha256"],args["manifest_sha256"])
    out = config.parent
    stage = out/"application"
    verify_timestamp_control(out,bundle,args["timestamp_files"])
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
        timestamp_env = dict(env, WINEDLLOVERRIDES="d3d12_xs=n;d3d12=b;mscoree=d;mshtml=d")
        for key in ("WORMHOLE_TEST_TIMESTAMP_BASE","WORMHOLE_TEST_TIMESTAMP_XMEM","WORMHOLE_TEST_EXTERNAL_TIMESTAMP"):
            timestamp_env.pop(key,None)
        sup.run_peer(bundle/"native-host",out/"timestamp-input/xbox-queue-timestamp-guest.exe",bundle,
                     out/"timestamp-control",timestamp_env,cfg["wine"],cfg["wineserver"],
                     marker=TIMESTAMP_MARKER,guest_markers=TIMESTAMP_GUEST_MARKERS+ALLOCATOR_MARKERS+ALLOCATOR_PROVIDER_MARKERS+POOL_MARKERS+DWORD_MARKERS+("V07 CPU_CLZERO_COMPAT installed",),
                     host_markers=(GPU,BACKEND,"V07 QUEUE_TIMESTAMP_FREQUENCY","V07 ORDERED_TIMESTAMP_COMPLETED"),
                     guard=sample,timeout=300)
        verify_timestamp_control(out,bundle,args["timestamp_files"])
        sup.atomic_json(out/"timestamp-result.json",verify_timestamp_results(out/"timestamp-control"))
        sup.run_peer(bundle/"native-host",control/"retail-device.exe",bundle,out/"retail-control",control_env,
                     cfg["wine"],cfg["wineserver"],marker="V07 retail addressed raw SRV and UAV passed",
                     guest_markers=("V07_MVP_LINEAR_1D_CONTROL=PASS requested=0,4096 payload_each=1024",
                                    "V07_LINEAR_1D_ADDRESS_SRV=PASS kind=8 bytes=32 requested=0,4096",
                                    "V07_STRUCTURED_SRV_CONTROL=PASS slots=70,18 stride=2048,12 records=1,3"),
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
        verify_timestamp_control(out,bundle,args["timestamp_files"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker", type=Path, help=argparse.SUPPRESS)
    for k in ("run","baseline","control","out"):
        parser.add_argument("--"+k,type=Path)
    parser.add_argument("--authorize-initialization", action="store_true")
    parser.add_argument("--summary-sha256", help="Digest captured after the fresh hardware qualifier succeeded")
    parser.add_argument("--manifest-sha256", help="Digest captured after the fresh hardware qualifier succeeded")
    parser.add_argument("--check-inputs", action="store_true")
    args = parser.parse_args()
    if args.worker:
        mvp.require(args.authorize_initialization, "explicit local authorization required")
        worker(args.worker.resolve(strict=True))
        return
    mvp.require(args.run and args.baseline and args.control, "explicit inputs required")
    inputs = {k:getattr(args,k).resolve(strict=True) for k in ("run","baseline","control")}
    mvp.require(args.summary_sha256 and re.fullmatch(r"[a-f0-9]{64}",args.summary_sha256),
                "exact hardware summary digest required")
    cfg,records,_,bundle,_ = verified_inputs(**inputs,summary_sha256=args.summary_sha256,manifest_sha256=args.manifest_sha256)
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
    timestamp_files = build_timestamp_control(out,bundle)
    sup.atomic_json(config,{**{k:str(v) for k,v in inputs.items()},"summary_sha256":args.summary_sha256,
                            "manifest_sha256":args.manifest_sha256,"timestamp_files":timestamp_files})
    command = observation.mount_command(out,records,config,display,worker_script=__file__)
    report = {"scope":"v07_title_observation","engine_revision":REVISION,
              "qualified_summary_sha256":args.summary_sha256,"qualified_manifest_sha256":args.manifest_sha256,
              "title_started":False,"gameplay_verified":False}
    try:
        with (out/"namespace.log").open("wb") as log:
            proc = subprocess.run(command,stdout=log,stderr=subprocess.STDOUT,timeout=cfg["timeout"]+1200)
        report["namespace_exit"] = proc.returncode
    finally:
        for directory in ("timestamp-control","retail-control","execution"):
            supervisor = out/directory/"supervision.json"
            if supervisor.is_file():
                peer = metadata(supervisor)
                report[directory] = {k:peer.get(k) for k in ("passed","phase","guest_exit","host_exit","failure")}
                report[directory]["supervision_sha256"] = sup.digest(supervisor)
                if directory == "execution":
                    report["title_started"] = peer.get("guest_started") is True
        if (out/"timestamp-result.json").is_file():
            report["timestamp_result"] = metadata(out/"timestamp-result.json")
            report["timestamp_result_sha256"] = sup.digest(out/"timestamp-result.json")
        guest = out/"execution/guest.log"
        if guest.is_file():
            _, counts, _ = sup.scan_log(guest, fragments=("V07 CPU_CLZERO_COMPAT installed",))
            report["clzero_install_observed"] = counts["V07 CPU_CLZERO_COMPAT installed"]>0
            _, registrations, _ = sup.scan_log(guest, fragments=("V07 ALLOCATOR_CALLBACK_REGISTERED",))
            report["title_allocator_registration_markers"] = registrations["V07 ALLOCATOR_CALLBACK_REGISTERED"]
            _, reset_counts, _ = sup.scan_log(guest, fragments=POOL_PROVIDER_MARKERS)
            report["title_pool_reset_markers"] = {"direct":reset_counts[POOL_PROVIDER_MARKERS[0]],
                                                 "compute":reset_counts[POOL_PROVIDER_MARKERS[1]]}
            _, dword_counts, _ = sup.scan_log(guest, fragments=DWORD_DOMAINS+(DWORD_REJECT,))
            report["title_dword_domains"] = {domain:dword_counts[marker] for domain,marker in zip(("native","addressed","xmem-arena"),DWORD_DOMAINS)}
            report["title_dword_unknown_rejections"] = dword_counts[DWORD_REJECT]
            callers = []
            with guest.open(errors="replace") as log:
                for line in log:
                    match = re.fullmatch(r"WORMHOLE_NATIVE_RETAIL_CALLER interface=([A-Za-z0-9_]+) slot=([0-9]{1,3}) return_rva=([0-9a-f]{1,16})", line.strip())
                    if match:
                        callers.append({"interface":match[1],"slot":int(match[2]),"return_rva":"0x"+match[3]})
                        if len(callers)>=32:
                            break
            report["unsupported_callers"] = callers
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
