#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Sanitized first-use diagnostic evidence, not game execution admission."""
import hashlib
import re
import tempfile
from pathlib import Path
from core_hardware_receipt import validate_gpu_log

CONTROL_MARKERS=(
    "V07 PREPARED_GRAPHICS_EXECUTION PASS draws=2 cache_reuse=1 distinct_state=1 failure_preserves_cache=1",
    "V07 GRAPHICS_STORE_INDEXED PASS draws=1 pixels=16 arena_inputs=2 bounds_rejected=2",
    "V07 GRAPHICS_STORE_ATTACHMENTS PASS draws=3 pixels=32 colors=2 samples=4 depth=1 stencil=1 negatives=4",
    "V07 GRAPHICS_STORE_HEAP PASS draws=2 pixels=32 physical_lookup=1 immutable_arguments=1 accounting=1",
    "V07 PROVEN_SAMPLED_READ PASS draws=1 pixels=16 lookup=2 descriptor_loads=2 negatives=2",
)
PHYSICAL_READ_MARKERS=(
    "V07 PROVEN_PHYSICAL_READ PASS draws=2 pixels=32 retained_range=1 foreign_reject=1 mutable_read=1",
    "V07 PROVEN_DYNAMIC_PHYSICAL_READ PASS draws=1 pixels=16 bounded_index=4 short_range_reject=1",
)
LIVE_HOST=re.compile(r"V07 LIVE_RAW_DRAW_COMPLETED logical_constant_only=([01]) proven_physical_reads=(\d+) proven_descriptor_reads=(\d+)")
LIVE_GUEST=re.compile(r"V07 LIVE_RAW_DRAW_RESULT hr=([0-9a-f]{8}) executed=([01])")
DRAW=re.compile(r"V07 RAW_OBSERVATION_DRAW resources=([01]) resource_hr=([0-9a-f]{8}) samplers=([01]) sampler_hr=([0-9a-f]{8}) initialized=(\d+) executed=0")
PSO=re.compile(r"V07 RAW_OBSERVATION_PSO records=(\d+) executable=0")
HOST=re.compile(r"V07 GRAPHICS_RAW_CAPTURE PASS records=(\d+) logical_origin=0 runtime_admitted=0")
STOP="Wormhole native experimental ABI: raw graphics observation stopped before unqualified draw"

def validate_native_graphics_control(log):
    validate_gpu_log(log,"prepared graphics")
    if any(log.splitlines().count(m)!=1 for m in CONTROL_MARKERS):
        raise RuntimeError("incomplete prepared graphics hardware qualification")

def validate_physical_read_control(log):
    validate_gpu_log(log,"proven physical reads")
    if any(log.splitlines().count(m)!=1 for m in PHYSICAL_READ_MARKERS):
        raise RuntimeError("incomplete physical-read hardware qualification")

