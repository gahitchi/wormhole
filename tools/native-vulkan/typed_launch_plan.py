#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Offline candidate launch preflight. Produces a plan, never launches a title."""
import argparse
import json
import pathlib
import re
import subprocess
import os

import mvp_runtime as mvp
import production_overlay as overlay
import typed_candidate as candidate
import launch_supervisor as sup

FEATURES = {
    "WORMHOLE_NATIVE_RETAIL_TYPED_GUEST":"1",
    "WORMHOLE_NATIVE_RETAIL_TYPED_ADDRESS_SYNC":"1",
    "WORMHOLE_NATIVE_RETAIL_TYPED_TEXTURE_SYNC":"1",
    "WORMHOLE_NATIVE_RETAIL_TYPED_MIXED":"1",
    "WORMHOLE_NATIVE_XG_CONTROL":"1",
    "WORMHOLE_NATIVE_RETAIL_DEPTH_TEST":"1",
    "WORMHOLE_NATIVE_DYNAMIC_PRESENT":"1",
    "WORMHOLE_NATIVE_MVP_XMEM":"1",
    "WORMHOLE_NATIVE_XMEM_ACCESS":"1",
    "WORMHOLE_NATIVE_XMEM_WRITEBACK":"1",
    "WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS":"1",
}

def private_input(path,limit):
    mvp.require(path.is_absolute() and path.is_file() and not path.is_symlink()
                and 0<path.stat().st_size<=limit,"invalid private package input")
    return {"path":str(path),"sha256":sup.digest(path),"bytes":path.stat().st_size}

def planned_environment(capacity,device,compute,bindings,raster,compiler,cache):
    mvp.require(re.fullmatch(r"[0-9a-f]{4}:[0-9a-f]{4}",device) is not None,
                "explicit hardware selector required")
    # Use the established MVP capacity checks, not caller-supplied arbitrary flags.
    expected=mvp.capacity_profile(
        int(capacity["WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB"]),
        int(capacity["WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB"]),
        int(capacity["WORMHOLE_NATIVE_GPU_ARENA_MIB"]),
        int(capacity["WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB"]),False)
    mvp.require(capacity==expected,"unexpected capacity flags")
    paths=(compute,bindings,raster,compiler,cache)
    mvp.require(all(path.is_absolute() for path in paths),"absolute configuration paths required")
    env=dict(mvp.PROFILE)
    env.update(capacity)
    env.update(FEATURES)
    env.update(WORMHOLE_REQUIRE_DEVICE_ID=device,
        WORMHOLE_NATIVE_RETAIL_COMPUTE=str(compute),
        WORMHOLE_NATIVE_RETAIL_BINDINGS=str(bindings),
        WORMHOLE_NATIVE_RETAIL_PSO=str(raster),
        WORMHOLE_NATIVE_COMPUTE_JIT_SCRIPT=str(mvp.ROOT/"tools/native-vulkan/compile_runtime_compute.py"),
        WORMHOLE_NATIVE_COMPUTE_JIT_SOURCE=str(compiler),
        WORMHOLE_NATIVE_SHADER_CACHE=str(cache),
        VK_LAYER_ENABLES="VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT")
    return env

def inventory_audit(bundle,compute,bindings):
    # No inherited loader settings, experimental flags, private RPC tokens
    # or software device selectors reach the read-only inventory command.
    env={"PATH":os.defpath,"LC_ALL":"C"}
    proc=subprocess.run([str(bundle/"retail-compute-audit"),str(compute),str(bindings)],
                        env=env,capture_output=True,check=True,timeout=60)
    mvp.require(len(proc.stdout)<=1024*1024,"oversized inventory report")
    report=json.loads(proc.stdout)
    mvp.require(report.get("schema")==1 and report.get("scope")=="static_admission_only"
                and report.get("gpu_execution_verified") is False,"unexpected inventory scope")
    rows=report.get("entries")
    mvp.require(isinstance(rows,list) and 1<=len(rows)<=64 and report.get("identities")==len(rows)
                and [row.get("index") for row in rows]==list(range(len(rows))),
                "invalid inventory rows")
    mvp.require(all(type(row.get("physical_plan")) is bool and type(row.get("static_profile_candidate")) is bool
                    and isinstance(row.get("blockers"),list) for row in rows),"invalid inventory classification")
    mvp.require(report.get("physical_plans")==sum(row["physical_plan"] for row in rows)
                and report.get("static_profile_candidates")==sum(row["static_profile_candidate"] for row in rows),
                "inventory count mismatch")
    return report

