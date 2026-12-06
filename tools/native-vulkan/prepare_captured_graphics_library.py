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
from replay_title_pipelines import MAGIC, load, replay, require, shader_parts
from qualify_title_shader_corpus import chunks, explicit_wave
from qualify_leonida_compiler import PIN,TREE,TRANSLATOR
from captured_graphics_abi import unpack_package,stage_info,semantic_map,pack_semantic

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
    modules={}
    for r in eligible:
        old=modules.get(r["module_sha256"])
        if old is None or r.get("pinned_register_contract"):modules[r["module_sha256"]]=r
    if not modules:return None,"missing_matching_candidate"
    if len(modules)!=1:return None,"ambiguous_distinct_modules"
    return next(iter(modules.values())),"unique_candidate"

def pinned_candidate_keys(path):
    # Legacy manifests have no compiler pin. Corroborate every module
    # against the sibling full corpus receipt, including exact decode,
    # original container identity, candidate path, wave and module hash.
    # Do not infer the compiler from the filename or module producer ID.
    receipt=path.parent.parent/"receipt.json"
    if not receipt.is_file() or receipt.is_symlink():return set()
    try:
        r=json.loads(bounded(receipt,64*LIMIT))
        if (r.get("scope"),r.get("compiler_pin"),r.get("compiler_tree"),r.get("translator_blob"))!=(
                "original_local_shader_corpus_analysis",PIN,TREE,TRANSLATOR):return set()
        return {(s["role"],s["container_sha256"],a["wave"],t["module_sha256"],t["private_candidate"])
            for s in r["shaders"] for a in s["attempts"] for t in [a.get("translation",{})]
            if (a.get("exact") or
                (a.get("listing_path_kind")=="independent_exact" and a.get("independent_decode",{}).get("status")=="exact_agreement") or
                (a.get("listing_path_kind")=="literal_nop_prefix" and a.get("nop_prefix_recovery",{}).get("status")=="exact_prefix_recovery")) and
               t.get("candidate_validated") and t.get("spirv_valid") and
               t.get("private_candidate") and t.get("module_sha256") and "wave" in a}
    except (OSError,ValueError,RuntimeError,KeyError,TypeError):return set()

def manifest_candidates(path, needed):
    path=path.resolve(strict=True)
    data=json.loads(bounded(path,4*LIMIT))
    require(data.get("scope")=="unadmitted_original_shader_candidates","candidate manifest scope")
    pinned=pinned_candidate_keys(path)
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
        proven=(*key,row["wave"],row["module_sha256"],row["path"]) in pinned
        yield key,dict(row,module=str(module),pinned_register_contract=proven)