def summarize(execution, *, execute_proven=False):
    draw=[];psos=0;host_records=[];stops=0;errors=0;identities=set();hashes={};live_prepared=0;live_executed=0;live_result=[]
    guest_success=0;host_success=0;physical_draws=0;sampled_draws=0;present_markers=0;invalid_success=0
    for name in ("guest.log","host.log"):
        p=execution/name
        if not p.is_file() or p.is_symlink():
            continue
        with p.open("rb") as stream:
            hashes[name]=hashlib.file_digest(stream,"sha256").hexdigest()
        with p.open(errors="replace") as stream:
            for line in stream:
                line=line.strip()
                errors+=line.count("Vulkan validation ERROR")
                if name=="guest.log":
                    m=PSO.fullmatch(line)
                    if m and 1<=int(m[1])<=32:psos+=1
                    m=DRAW.fullmatch(line)
                    if m:
                        if len(draw)<2:
                            draw.append(dict(resources=bool(int(m[1])),resource_hr=m[2],
                                samplers=bool(int(m[3])),sampler_hr=m[4],initialized=int(m[5])))
                    if line.startswith("V07 LIVE_RAW_DRAW_RESULT "):
                        if len(live_result)<2:live_result.append(line[:256])
                        match=LIVE_GUEST.fullmatch(line)
                        if match and match[2]=="1":
                            if int(match[1],16)<0x80000000:guest_success+=1
                            else:invalid_success+=1
                        elif not match:invalid_success+=1
                    stops+=line==STOP
                else:
                    live_prepared+=line.startswith("V07 LIVE_RAW_PIPELINE PASS ")
                    live_executed+=line.startswith("V07 LIVE_RAW_DRAW_COMPLETED ")
                    m=LIVE_HOST.fullmatch(line)
                    if m:
                        logical,p,d=map(int,m.groups())
                        if (logical and p==d==0) or (not logical and p+d>0):
                            host_success+=1
                            physical_draws+=p>0
                            sampled_draws+=d>0
                        else:invalid_success+=1
                    elif line.startswith("V07 LIVE_RAW_DRAW_COMPLETED "):invalid_success+=1
                    present_markers+=line.startswith("V06S PRESENT PASS")
                    m=HOST.fullmatch(line)
                    if m and len(host_records)<2:host_records.append(int(m[1]))
                    identities.update(re.findall(r"selected_identity vendor=([0-9a-f]{4}) device=([0-9a-f]{4}) type=(\S+)",line))
    adapter=identities=={("10de","28e1","DISCRETE_GPU")}
    boundary=len(draw)==1 and stops==1 and psos>0
    coherent=False
    if boundary:
        row=draw[0]
        coherent=(0<=row["initialized"]<=64 and
            row["resources"]==(int(row["resource_hr"],16)<0x80000000) and
            row["samplers"]==(int(row["sampler_hr"],16)<0x80000000) and
            (len(host_records)==1 if row["resources"] else not host_records) and
            all(1<=n<=32 for n in host_records))
    capture_verified=bool(boundary and coherent and adapter and not errors and
                          draw[0]["resources"] and draw[0]["samplers"])
    retail_draw_verified=bool(execute_proven and adapter and not errors and not invalid_success and psos>0
        and guest_success==host_success==live_executed and 0<host_success<=live_prepared)
    return dict(scope="private_ordered_raw_first_draw",observation_psos=psos,
        proven_execution_requested=execute_proven,retail_draw_verified=retail_draw_verified,
        matched_draws=host_success if retail_draw_verified else 0,
        physical_read_draws=physical_draws if retail_draw_verified else 0,
        sampled_draws=sampled_draws if retail_draw_verified else 0,
        present_markers=present_markers,draw_and_present_observed=bool(retail_draw_verified and present_markers),
        boundary_reached=boundary,markers_consistent=coherent,physical_adapter_verified=adapter,
        validation_errors=errors,observations=draw,physical_records=host_records,
        capture_verified=capture_verified,live_raw_pipeline_prepared=live_prepared,live_raw_draw_completed=live_executed,live_raw_guest_result=live_result,log_sha256=hashes,
        runtime_admitted=False,gpu_execution_verified=False,gameplay_verified=False,
        production_authorized=False)