def raster_audit(bundle,path,expected_digest):
    proc=subprocess.run([str(bundle/"retail-compute-audit"),"--raster",str(path)],
                        env={"PATH":os.defpath,"LC_ALL":"C"},capture_output=True,check=True,timeout=60)
    mvp.require(len(proc.stdout)<=16384,"oversized raster audit")
    report=json.loads(proc.stdout)
    mvp.require(report.get("schema")==1 and report.get("scope")=="static_raster_admission_only"
                and report.get("package_sha256")==expected_digest
                and report.get("root_profile_supported") is True
                and report.get("gpu_execution_verified") is False
                and report.get("title_identity_verified") is False
                and type(report.get("guest_root_prefilter_matches")) is bool,
                "unexpected raster audit")
    for field in ("root_sha256","vertex_guest_sha256","fragment_guest_sha256",
                  "vertex_spirv_sha256","fragment_spirv_sha256"):
        mvp.require(isinstance(report.get(field),str) and re.fullmatch(r"[0-9a-f]{64}",report[field]),
                    "invalid raster identity")
    return report

def prepare(a):
    mvp.check_revision(a.revision)
    bundle=a.bundle.absolute()
    providers=a.overlay.absolute()
    build=candidate.verify_bundle(bundle,a.revision,a.ci_run)
    receipt=overlay.verify_overlay(providers,bundle,a.revision,True,typed_run=a.ci_run)
    compiler=a.compiler.resolve(strict=True)
    mvp.compiler_identity(compiler)
    cap=mvp.capacity_profile(a.logical_mib,a.physical_mib,a.arena_mib,a.reserve_mib,False)
    paths={name:getattr(a,name).absolute() for name in ("compute","bindings","raster")}
    limits={"compute":128*1024*1024,"bindings":1024*1024,"raster":128*1024*1024}
    inputs={name:private_input(path,limits[name]) for name,path in paths.items()}
    out=a.out.resolve()
    for raw in (bundle,providers,compiler,mvp.ROOT,*paths.values()):
        path=raw.resolve()
        mvp.require(out!=path and path not in out.parents and out not in path.parents,
                    "plan output overlaps verified input")
    mvp.require(not out.exists(),"plan output already exists")
    report=inventory_audit(bundle,paths["compute"],paths["bindings"])
    raster_report=raster_audit(bundle,paths["raster"],inputs["raster"]["sha256"])
    for name,path in paths.items():
        mvp.require(private_input(path,limits[name])==inputs[name],"private input changed during audit")
    mvp.require(candidate.verify_bundle(bundle,a.revision,a.ci_run)==build,"candidate changed")
    mvp.require(overlay.verify_overlay(providers,bundle,a.revision,True,typed_run=a.ci_run)==receipt,"overlay changed")
    env=planned_environment(cap,a.device,paths["compute"],paths["bindings"],paths["raster"],compiler,out/"shader-cache")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    plan={"format":"wormhole-v07-typed-launch-plan-v1","revision":a.revision,"ci_run":a.ci_run,
          "ci_completion_independently_verified":False,"raster_identity_verified":False,
          "raster_static_profile_supported":True,
          "raster_guest_prefilter_matches":raster_report["guest_root_prefilter_matches"],
          "combined_xmem_execution_verified":False,
          "device":a.device,"candidate_checksums_sha256":build["checksums_sha256"],
          "overlay_manifest_sha256":sup.digest(providers/"manifest.json"),
          "private_inputs":inputs,"bundle":str(bundle),"overlay":str(providers),
          "planned_environment":env,"hardware_verified":False,
          "title_execution_authorized":False,"title_execution_verified":False,
          "requires_physical_acceptance":True,
          "inventory_complete":report["static_profile_candidates"]==report["identities"]}
    sup.atomic_json(out/"private-plan.json",plan)
    sup.atomic_json(out/"compute-admission.json",report)
    sup.atomic_json(out/"raster-admission.json",raster_report)
    print("V07 TYPED LAUNCH PREFLIGHT PASS execution=0 hardware=0")
    return plan

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("bundle","overlay","compiler","compute","bindings","raster","out"):
        p.add_argument("--"+name,type=pathlib.Path,required=True)
    for name in ("revision","ci-run","device"):
        p.add_argument("--"+name,required=True)
    for name in ("logical-mib","physical-mib","arena-mib","reserve-mib"):
        p.add_argument("--"+name,type=int,required=True)
    prepare(p.parse_args())

if __name__=="__main__":
    main()
