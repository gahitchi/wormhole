#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Explicit memory policy for a freshly qualified native observer."""
import ast
import subprocess
from pathlib import Path

PROFILES=("baseline","deferred","split")
CASES={
    "deferred_image_heap_vulkan":"CORE DEFERRED_IMAGE_HEAP PASS unused=1 rollback=1 retained=1 cleanup=1",
    "pressure_image_heap_reclaim_vulkan":"CORE IMAGE_HEAP_PRESSURE PASS trims=2 live_protected=1 rematerialized=1 bytes=2048",
    "independent_image_heap_vulkan":"CORE INDEPENDENT_IMAGE_HEAP PASS partial=1 overlap=1 rollback=1 async_retire=1 bytes=2048",
    "mapped_xg_staging_pressure_vulkan":"CORE MAPPED_XG_STAGING PASS upload=1 readback=1 padding=1 pressure_rejections=2 cleanup=1",
    "shared_image_heap_async_reuse_vulkan":"CORE SHARED_IMAGE_ASYNC_REUSE PASS unrelated_placement=1 live_overlap=1 retired_reuse=1 close_retained=1 bytes=2048",
    "core_managed_residency_vulkan":"CORE MANAGED_RESIDENCY PASS evictions=2 restores=2 pending_protected=1 bytes=65536",
}

def require(ok,message):
    if not ok: raise RuntimeError(message)

def flags(profile):
    require(profile in PROFILES,"unknown memory profile")
    if profile=="baseline":return {}
    return {"WORMHOLE_NATIVE_DEFER_IMAGE_HEAPS":"1" if profile=="deferred" else "0",
            "WORMHOLE_NATIVE_SPLIT_IMAGE_HEAPS":"1" if profile=="split" else "0",
            "WORMHOLE_NATIVE_HOST_RESERVE_MIB":"1536",
            "WORMHOLE_NATIVE_SNAPSHOT_LIMIT_MIB":"16",
            "WORMHOLE_NATIVE_COMPILER_RAM_MIB":"512"}

def wrap_environment(source,profile):
    settings=flags(profile)
    if not settings:return source
    tree=ast.parse(source)
    calls=[node for node in ast.walk(tree) if isinstance(node,ast.Call)
           and isinstance(node.func,ast.Attribute) and node.func.attr=="run_peer"
           and ast.unparse(node.func.value)=="old.sup"]
    require(len(calls)==1 and len(calls[0].args)>=5,"memory profile supervisor invocation is ambiguous")
    arg=calls[0].args[4]
    original=ast.get_source_segment(source,arg)
    require(original,"missing supervisor environment")
    replacement=f"dict(({original}), **{settings!r})"
    offsets=[0]
    for line in source.splitlines(keepends=True):offsets.append(offsets[-1]+len(line.encode("utf-8")))
    start=offsets[arg.lineno-1]+arg.col_offset
    end=offsets[arg.end_lineno-1]+arg.end_col_offset
    raw=source.encode("utf-8")
    result=(raw[:start]+replacement.encode("utf-8")+raw[end:]).decode("utf-8")
    compile(result,"<memory-profile-observer>","exec")
    return result

def validate_control(name,data,validate_gpu):
    require(name in CASES,"unknown memory qualification case")
    validate_gpu(data,name)
    require(data.splitlines().count(CASES[name])==1,"missing or duplicate memory control marker: "+name)
    require("test result: ok. 1 passed; 0 failed;" in data,"memory control did not complete: "+name)

def qualify(checkout,out,cargo,manifest,env,profile,validate_gpu,digest):
    require(profile in PROFILES and profile!="baseline","explicit memory profile required")
    # Each control owns its configuration. Inherit only the candidate's
    # device selector and build environment, not the title policy.
    evidence={}
    for name in CASES:
        log=out/("candidate-memory-"+name+".log")
        with log.open("x") as stream:
            subprocess.run([*cargo,"test",*manifest,"--lib",name,"--","--ignored","--nocapture","--test-threads=1"],
                cwd=checkout,env=env,stdout=stream,stderr=subprocess.STDOUT,check=True)
        validate_control(name,log.read_text(errors="replace"),validate_gpu)
        evidence[str(log)]=digest(log)
        print(CASES[name],flush=True)
    return evidence
