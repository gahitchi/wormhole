#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Reuse exact original shader candidates in the real native PSO library format.
Private local inputs only. Physical creation is not shader execution/admission.
Never choose between distinct unresolved wave variants.
"""
import argparse
from collections import Counter, defaultdict
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess
from replay_title_pipelines import load, replay, require, shader_parts
from qualify_title_shader_corpus import chunks, explicit_wave

LIMIT=1024*1024

def sha(data):
    return hashlib.sha256(data).hexdigest()

def bounded(p, limit=LIMIT):
    require(p.is_file() and not p.is_symlink() and 0<p.stat().st_size<=limit,"invalid input: "+str(p))
    with p.open("rb") as f:
        data=f.read(limit+1)
    require(0<len(data)<=limit,"input extent")
    return data

def pack(parts):
    require(len(parts)==5 and all(0<len(b)<=LIMIT for b in parts),"package extent")
    return b"WHPSO1\0\0"+struct.pack("<5I",*map(len,parts))+b"".join(parts)

def choose(original, variants):
    try:
        wave=explicit_wave(chunks(original))
    except (RuntimeError, ValueError, struct.error):
        return None,"original_metadata_rejected"
    eligible=[r for r in variants if wave is None or r["wave"]==wave]
    modules={r["module_sha256"]:r for r in eligible}
    if not modules:return None,"missing_matching_candidate"
    if len(modules)!=1:return None,"ambiguous_distinct_modules"
    return next(iter(modules.values())),"unique_candidate"

def manifest_candidates(path, needed):
    path=path.resolve(strict=True)
    data=json.loads(bounded(path,4*LIMIT))
    require(data.get("scope")=="unadmitted_original_shader_candidates","candidate manifest scope")
    for row in data["modules"]:
        key=(row["role"],row["container_sha256"])
        if key not in needed:continue
        rel=Path(row["path"])
        require(not rel.is_absolute() and ".." not in rel.parts,"candidate relative path")
        root=path.parent.parent
        module=(root/rel).resolve(strict=True)
        require(root in module.parents,"candidate outside manifest directory")
        b=bounded(module)
        require(sha(b)==row["module_sha256"] and row["wave"] in (32,64),"candidate identity mismatch")
        if subprocess.run(["spirv-val","--target-env","vulkan1.3",str(module)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL).returncode:
            continue
        yield key,dict(row,module=str(module))

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--capture",type=Path,required=True)
    p.add_argument("--translations",type=Path,required=True)
    p.add_argument("--host",type=Path,required=True)
    p.add_argument("--host-sha256",required=True)
    p.add_argument("--out",type=Path,required=True)
    p.add_argument("--require-device",default="10de:28e1")
    a=p.parse_args()
    require(re.fullmatch(r"[a-f0-9]{64}",a.host_sha256) is not None,"host hash")
    host=a.host.resolve(strict=True)
    require(sha(bounded(host,128*LIMIT))==a.host_sha256,"host identity mismatch")
    require(re.fullmatch(r"[a-f0-9]{4}:[a-f0-9]{4}",a.require_device) is not None,"device identity")
    capture=a.capture.resolve(strict=True)
    require(capture.is_dir() and not capture.stat().st_mode&0o077,"capture root must be private")
    sessions=sorted(capture.glob("session-*"))
    require(sessions and all(s.is_dir() and not s.is_symlink() and not s.stat().st_mode&0o077 for s in sessions),"private session directories")
    files=[f for s in sessions for f in sorted(s.glob("*.whpc"))]
    require(0<len(files)<=4096 and sum(f.stat().st_size for f in files)<=256*LIMIT,"capture bounds")
    records=[];originals={};pairs={}
    for f in files:
        rec=load(f)
        parts=shader_parts(rec[2],rec[3])
        if tuple(r for r,_ in parts)!=("root","vs","ps"):continue
        root,vs,ps=(b for _,b in parts)
        ids=tuple(sha(x) for x in (root,vs,ps))
        pairs[ids]=(root,vs,ps)
        originals["vs",ids[1]]=vs;originals["ps",ids[2]]=ps
        records.append((rec,ids))
    require(records and len(pairs)<=128,"graphics library pair bounds")
    tr=a.translations.resolve(strict=True)
    reuse=json.loads(bounded(tr/"reuse.json",4*LIMIT))
    manifests=set()
    for row in reuse:
        key=(row["role"],row["container_sha256"])
        if key not in originals:continue
        module=Path(row["module"]).resolve(strict=True)
        manifests.add(module.parent/"manifest.json")
    fresh=tr/"translated/candidates/manifest.json"
    if fresh.is_file():manifests.add(fresh)
    variants=defaultdict(list)
    for m in sorted(manifests):
        for key,row in manifest_candidates(m,originals):
            variants[key].append(row)
    selection={k:choose(b,variants[k]) for k,b in originals.items()}
    out=a.out.resolve();os.umask(0o077);out.mkdir(mode=0o700,exist_ok=False)
    library=out/"pso-library";library.mkdir(mode=0o700)
    logs=out/"replay";logs.mkdir(mode=0o700)
    packages={};status={};total=0
    for ids,(root,vs,ps) in pairs.items():
        v,vr=selection["vs",ids[1]];f,fr=selection["ps",ids[2]]
        row=dict(root_sha256=ids[0],vs_sha256=ids[1],ps_sha256=ids[2],vs_status=vr,ps_status=fr)
        status[ids]=row
        if v is None or f is None:continue
        vm=bounded(Path(v["module"]));fm=bounded(Path(f["module"]))
        require(sha(vm)==v["module_sha256"] and sha(fm)==f["module_sha256"],"module changed")
        data=pack((root,vs,ps,vm,fm));total+=len(data)
        require(total<=64*LIMIT,"library byte budget")
        name=sha(data)+".whpso"
        (library/name).write_bytes(data)
        packages[ids]=name
        row.update(package=name,vs_module_sha256=sha(vm),ps_module_sha256=sha(fm))
    # Reuse the production RPC creation path on the exact captured requests.
    # No shader substitution, title process, draws, presentation or guessed
    # input semantics. WHPSO1 has no named vertex-input map.
    for k in list(os.environ):
        if k.startswith("WORMHOLE_NATIVE_") or k in ("WORMHOLE_REQUIRE_DEVICE_ID","WORMHOLE_REQUIRE_CPU_DEVICE","VK_DRIVER_FILES","VK_ICD_FILENAMES","VK_INSTANCE_LAYERS"):
            os.environ.pop(k,None)
    os.environ.update(WORMHOLE_NATIVE_RETAIL_PSO_LIBRARY=str(out),
        WORMHOLE_REQUIRE_DEVICE_ID=a.require_device,WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING="1",
        WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB="128",WORMHOLE_NATIVE_GPU_ARENA_MIB="16",
        WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS="1")
    results=[];seen=set()
    vendor,device=a.require_device.split(":")
    identity=f"selected_identity vendor={vendor} device={device} type=DISCRETE_GPU"
    for rec,ids in records:
        if rec[0] in seen:continue
        seen.add(rec[0])
        if ids not in packages:
            results.append(dict(sha256=rec[0],opcode=rec[2],outcome="unresolved_candidate"))
            continue
        row=replay(host,out,logs,rec,60)
        log=(logs/(rec[0]+".log")).read_text(errors="replace")
        row["physical_identity_verified"]=identity in log
        row["validation_errors"]=log.count("Vulkan validation ERROR")
        ok=row["status"]==0 and row["host_exit"]==0 and "error" not in row and row["physical_identity_verified"] and row["validation_errors"]==0
        row["outcome"]="pipeline_created" if ok else "rejected"
        results.append(row)
        print(json.dumps(row,separators=(",",":")),flush=True)
    summary=dict(scope="private_exact_graphics_candidate_library",captured_graphics_requests=len(records),unique_pairs=len(pairs),unique_stages=len(originals),
        stage_selection=dict(Counter(reason for _,reason in selection.values())),packages=len(packages),
        outcomes=dict(Counter(r["outcome"] for r in results)),host_sha256=a.host_sha256,device=a.require_device,
        retail_draw_admitted=False,gameplay_verified=False)
    (out/"receipt.json").write_text(json.dumps(dict(summary, pairs=list(status.values()),results=results),indent=2)+"\n")
    print(json.dumps(summary,indent=2),flush=True)
    return 0 if results and all(r["outcome"]=="pipeline_created" for r in results) else 1

if __name__=="__main__":
    raise SystemExit(main())