def combined_graphics_records(records, guest_records):
    """Replay complete normalized guest-only profiles through the actual RPC.
    A guest capture has no session mask. Use the independently captured
    graphics session mask only if unique; never manufacture a feature mask.
    Deduplicate by the exact WHPC wire, not by shader identity.
    """
    seen=set()
    merged=[]
    for rec,ids in records:
        if rec[0] not in seen:
            merged.append((rec,ids))
            seen.add(rec[0])
    if not guest_records:
        return merged,0
    masks={rec[1] for rec,_ in records if rec[2]==112}
    if not masks:
        masks={rec[1] for rec,_ in records}
    require(len(masks)==1,"guest profile replay requires one observed graphics session mask")
    mask=next(iter(masks))
    require(mask&2 and not mask&~63,"guest profile replay graphics session mask")
    added=0
    for digest,body,ids in guest_records:
        require(digest==sha(body),"guest profile identity mismatch")
        rec_id=sha(MAGIC+struct.pack("<3I",mask,112,len(body))+body)
        if rec_id in seen:
            continue
        merged.append(((rec_id,mask,112,body),ids))
        seen.add(rec_id)
        added+=1
    return merged,added

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--capture",type=Path,required=True)
    p.add_argument("--translations",type=Path,required=True)
    p.add_argument("--guest-capture",type=Path,help="include complete guest-normalized profile requests in split-ABI pass")
    p.add_argument("--existing-package",action="append",default=[],metavar="PATH=SHA256",
                   help="exact independently retained package; replayed before newly translated candidates")
    p.add_argument("--existing-package-root",type=Path,action="append",default=[],
                   help="bounded scan of own retained package files; exact matches are physically replayed before reuse")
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
    # The host capture has ordinary requests; guest capture additionally
    # retains complete raw profile requests that never reached the host.
    guest_records=[]
    if a.guest_capture:
        root=a.guest_capture.resolve(strict=True)
        require(root.is_dir() and not root.stat().st_mode&0o077,"guest capture root private")
        dirs=sorted(root.glob("pso-*-*"))
        require(len(dirs)<=512,"guest capture count")
        for d in dirs:
            require(d.is_dir() and not d.is_symlink(),"guest capture directory")
            f=d/"profile-request.bin"
            if not f.is_file():continue
            body=bounded(f,3*LIMIT+4096)
            parts=shader_parts(112,body)
            if tuple(r for r,_ in parts)!=("root","vs","ps"):continue
            originals_pair=tuple(b for _,b in parts)
            # Corroborate the profile's embedded stage data with the
            # independently captured exact constructor blobs.
            if not all((d/name).is_file() and not (d/name).is_symlink() and bounded(d/name)==b
                       for name,b in zip(("root.dxbc","vs.dxbc","ps.dxbc"),originals_pair)):
                continue
            ids=tuple(sha(x) for x in originals_pair)
            pairs[ids]=originals_pair
            originals["vs",ids[1]]=originals_pair[1];originals["ps",ids[2]]=originals_pair[2]
            guest_records.append((sha(body),body,ids))
    require(records and len(pairs)<=512,"graphics pair bounds")
    replay_records,guest_only_requests=combined_graphics_records(records,guest_records)
    require(len(replay_records)<=4608,"combined graphics request bounds")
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
    private=out/"candidates";private.mkdir(mode=0o700)
    logs=out/"replay";logs.mkdir(mode=0o700)
    packages={};status={};total=0;split={};variants_existing=defaultdict(dict)
    for item in a.existing_package:
        name,sep,expected=item.rpartition("=")
        require(sep and re.fullmatch(r"[a-f0-9]{64}",expected),"existing package pin")
        data=bounded(Path(name),6*LIMIT)
        require(sha(data)==expected,"existing package hash mismatch")
        parts=unpack_package(data);ids=tuple(sha(x) for x in parts[:3])
        if ids in pairs:variants_existing[ids][expected]=data
    # Scan only caller-selected local roots and candidate-looking files.
    # Never fetch a repository or examine the title's content directory.
    scanned=0
    for root in a.existing_package_root:
        root=root.resolve(strict=True)
        require(root.is_dir(),"existing package root")
        for directory,dirs,names in os.walk(root,followlinks=False):
            dirs[:]=[d for d in dirs if d not in (".git","target","candidate-target","prefix","wine-prefix","drive_c","deps","build","incremental") and not d.startswith("gameplay-pipelines.")]
            for name in names:
                if not (name.endswith(".whpso") or "pso" in name.lower() or "package" in name.lower()):continue
                f=Path(directory)/name
                if f.is_symlink() or not f.is_file() or not 28<=f.stat().st_size<=6*LIMIT:continue
                with f.open("rb") as stream:
                    if stream.read(8) not in (b"WHPSO1\0\0",b"WHPSO2\0\0"):continue
                scanned+=1;require(scanned<=512,"existing package scan limit")
                try:
                    data=bounded(f,6*LIMIT);parts=unpack_package(data);ids=tuple(sha(x) for x in parts[:3])
                    if ids in pairs:variants_existing[ids][sha(data)]=data
                except (OSError,ValueError,RuntimeError,struct.error):continue
    for ids,(root,vs,ps) in pairs.items():
        v,vr=selection["vs",ids[1]];f,fr=selection["ps",ids[2]]
        row=dict(root_sha256=ids[0],vs_sha256=ids[1],ps_sha256=ids[2],vs_status=vr,ps_status=fr)
        status[ids]=row
        if v is None or f is None:continue
        vm=bounded(Path(v["module"]));fm=bounded(Path(f["module"]))
        require(sha(vm)==v["module_sha256"] and sha(fm)==f["module_sha256"],"module changed")
        try:
            vi,fi=stage_info(vm),stage_info(fm)
            require(vi["model"]==0 and fi["model"]==4,"stage mismatch")
        except (RuntimeError,ValueError,struct.error) as exc:
            row["abi_reject"]=str(exc);continue
        wire=None
        try:
            try:
                wire=semantic_map(vs,vm)
                row["semantic_map"]="explicit_original_and_compiler_semantics"
            except RuntimeError:
                if not v.get("pinned_register_contract"):raise
                wire=semantic_map(vs,vm,pinned_register_contract=True)
                row["semantic_map"]="pinned_isg1_register_location"
        except (RuntimeError,ValueError,struct.error) as exc:
            row["semantic_map"]=str(exc)
        data=pack_semantic((root,vs,ps,vm,fm),wire) if wire is not None else pack((root,vs,ps,vm,fm))
        total+=len(data);require(total<=64*LIMIT,"candidate byte budget")
        name=sha(data)+".whpso"
        path=private/name;path.write_bytes(data)
        row.update(package=name,vs_module_sha256=sha(vm),ps_module_sha256=sha(fm))
        if vi["push"] or fi["push"]:
            row["abi"]="split_bindless"
            split[ids]=(vm,fm,wire,path)
        else:
            row["abi"]="ordinary"
            variants_existing[ids].setdefault(sha(data),data)
    # Reuse the production RPC creation path on the exact captured requests.
    # No shader substitution, title process, draws, presentation or guessed
    # input semantics. WHPSO1 has no named vertex-input map. Complete guest
    # profiles are replayed with the independently observed session mask.
    for k in list(os.environ):
        if k.startswith("WORMHOLE_NATIVE_") or k in ("WORMHOLE_REQUIRE_DEVICE_ID","WORMHOLE_REQUIRE_CPU_DEVICE","VK_DRIVER_FILES","VK_ICD_FILENAMES","VK_INSTANCE_LAYERS"):
            os.environ.pop(k,None)
    os.environ.update(WORMHOLE_REQUIRE_DEVICE_ID=a.require_device,WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING="1",
        WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB="128",WORMHOLE_NATIVE_GPU_ARENA_MIB="16",
        WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS="1")
    results=[];seen=set()
    vendor,device=a.require_device.split(":")
    identity=f"selected_identity vendor={vendor} device={device} type=DISCRETE_GPU"
    def replay_package(data,rec,ids):
        digest=sha(data);path=private/(digest+".whpso")
        if not path.exists():path.write_bytes(data)
        os.environ["WORMHOLE_NATIVE_RETAIL_PSO"]=str(path)
        location=logs/digest;location.mkdir(exist_ok=True)
        row=replay(host,out,location,rec,60)
        log=(location/(rec[0]+".log")).read_text(errors="replace")
        row["physical_identity_verified"]=identity in log
        row["validation_errors"]=log.count("Vulkan validation ERROR")
        ok=row["status"]==0 and row["host_exit"]==0 and "error" not in row and row["physical_identity_verified"] and row["validation_errors"]==0
        row["outcome"]="pipeline_created" if ok else "rejected"
        row["package_sha256"]=digest
        return row
    # Choose the retained exact package by actual creation receipts, not by
    # candidate age or hash ordering. Preserve previously successful states.
    groups=defaultdict(list)
    for rec,ids in replay_records:
        if rec[0] in seen:continue
        seen.add(rec[0]);groups[ids].append(rec)
    for ids,requests in groups.items():
        choices=variants_existing[ids]
        # Bound local candidate replay. Prefer explicitly pinned existing
        # packages via insertion order; a failing candidate never replaces a
        # package which creates more real variants.
        best=None
        require(len(choices)<=16,"too many exact package alternatives")
        for digest,data in choices.items():
            batch=[replay_package(data,rec,ids) for rec in requests]
            score=sum(r["outcome"]=="pipeline_created" for r in batch)
            if best is None or score>best[0]:best=(score,digest,data,batch)
            if score==len(requests):break
        if best and best[0]:
            score,digest,data,batch=best
            require(len(packages)<128,"active ordinary library count")
            (library/(digest+".whpso")).write_bytes(data)
            packages[ids]=digest+".whpso"
            status[ids]["selected_ordinary_package"]=digest
            status[ids]["ordinary_variants_created"]=score
            results.extend(batch)
        elif best:results.extend(best[3])
        else:
            results.extend(dict(sha256=rec[0],opcode=rec[2],outcome="split_argument_abi_required" if ids in split else "unresolved_candidate") for rec in requests)
    os.environ.pop("WORMHOLE_NATIVE_RETAIL_PSO",None)
    split_rows=[];seen_profile=set()
    # Raw modules use the already implemented native split-layout pipeline
    # constructor and original normalized state, not the ordinary root path.
    profiles=[(sha(rec[3]),rec[3],ids) for rec,ids in records if rec[2]==112]+guest_records
    for digest,body,ids in profiles:
        if digest in seen_profile or ids not in split:continue
        seen_profile.add(digest)
        vm,fm,wire,package=split[ids]
        # Opcode 112 carries named-input extent at byte 140.
        named=struct.unpack_from("<I",body,140)[0]
        if named and wire is None:
            split_rows.append(dict(profile_sha256=digest,outcome="semantic_evidence_missing"));continue
        work=private/digest;work.mkdir()
        (work/"request.bin").write_bytes(body)
        # Reuse immutable package module files across variants rather
        # than replicate every shader binary for every PSO.
        for stage,module in (("vs",vm),("ps",fm)):
            shared=private/(sha(module)+".spv")
            if not shared.exists():shared.write_bytes(module)
            os.link(shared,work/(stage+".spv"))
        if named:(work/"input.sem").write_bytes(wire)
        cmd=[str(host),"--graphics-pair-pipeline",str(work/"request.bin"),str(work/"vs.spv"),str(work/"ps.spv"),str(work/"input.sem") if named else "-"]
        try:
            r=subprocess.run(cmd,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=60)
            log=r.stdout.decode(errors="replace");code=r.returncode
        except subprocess.TimeoutExpired as e:
            log=(e.stdout or b"").decode(errors="replace");code=-1
        (work/"pipeline.log").write_text(log)
        passed=code==0 and identity in log and "V07 ORIGINAL_PIPELINE_CREATE PASS" in log and "Vulkan validation ERROR" not in log
        error=next((line for line in reversed(log.splitlines()) if "HOST FAIL:" in line),"")
        split_rows.append(dict(profile_sha256=digest,package_sha256=package.stem,
            outcome="split_pipeline_created" if passed else "split_pipeline_rejected",exit=code,
            reason=error[:512],physical_identity_verified=identity in log,validation_errors=log.count("Vulkan validation ERROR")))
    # Existing metadata-derived argument preparation is distinct from
    # driver creation. Execute it once per exact pair; do not convert either
    # success into draw admission. Reuse the same module bytes.
    argument_rows=[];raw_argument_rows=[]
    os.environ["WORMHOLE_NATIVE_GRAPHICS_ARGUMENT_NORMALIZE"]="1"
    for ids,(_,_,_,package) in split.items():
        try:
            proc=subprocess.run([str(host),"--graphics-argument-preflight",str(package),"-"],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=120)
            log=proc.stdout.decode(errors="replace");code=proc.returncode
        except subprocess.TimeoutExpired as e:
            log=(e.stdout or b"").decode(errors="replace");code=-1
        (private/(package.stem+".arguments.log")).write_text(log)
        argument_rows.append(dict(package_sha256=package.stem,structural_pass=code==0 and "V07 GRAPHICS_ARGUMENT_PREFLIGHT PASS" in log,exit=code))
        # Raw physical provenance and logical register resolution are
        # independent. Record both; never count a raw plan as an executed draw.
        try:
            proc=subprocess.run([str(host),"--graphics-argument-preflight",str(package),"--raw-metadata"],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=120)
            rawlog=proc.stdout.decode(errors="replace");rawcode=proc.returncode
        except subprocess.TimeoutExpired as e:
            rawlog=(e.stdout or b"").decode(errors="replace");rawcode=-1
        (private/(package.stem+".raw-arguments.log")).write_text(rawlog)
        raw_argument_rows.append(dict(package_sha256=package.stem,
            structural_pass=rawcode==0 and "V07 RAW_GRAPHICS_ARGUMENT_PLAN PASS" in rawlog,exit=rawcode,
            reason=next((line[:512] for line in reversed(rawlog.splitlines()) if "HOST FAIL:" in line),"")))
    split_library=out/"split-library"/"pso-library"
    split_library.mkdir(parents=True,mode=0o700)
    qualified_raw={r["package_sha256"] for r in raw_argument_rows if r["structural_pass"]}
    qualified_pipelines={r["package_sha256"] for r in split_rows if r["outcome"]=="split_pipeline_created" and r["physical_identity_verified"] and r["validation_errors"]==0}
    split_packages=0
    for ids,(_,_,wire,package) in split.items():
        if wire is None or package.stem not in qualified_raw & qualified_pipelines:continue
        require(split_packages<128,"active split library count")
        os.link(package,split_library/package.name)
        status[ids]["selected_split_package"]=package.stem
        split_packages+=1
    for row in results:print(json.dumps(row,separators=(",",":")),flush=True)
    summary=dict(scope="private_exact_graphics_candidate_library",captured_graphics_requests=len(records),unique_pairs=len(pairs),unique_stages=len(originals),
        stage_selection=dict(Counter(reason for _,reason in selection.values())),packages=len(packages),split_packages=split_packages,
        outcomes=dict(Counter(r["outcome"] for r in results)),guest_complete_profiles=len(guest_records),guest_only_replayed_requests=guest_only_requests,
        existing_packages_scanned=scanned,split_profiles=dict(Counter(r["outcome"] for r in split_rows)),
        semantic_outcomes=dict(Counter(r.get("semantic_map","not_prepared") for r in status.values())),
        split_rejections=dict(Counter(r.get("reason") or r["outcome"] for r in split_rows if r["outcome"]!="split_pipeline_created")),
        split_arguments=dict(Counter(str(r["structural_pass"]) for r in argument_rows)),
        raw_split_arguments=dict(Counter(str(r["structural_pass"]) for r in raw_argument_rows)),
        raw_argument_rejections=dict(Counter(r["reason"] or "unclassified" for r in raw_argument_rows if not r["structural_pass"])),
        host_sha256=a.host_sha256,device=a.require_device,
        retail_draw_admitted=False,gameplay_verified=False)
    (out/"receipt.json").write_text(json.dumps(dict(summary, pairs=list(status.values()),results=results,split_results=split_rows,argument_results=argument_rows,raw_argument_results=raw_argument_rows),indent=2)+"\n")
    print(json.dumps(summary,indent=2),flush=True)
    return 0 if results and all(r["outcome"]=="pipeline_created" for r in results) and all(
        r["outcome"]=="split_pipeline_created" for r in split_rows) and all(r["structural_pass"] for r in argument_rows) else 1

if __name__=="__main__":
    raise SystemExit(main())