def self_test():
    identity="selected_identity vendor=10de device=28e1 type=DISCRETE_GPU"
    validate_native_graphics_control("\n".join((identity,*CONTROL_MARKERS)))
    validate_physical_read_control("\n".join((identity,*PHYSICAL_READ_MARKERS)))
    try:
        validate_native_graphics_control(identity)
    except RuntimeError:
        pass
    else:
        raise AssertionError("missing control accepted")
    with tempfile.TemporaryDirectory() as tmp:
        p=Path(tmp)
        guest=p/"guest.log";host=p/"host.log"
        marker="V07 RAW_OBSERVATION_DRAW resources=1 resource_hr=00000000 samplers=1 sampler_hr=00000000 initialized=2 executed=0"
        guest.write_text("V07 RAW_OBSERVATION_PSO records=3 executable=0\n"+marker+"\n"+STOP+"\n")
        host.write_text(identity+"\nV07 GRAPHICS_RAW_CAPTURE PASS records=3 logical_origin=0 runtime_admitted=0\n")
        r=summarize(p)
        assert r["capture_verified"] and not r["gameplay_verified"]
        guest.write_text(guest.read_text()+marker+"\n")
        assert not summarize(p)["capture_verified"]
        guest.write_text("V07 RAW_OBSERVATION_PSO records=3 executable=0\n"+marker.replace("samplers=1 sampler_hr=00000000","samplers=0 sampler_hr=80070057")+"\n"+STOP+"\n")
        r=summarize(p)
        assert r["boundary_reached"] and r["markers_consistent"] and not r["capture_verified"]
        host.write_text(host.read_text()+"Vulkan validation ERROR\n")
        assert not summarize(p)["capture_verified"]
        guest.write_text("V07 RAW_OBSERVATION_PSO records=3 executable=0\nV07 LIVE_RAW_DRAW_RESULT hr=00000000 executed=1\n")
        host.write_text(identity+"\nV07 LIVE_RAW_PIPELINE PASS images=1 samplers=1 inputs=0 constants=0 draw_admitted=0\n"+
            "V07 LIVE_RAW_DRAW_COMPLETED logical_constant_only=0 proven_physical_reads=2 proven_descriptor_reads=2\nV06S PRESENT PASS\n")
        r=summarize(p,execute_proven=True)
        assert r["retail_draw_verified"] and r["draw_and_present_observed"] and r["sampled_draws"]==1 and not r["gameplay_verified"]
        assert not summarize(p)["retail_draw_verified"]
        guest.write_text(guest.read_text()+"V07 LIVE_RAW_DRAW_RESULT hr=00000000 executed=1\n")
        assert not summarize(p,execute_proven=True)["retail_draw_verified"]
    # Confirm the AST wrapper changes the actual environment argument and
    # explicitly disables the raw gate for ordinary private captures.
    from observe_v07_general_engine import capture_environment
    source="def launch():\n    old.sup.run_peer(host, guest, bundle, execution, env, wine, server)\n"
    assert 'WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE="1"' in capture_environment(source,True)
    assert 'WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE="0"' in capture_environment(source)
    # Execute the generated wrapper against a historical environment
    # without IA (the observed feature mask 18: graphics+compute).
    # Verify the actual supervisor receives the complete prerequisites.
    from types import SimpleNamespace
    for raw in (False,True):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            received=[]
            def run_peer(*args):
                received.append(args[4])
            env={"WORMHOLE_NATIVE_GRAPHICS":"1","WORMHOLE_NATIVE_COMPUTE":"1",
                 "WORMHOLE_NATIVE_INPUT_ASSEMBLY":"0"}
            ns=dict(old=SimpleNamespace(sup=SimpleNamespace(run_peer=run_peer)),
                host=None,guest=None,bundle=None,execution=root/"execution",env=env,
                wine=None,server=None,Path=Path)
            exec(compile(capture_environment(source,raw),"<control>","exec"),ns)
            ns["launch"]()
            assert len(received)==1
            actual=received[0]
            assert actual["WORMHOLE_NATIVE_GRAPHICS"]=="1"
            assert actual["WORMHOLE_NATIVE_INPUT_ASSEMBLY"]=="1"
            assert actual["WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING"]=="1"
            assert actual["WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE"]==str(int(raw))
            assert Path(actual["WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR"]).is_dir()
            assert Path(actual["WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR"]).is_absolute()
            assert actual["WORMHOLE_NATIVE_RAW_GRAPHICS_EXECUTION"]=="0"
            assert env["WORMHOLE_NATIVE_INPUT_ASSEMBLY"]=="0"
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp);received=[]
        env={"WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE":"0"}
        jit={"WORMHOLE_NATIVE_GRAPHICS_JIT_SCRIPT":"/private/compile.py",
             "WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT":"/private/compile.py",
             "WORMHOLE_NATIVE_GRAPHICS_JIT_SOURCE":"/private/compiler",
             "WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE":"/private/cache"}
        ns=dict(old=SimpleNamespace(sup=SimpleNamespace(run_peer=lambda *a:received.append(a[4]))),
            host=None,guest=None,bundle=None,execution=root/"execution",env=env,
            wine=None,server=None,Path=Path)
        exec(compile(capture_environment(source,True,jit_env=jit,execute_logical_raw=True),"<control>","exec"),ns)
        ns["launch"]()
        assert all(received[0][key]==value for key,value in jit.items() if key!="WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE")
        assert received[0]["WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE_SEED"]=="/private/cache"
        assert received[0]["WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE"]==str(root/"private-graphics-jit-cache")
        assert received[0]["WORMHOLE_NATIVE_RAW_GRAPHICS_EXECUTION"]=="1"
        assert received[0]["WORMHOLE_NATIVE_GRAPHICS_ARGUMENT_NORMALIZE"]=="1"
        assert env=={"WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE":"0"}
        for kw in (dict(jit_env={"UNREVIEWED":"1"}),dict(execute_logical_raw=True)):
            try: capture_environment(source,**kw)
            except RuntimeError: pass
            else: raise AssertionError("unapproved runtime route")
    print("V07 RAW_FIRST_DRAW_RECEIPT PASS complete=1 duplicate_reject=1 failed_capture=1 opt_in=1 feature_mask=50")

if __name__=="__main__":
    self_test()
