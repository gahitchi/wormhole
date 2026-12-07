#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Local-only bounded initialization using a previously qualified general engine.
Preserves earlier observer admission and read-only mounts; does not qualify gameplay.
"""
import argparse
import ast
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import runpy
from types import SimpleNamespace

MIN_REV = "1ab2b10b951680d2d4b33a8fac9c700aa12308d9"
DEVICE = "10de:28e1"
PRIOR_RECEIPT = "5f6f61853dffb50d1877a0149b89a0dd787bad8e024192064c7166836ee431dc"
KEYS = ("observer", "run", "baseline", "control", "runtime", "auto")
MARKER = "V07 GENERAL_ENGINE_HARDWARE PASS device=10de:28e1 draws=48 pixels=3072 validation_errors=0"

def require(ok, message):
    if not ok:
        raise RuntimeError(message)

def digest(p):
    require(p.is_file() and not p.is_symlink(), "invalid evidence file: " + str(p))
    with p.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()

def verified(p, expected):
    require(digest(p) == expected, "identity mismatch: " + str(p))
    return p

def load(p):
    return json.loads(p.read_text())

def write_observer_instance(observer, script):
    # The observer's sibling modules resolve relative to __file__. Keep
    # that directory, but never reuse a generated filename across runs.
    compile(script, str(observer), "exec")
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8",
            prefix="observe_v07_general_engine_", suffix=".py",
            dir=observer.parent, delete=False) as f:
        target=Path(f.name)
        f.write(script)
    return target

def replace_host(source, replacement):
    # Replace precisely the existing observer's host expression, not a string
    # matched elsewhere in its receipts or evidence. Preserve other arguments.
    tree = ast.parse(source)
    calls = [node for node in ast.walk(tree) if isinstance(node, ast.Call)
             and isinstance(node.func, ast.Attribute) and node.func.attr == "run_peer"
             and ast.unparse(node.func.value) == "old.sup"]
    require(len(calls) == 1 and len(calls[0].args) >= 2, "observer host invocation is ambiguous")
    arg = calls[0].args[0]
    lines = source.splitlines(keepends=True)
    offsets = [0]
    for line in lines:
        offsets.append(offsets[-1] + len(line.encode("utf-8")))
    start = offsets[arg.lineno-1] + arg.col_offset
    end = offsets[arg.end_lineno-1] + arg.end_col_offset
    raw = source.encode("utf-8")
    return (raw[:start] + replacement.encode("utf-8") + raw[end:]).decode("utf-8")

def capture_environment(source, raw_first_draw=False, graphics_library=None, split_library=None,
                        jit_env=None, execute_logical_raw=False):
    """Wrap the actual supervisor environment argument, not its producer.
    Historical observers build that environment in several different ways."""
    tree=ast.parse(source)
    calls=[node for node in ast.walk(tree) if isinstance(node,ast.Call)
           and isinstance(node.func,ast.Attribute) and node.func.attr=="run_peer"
           and ast.unparse(node.func.value)=="old.sup"]
    require(len(calls)==1 and len(calls[0].args)>=5,"observer capture invocation is ambiguous")
    call=calls[0]
    env=call.args[4]
    execution=ast.get_source_segment(source,call.args[3])
    original=ast.get_source_segment(source,env)
    require(execution and original,"cannot identify observer execution directory or environment")
    jit_env=dict(jit_env or {})
    require(set(jit_env)<={
        "WORMHOLE_NATIVE_GRAPHICS_JIT_SCRIPT","WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT",
        "WORMHOLE_NATIVE_GRAPHICS_JIT_SOURCE","WORMHOLE_NATIVE_GRAPHICS_JIT_XDAT_HELPER",
        "WORMHOLE_NATIVE_GRAPHICS_JIT_XDAT_RECEIPT","WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE"},"unknown graphics JIT environment key")
    require(not execute_logical_raw or raw_first_draw,"logical raw execution requires raw observation")
    # The historical observer binds only its title output writable.
    # Shared cache stays read-only; active cache is within that output.
    shared_cache=jit_env.pop("WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE",None)
    replacement=('(lambda wh_env, wh_dir, wh_guest: ('
                 'wh_dir.mkdir(mode=0o700,exist_ok=False),'
                 'wh_guest.mkdir(mode=0o700,exist_ok=False),'
                 'dict(wh_env,WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR=str(wh_dir),'
                 'WORMHOLE_NATIVE_GRAPHICS="1",'
                 'WORMHOLE_NATIVE_INPUT_ASSEMBLY="1",'
                 'WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING="1",'
                 f'WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE="{int(raw_first_draw)}",'
                 + (f'WORMHOLE_NATIVE_RETAIL_PSO_LIBRARY={str(graphics_library)!r},'
                    'WORMHOLE_NATIVE_RETAIL_PSO_PREFER_LIBRARY="1",' if graphics_library is not None else "")
                 + (f'WORMHOLE_NATIVE_RAW_GRAPHICS_LIBRARY={str(split_library/"split-library")!r},'
                    'WORMHOLE_NATIVE_GRAPHICS_ARGUMENT_NORMALIZE="1",' if split_library is not None else "")
                 + ('WORMHOLE_NATIVE_GRAPHICS_ARGUMENT_NORMALIZE="1",' if split_library is None and "WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT" in jit_env else "")
                 + f'WORMHOLE_NATIVE_RAW_GRAPHICS_EXECUTION="{int(execute_logical_raw)}",'
                 + "".join(f'{key}={value!r},' for key,value in sorted(jit_env.items()))
                 + (f'WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE_SEED={shared_cache!r},'
                    'WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE=str(wh_dir.parent/"private-graphics-jit-cache"),' if shared_cache is not None else "")
                 + 'WORMHOLE_NATIVE_RASTER_CAPTURE_DIR="Z:"+str(wh_guest).replace("/",chr(92)),'
                 + 'WORMHOLE_NATIVE_COMPUTE_CAPTURE_DIR="Z:"+str(wh_guest).replace("/",chr(92))))[2])'
                 f'(({original}),Path({execution}).resolve().parent/"private-pipeline-captures",'
                 f'Path({execution}).resolve().parent/"private-guest-pipeline-captures")')
    offsets=[0]
    for line in source.splitlines(keepends=True):offsets.append(offsets[-1]+len(line.encode("utf-8")))
    start=offsets[env.lineno-1]+env.col_offset
    end=offsets[env.end_lineno-1]+env.end_col_offset
    raw=source.encode("utf-8")
    result=(raw[:start]+replacement.encode("utf-8")+raw[end:]).decode("utf-8")
    compile(result,"<capture-observer>","exec")
    return result

def hardware_inputs(hardware, checkout, revision):
    require(re.fullmatch(r"[0-9a-f]{40}",revision) is not None,"explicit revision required")
    require(subprocess.run(["git","-C",str(checkout),"merge-base","--is-ancestor",MIN_REV,revision]).returncode==0,
            "candidate predates microtile guest qualification")
    require(subprocess.check_output(["git","-C",str(checkout),"rev-parse","HEAD"],text=True).strip()==revision,
            "hardware-qualified checkout revision mismatch")
    require(not subprocess.check_output(["git","-C",str(checkout),"status","--porcelain","--untracked-files=no"],text=True),
            "hardware-qualified tracked checkout dirty")
    require((hardware/"identity.txt").read_text().splitlines()==["REVISION="+revision,"DEVICE="+DEVICE],
            "hardware identity mismatch")
    log=(hardware/"qualification.log").read_text(errors="replace").splitlines()
    require(log.count(MARKER)==1 and log.count("QUALIFICATION_EXIT=0")==1,
            "hardware qualification did not complete successfully")
    micro=hardware/"microtile.log"
    mt=micro.read_text(errors="replace")
    for marker in ("V07 MICROTILE_TRANSFER_CONTROL PASS width=9 height=9 bytes=1024",
                   "V07 MICROTILE_TRANSFER_CONTROL PASS width=1280 height=720 bytes=3686400"):
        require(mt.splitlines().count(marker)==1,"missing microtile hardware marker")
    require("Vulkan validation ERROR" not in mt,"microtile validation failure")
    require(re.search(r"selected_identity vendor=10de device=28e1 type=DISCRETE_GPU",mt),"wrong microtile adapter")
    hdr=hardware/"packed-hdr.log"
    ht=hdr.read_text(errors="replace")
    require(ht.splitlines().count("V07 PACKED_HDR_TRANSFER_CONTROL PASS format=67 encoding=132 pixels=6")==1,"missing packed HDR hardware marker")
    require(ht.splitlines().count("V07 PACKED_HDR_MICROTILE_TRANSFER PASS width=1280 height=720 bytes=3686400")==1,"missing packed HDR microtile hardware marker")
    require("Vulkan validation ERROR" not in ht and re.search(r"selected_identity vendor=10de device=28e1 type=DISCRETE_GPU",ht),"packed HDR device or validation failure")
    packed=hardware/"packed-5551.log"
    pt=packed.read_text(errors="replace")
    require(pt.splitlines().count("V07 PACKED_5551_CONTROL PASS width=2560 height=1440 pixels=7372800 encoding=134")==1,"missing packed 5551 hardware marker")
    require(pt.splitlines().count("V07 PACKED_5551_PLACEMENT PASS overlap_rejected=1 reuse=1 stale_view_rejected=1")==1,"missing packed 5551 placement marker")
    require("Vulkan validation ERROR" not in pt and re.search(r"selected_identity vendor=10de device=28e1 type=DISCRETE_GPU",pt),"packed 5551 device or validation failure")
    mip=hardware/"mip-plane.log"
    mt=mip.read_text(errors="replace")
    require(re.search(r"^G03 MIP_PLANE_CONTROL PASS cases=19 subresources=228 pixels=[0-9]+$",mt,re.M),"missing mip plane qualification")
    require("Vulkan validation ERROR" not in mt and re.search(r"selected_identity vendor=10de device=28e1 type=DISCRETE_GPU",mt),"mip plane device or validation failure")
    projected=hardware/"projected-mip.log"
    pt=projected.read_text(errors="replace")
    require(re.search(r"^G05 PROJECTED_MIP_CONTROL PASS cases=3 subresources=30 pixels=[0-9]+$",pt,re.M),"missing projected mip qualification")
    require("Vulkan validation ERROR" not in pt and re.search(r"selected_identity vendor=10de device=28e1 type=DISCRETE_GPU",pt),"projected mip device or validation failure")
    r=load(hardware/"render/receipt.json")
    expected=dict(draws=21,pixels=1344,negatives=2,access_negatives=2,shared_srv_draws=3,
        mixed_draws=3,mixed_pixels=192,mixed_missing_rejections=3,
        additional_control_draws=21,additional_control_pixels=1344,
        wire_draws=3,wire_pixels=192,wire_negatives=18,
        ordered_draws=3,ordered_pixels=192,ordered_split_rejections=3,validation_errors=0)
    require(r["scope"]=="synthetic_vulkan_raster_matrix" and all(r.get(k)==v for k,v in expected.items()),
            "incomplete hardware receipt")
    require([(c["space"],c["register"]) for c in r["coordinates"]]==[(3,0),(1,7),(0,19)],"coordinate mismatch")
    render_logs=list((hardware/"render").glob("s*-t*/*render.log"))
    require(len(render_logs)==9,"hardware rendering logs incomplete")
    for p in render_logs:
        ids=re.findall(r"selected_identity vendor=([0-9a-f]{4}) device=([0-9a-f]{4}) type=(\S+)",p.read_text())
        require(len(ids)==1 and ids[0][:2]==("10de","28e1") and ids[0][2]!="CPU","incorrect rendering adapter: "+str(p))
    binaries=[hardware/"target/release/native-host",hardware/"target/release/wormhole-vulkan",
              hardware/"guest/d3d12_xs.dll"]
    expected_paths={str(p) for p in binaries}
    hashes={}
    for line in (hardware/"binaries.sha256").read_text().splitlines():
        m=re.fullmatch(r"([0-9a-f]{64}) [ *](.+)",line)
        require(m is not None and m[2] in expected_paths and m[2] not in hashes,"unexpected binary hash manifest entry")
        hashes[m[2]]=m[1]
    require(set(hashes)==expected_paths,"incomplete binary hashes")
    for name,sha in hashes.items():verified(Path(name),sha)
    require(os.access(binaries[0],os.X_OK),"native host is not executable")
    evidence=[hardware/"identity.txt",hardware/"qualification.log",hardware/"binaries.sha256",hardware/"render/receipt.json",micro,hdr,packed,mip,projected,*render_logs,*binaries]
    return binaries[0],binaries[2],{str(p):digest(p) for p in evidence}

def guest_microtile_control(checkout, out, cfg0, observer, host, provider, evidence, depth_candidate=False, integer_candidate=False):
    module=runpy.run_path(str(observer),run_name="wh_prior_observer")
    a=SimpleNamespace(**{key:Path(cfg0[key]) for key in KEYS})
    old=module["modules"](a.observer)
    cfg,records,hashes,bundle,compiler=module["inputs"](a,old)
    stage=out/"guest-microtile-input"
    stage.mkdir(mode=0o700)
    for name in ("xmem.dll","wh_actual_xmem.dll","tuxbox_xhttp.dll"):
        rows=[r for r in records if r["name"].casefold()==name]
        require(len(rows)==1 and rows[0]["kind"]=="provider","missing bridge: "+name)
        source=verified(Path(rows[0]["source"]),hashes[rows[0]["name"]])
        shutil.copy2(source,stage/name)
        verified(stage/name,hashes[rows[0]["name"]])
    shutil.copy2(provider,stage/"d3d12_xs.dll")
    verified(stage/"d3d12_xs.dll",evidence[str(provider)])
    fixture=stage/"control.exe"
    flags=["-DWH_ENABLE_OPAQUE_DEPTH_HINT=1"] if depth_candidate else []
    if integer_candidate:flags.extend(["-DWH_ENABLE_INTEGER_ATTACHMENT_CONTROL=1","-DWH_ENABLE_FLOAT_ATTACHMENT_CONTROL=1"])
    subprocess.run(["x86_64-w64-mingw32-gcc","-Wl,--no-insert-timestamp","-std=c11","-O2","-Wall","-Wextra","-Werror",*flags,
        "-static-libgcc",str(checkout/"crates/wormhole-vulkan/fixtures/xbox-queue-timestamp-guest.c"),"-luuid","-o",str(fixture)],check=True)
    wine=a.runtime/"runtime/bin/wine"
    server=a.runtime/"runtime/bin/wineserver"
    env=old.mvp.environment(os.environ,out,bundle,compiler,False,DEVICE)
    env.update(cfg["capacity_profile"])
    env.update(WINELOADER=str(wine),WINESERVER=str(server),
        PATH=str(wine.parent)+os.pathsep+os.environ["PATH"],
        WINEDLLOVERRIDES="d3d12_xs=n;xmem=n;wh_actual_xmem=n;tuxbox_xhttp=n;d3d12=b;mscoree=d;mshtml=d;winemenubuilder.exe=d",
        WORMHOLE_NATIVE_COMPUTE="1",WORMHOLE_NATIVE_MVP_XMEM="1",WORMHOLE_NATIVE_XMEM_ACCESS="1",
        WORMHOLE_NATIVE_XMEM_WRITEBACK="1",WORMHOLE_WINE_VM_ACTIVATE="1",
        WORMHOLE_TEST_MICROTILE_EXECUTION="1",WORMHOLE_NATIVE_XG_CONTROL="1",
        XDG_CACHE_HOME=str(out/"control-cache"),XDG_CONFIG_HOME=str(out/"control-config"))
    control=out/"guest-microtile"
    try:
        old.sup.run_peer(host,fixture,bundle,control,env,str(wine),str(server),
            marker="V07 GUEST MICROTILE EXECUTION PASS cases=4 pixels=1843362",
            guest_markers=("V07 GUEST MICROTILE PASS width=9 height=9 bytes=1024 pixels=81",
                "V07 GUEST MICROTILE PASS width=1280 height=720 bytes=3686400 pixels=921600",
                "V07 GUEST HDR MICROTILE COPY PASS width=9 height=9 bytes=1024 pixels=81",
                "V07 GUEST HDR MICROTILE COPY PASS width=1280 height=720 bytes=3686400 pixels=921600",
                "V07 GUEST PACKED_HDR PASS format=67 encoding=132 alpha=one",
                "V07 GUEST PACKED_HDR_MICROTILE PASS width=1280 height=720 bytes=3686400 alignment=256 swizzle=2"),
            host_markers=(old.GPU,old.BACKEND,"V07 MICROTILE_NATIVE_CREATE","V07 MICROTILE_UPLOAD","V07 MICROTILE_READBACK"),
            guard=old.sample,timeout=180)
    except Exception:
        print("GUEST_MICROTILE_CONTROL_FAILED="+str(control),flush=True)
        for name in ("supervision.json","guest.log","host.log","wineboot.log"):
            p=control/name
            if p.is_file():
                print("=== "+name+" ===",flush=True)
                print("\n".join(p.read_text(errors="replace").splitlines()[-60:]),flush=True)
        raise
    report=load(control/"supervision.json")
    require(report["passed"] is True and report["phase"]=="complete" and report["guest_exit"]==0 and report["host_exit"]==0,
            "guest microtile control did not retire")
    host_log=(control/"host.log").read_text(errors="replace")
    require("Vulkan validation ERROR" not in host_log,"guest microtile validation failure")
    require(re.search(r"selected_identity vendor=10de device=28e1 type=DISCRETE_GPU",host_log),"wrong guest control device")
    for fragment,minimum in (("V07 MICROTILE_NATIVE_CREATE",13),("V07 MICROTILE_UPLOAD",8),("V07 MICROTILE_READBACK",4)):
        require(host_log.count(fragment)>=minimum,"guest transfer coverage missing: "+fragment)
    if integer_candidate:
        require("V07 GUEST INTEGER_ATTACHMENT PASS formats=2 addressed=2 pixels=128 negatives=4" in (control/"guest.log").read_text(errors="replace"),
                "integer attachment candidate not qualified")
        print("V07 GUEST INTEGER_ATTACHMENT HARDWARE PASS formats=2 addressed=2 pixels=128 negatives=4",flush=True)
        floating=re.search(r"^V07 GUEST OPAQUE_ATTACHMENT_MATRIX PASS supported=([0-9]+) unsupported=([0-9]+) negatives=([0-9]+) exact_r32=2 exact_rg32=1 exact_rg32_uint=1 pixels=128$", (control/"guest.log").read_text(errors="replace"),re.M)
        require(floating and int(floating[1])+int(floating[2])==84 and int(floating[1])>=1 and int(floating[3])==3*int(floating[1]),"float attachment candidate not qualified")
        print(floating[0].replace("PASS","HARDWARE PASS"),flush=True)
        bgra="V07 GUEST BGRA_ATTACHMENT PASS exact_bgra8=2 odd_extent=1 slot133=2 pixels=128"
        require(bgra in (control/"guest.log").read_text(errors="replace").splitlines(),"BGRA attachment candidate not qualified")
        print(bgra.replace("PASS","HARDWARE PASS"),flush=True)
        packed=re.search(r"^V07 GUEST PACKED_COLOR PASS rgb10a2=2 r11g11b10=([0-2]) full_size=1 slot133=2 pixels=([0-9]+)$",(control/"guest.log").read_text(errors="replace"),re.M)
        require(packed and int(packed[2])==64*(2+int(packed[1])),"packed color qualification missing")
        print(packed[0].replace("PASS","HARDWARE PASS"),flush=True)
        aligned="V07 GUEST ALIGNED_MIP PASS mips=5 payload=41984 reservation=45056 padding=preserved negatives=4"
        require(aligned in (control/"guest.log").read_text(errors="replace").splitlines(),"aligned mip guest control not qualified")
        print(aligned.replace("PASS","HARDWARE PASS"),flush=True)
        single="V07 GUEST SINGLE_MIP_PROJECTION PASS cases=4 exact_rg32=1 bytes=117760 alignment=256 views=8 pixels=14859 overlap=4 guards=preserved"
        require(single in (control/"guest.log").read_text(errors="replace").splitlines(),"single mip projection not qualified")
        print(single.replace("PASS","HARDWARE PASS"),flush=True)
        aligned_single="V07 GUEST SINGLE_MIP_ALIGNMENT PASS formats=3 alignment=4096 negatives=6"
        require(aligned_single in (control/"guest.log").read_text(errors="replace").splitlines(),"single mip alignment not qualified")
        print(aligned_single.replace("PASS","HARDWARE PASS"),flush=True)
    if depth_candidate:
        require("V07 GUEST DEPTH_ATTACHMENT_CANDIDATE PASS cases=16 views=28 addressed=4 negatives=36" in (control/"guest.log").read_text(errors="replace"),
                "depth attachment candidate not qualified")
        print("V07 GUEST DEPTH_ATTACHMENT_CANDIDATE HARDWARE PASS cases=16 views=28 addressed=4 negatives=36",flush=True)
        require("V07 GUEST PAIRED_DEPTH_MODIFIER PASS families=4 full_size=1 slot133=1 sampled_views=4 negatives=12" in (control/"guest.log").read_text(errors="replace").splitlines(),
                "paired depth modifier candidate not qualified")
        print("V07 GUEST PAIRED_DEPTH_MODIFIER HARDWARE PASS families=4 full_size=1 slot133=1 sampled_views=4 negatives=12",flush=True)
        require("V07 GUEST STRUCTURED_BUFFER_VIEWS PASS full_size=1 strides=6 srv=6 uav=6" in (control/"guest.log").read_text(errors="replace").splitlines(),
                "structured buffer view qualification missing")
        print("V07 GUEST STRUCTURED_BUFFER_VIEWS HARDWARE PASS full_size=1 strides=6 srv=6 uav=6",flush=True)
        typed="V07 GUEST TYPED_BUFFER_VIEWS PASS scalar_formats=12 srv=12 uav=12 exact_r32_uint=1"
        require(typed in (control/"guest.log").read_text(errors="replace").splitlines(),"typed buffer views not qualified")
        print(typed.replace("PASS","HARDWARE PASS"),flush=True)
    require("G05 GUEST_PROJECTED_MIP PASS subresources=12 padding=preserved overlap=rejected" in (control/"guest.log").read_text(errors="replace"),"missing guest projection qualification")
    require("G03 GUEST_MIP_PLANE PASS subresources=12 views=2" in (control/"guest.log").read_text(errors="replace"),"missing guest mip copy qualification")
    if integer_candidate:
        require("P0 GUEST_NATIVE_MIP PASS subresources=12 views=2" in (control/"guest.log").read_text(errors="replace"),"missing native mip copy qualification")
    require(re.search(r"G02 GUEST_XG_MATRIX PASS accepted=[0-9]+ rejected=[0-9]+ total=1056",(control/"guest.log").read_text(errors="replace")),"missing guest XG matrix qualification")
    require(re.search(r"V07 GUEST PACKED_5551 PASS width=2560 height=1440 bytes=[0-9]+ alignment=[0-9]+ addressed=1 uav=1 reuse=1",(control/"guest.log").read_text(errors="replace")),"missing guest packed 5551 qualification")
    for name,sha in report["logs"].items():verified(control/name,sha)
    for p in (fixture,*stage.glob("*.dll"),control/"supervision.json",*(control/name for name in report["logs"])):
        evidence[str(p)]=digest(p)
    for name,sha in evidence.items():verified(Path(name),sha)
    prefix=control/"wine-prefix"
    require(prefix.is_dir() and not prefix.is_symlink() and prefix.resolve()==prefix,"unexpected control prefix")
    for line in Path("/proc/self/mountinfo").read_text().splitlines():
        mount=line.split()[4].replace(r"\040"," ").replace(r"\134","\\")
        require(not (mount==str(prefix) or mount.startswith(str(prefix)+"/")),"mounted control prefix")
    shutil.rmtree(prefix)
    print("V07 GUEST MICROTILE HARDWARE PASS pixels=1843362",flush=True)

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for key in ("hardware","checkout","prior","prior-observer","out"):
        parser.add_argument("--"+key,type=Path,required=True)
    parser.add_argument("--revision",required=True)
    parser.add_argument("--core-hardware",action="store_true",help="reuse exact b3223a0 core runner receipts; compile its guest provider and qualify it before title")
    parser.add_argument("--integer-candidate",action="store_true",help="build and qualify matching new host, retaining historical core evidence")
    parser.add_argument("--depth-candidate-revision",help="explicit pinned guest-only candidate revision; host remains hardware qualified b3223a0")
    mode=parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--authorize-initialization",action="store_true")
    mode.add_argument("--qualify-only",action="store_true",help="run synthetic hardware and guest qualification without starting the title")
    parser.add_argument("--original-resources",type=Path,
        help="bind intact original archive roots read-only instead of historical staging placeholders")
    import native_memory_profile as memory_profile
    parser.add_argument("--memory-profile",choices=memory_profile.PROFILES,default="baseline",
        help="explicit candidate memory mode; non-baseline modes require fresh physical residency controls")
    parser.add_argument("--timeout",type=int,default=120)
    parser.add_argument("--capture-pipelines",action="store_true",help="retain exact title PSO requests privately for local replay")
    parser.add_argument("--graphics-library",type=Path,help="private ordinary PSO library from exact captured pipeline replay")
    parser.add_argument("--split-graphics-library",type=Path,help="private physically qualified split preparation library")
    parser.add_argument("--raw-first-draw",action="store_true",
        help="capture ordered original bindless draws; stop unless separately authorized and proven executable")
    parser.add_argument("--graphics-jit-source",type=Path,help="local pinned Leonida checkout for ordinary cache misses")
    parser.add_argument("--graphics-jit-cache",type=Path,help="private bounded graphics package cache, reusable across runs")
    parser.add_argument("--graphics-jit-xdat-helper",type=Path)
    parser.add_argument("--graphics-jit-xdat-receipt",type=Path)
    parser.add_argument("--raw-graphics-jit",action="store_true",help="also compile exact split candidates on a raw draw cache miss")
    parser.add_argument("--execute-proven-raw","--execute-logical-raw",dest="execute_logical_raw",action="store_true",
        help="attempt verified logical, physical-read and sampled draws; stop on unproven accesses")
    a=parser.parse_args()
    require(not a.raw_graphics_jit or (a.raw_first_draw and a.graphics_jit_source),"split JIT requires raw observation and local source")
    require(not a.execute_logical_raw or (a.raw_first_draw and (a.split_graphics_library or a.raw_graphics_jit)),
            "logical raw execution requires a split source and raw observation")
    require(not a.graphics_jit_source or (a.capture_pipelines and a.authorize_initialization and a.integer_candidate),
            "graphics JIT requires captured title observation and fresh candidate controls")
    require(bool(a.graphics_jit_xdat_helper)==bool(a.graphics_jit_xdat_receipt),"XDAT helper and receipt must be paired")
    require(a.graphics_jit_source or not a.graphics_jit_xdat_helper,"XDAT helper requires graphics JIT source")
    require(a.graphics_jit_source or not a.graphics_jit_cache,"graphics cache requires graphics JIT source")
    require(not a.raw_first_draw or (a.capture_pipelines and a.authorize_initialization and
        a.core_hardware and a.integer_candidate and a.depth_candidate_revision),
        "raw first draw requires fresh matching candidate hardware controls and private capture")
    require(a.qualify_only or a.authorize_initialization,"explicit qualification mode required")
    require(not a.capture_pipelines or a.authorize_initialization,"pipeline capture requires an authorized title observation")
    require(a.graphics_library is None or (a.capture_pipelines and a.authorize_initialization),
            "graphics library requires authorized captured observation")
    if a.graphics_library is not None:
        a.graphics_library=a.graphics_library.resolve(strict=True)
        library_receipt=load(a.graphics_library/"receipt.json")
        require(library_receipt.get("scope")=="private_exact_graphics_candidate_library" and
            library_receipt.get("device")==DEVICE and library_receipt.get("retail_draw_admitted") is False,
            "graphics library receipt scope")
        wanted={p["selected_ordinary_package"] for p in library_receipt["pairs"] if "selected_ordinary_package" in p}
        entries=list((a.graphics_library/"pso-library").glob("*.whpso"))
        require(0<len(entries)<=128 and {p.stem for p in entries}==wanted,"graphics library inventory")
        for p in entries:verified(p,p.stem)
        require(all(any(r.get("package_sha256")==sha and r.get("outcome")=="pipeline_created" and
            r.get("physical_identity_verified") is True and r.get("validation_errors")==0 for r in library_receipt["results"]) for sha in wanted),
            "graphics library missing physical creation evidence")
    require(a.split_graphics_library is None or a.raw_first_draw,"split library requires raw first draw observation")
    if a.split_graphics_library is not None:
        a.split_graphics_library=a.split_graphics_library.resolve(strict=True)
        receipt=load(a.split_graphics_library/"receipt.json")
        require(receipt.get("scope")=="private_exact_graphics_candidate_library" and receipt.get("device")==DEVICE and receipt.get("retail_draw_admitted") is False,"split library receipt scope")
        wanted={p["selected_split_package"] for p in receipt["pairs"] if "selected_split_package" in p}
        entries=list((a.split_graphics_library/"split-library"/"pso-library").glob("*.whpso"))
        require(0<len(entries)<=128 and {p.stem for p in entries}==wanted,"split library inventory")
        for p in entries:verified(p,p.stem)
        require(all(any(r.get("package_sha256")==sha and r.get("outcome")=="split_pipeline_created" and r.get("physical_identity_verified") is True and r.get("validation_errors")==0 for r in receipt["split_results"]) and any(r.get("package_sha256")==sha and r.get("structural_pass") is True for r in receipt["raw_argument_results"]) for sha in wanted),"split library missing qualification evidence")
    require(10<=a.timeout<=300,"invalid timeout")
    require(a.memory_profile=="baseline" or (a.core_hardware and a.integer_candidate and a.depth_candidate_revision),
            "candidate memory profiles require a newly built matching host and guest")
    require(not a.original_resources or a.authorize_initialization,"original resources require title observation")
    import native_resource_view as resource_view
    original_inventory=None
    if a.original_resources:
        a.original_resources=a.original_resources.resolve(strict=True)
        original_inventory=resource_view.inventory(a.original_resources)
        print("V07 ORIGINAL RESOURCE PREFLIGHT archives="+str(original_inventory["archive_count"])+
              " bytes="+str(original_inventory["archive_bytes"]),flush=True)
    hw,checkout,prior,observer=(p.resolve(strict=True) for p in (a.hardware,a.checkout,a.prior,a.prior_observer))
    out=a.out.resolve()
    require(not out.exists(),"output already exists")
    require(out.parent.is_dir() and shutil.disk_usage(out.parent).free>=8*1024**3,"less than 8 GiB available")
    inputs=(hw,checkout,prior,observer)+((a.original_resources,) if a.original_resources else ())
    require(all(out!=p and p not in out.parents and out not in p.parents for p in inputs),
            "output overlaps inputs")
    previous=prior/"native-color-integration-receipt.json"
    previous_data=load(verified(previous,PRIOR_RECEIPT))
    require(previous_data["scope"]=="local_native_color_retail_regression" and previous_data["production_authorized"] is False,
            "previous receipt scope mismatch")
    cfg0=load(prior/"title/private-config.json")
    source=observer.read_text()
    require(str(previous) in source and PRIOR_RECEIPT in source,"wrong preceding title observer")
    for k in KEYS: require(Path(cfg0[k]).is_absolute() and Path(cfg0[k]).exists(),"missing prior input: "+k)
    revision=a.revision
    guest_checkout=checkout
    guest_revision=revision
    if a.depth_candidate_revision:
        require(a.core_hardware and re.fullmatch(r"[0-9a-f]{40}",a.depth_candidate_revision),"depth candidate requires explicit core hardware and revision")
        guest_checkout=Path(__file__).resolve().parents[2]
        guest_revision=a.depth_candidate_revision
        require(subprocess.check_output(["git","-C",str(guest_checkout),"rev-parse","HEAD"],text=True).strip()==guest_revision and
            not subprocess.check_output(["git","-C",str(guest_checkout),"status","--porcelain","--untracked-files=no"],text=True),
            "candidate guest source checkout mismatch")
    if a.core_hardware:
        from core_hardware_receipt import hardware_inputs as qualified_core_inputs
        host,evidence=qualified_core_inputs(hw,checkout,revision)
        require(os.access(host,os.X_OK),"native host is not executable")
        provider=None
    else:
        host,provider,evidence=hardware_inputs(hw,checkout,revision)
    # This first invocation validates all previous runtime, package and
    # provider controls before the new observer is generated.
    argv=[sys.executable,"-E","-B",str(observer)]
    for key in KEYS: argv+=["--"+key,cfg0[key]]
    subprocess.run(argv+["--check-inputs"],check=True)
    out.mkdir(mode=0o700)
    host_revision=revision
    memory_evidence={}
    if a.integer_candidate:
        require(a.core_hardware and a.depth_candidate_revision,"integer candidate needs pinned candidate checkout")
        # A new host is NOT covered by the old hardware receipt. Build and
        # run a fresh physical control before selecting its actual binary.
        host_revision=guest_revision
        target=out/"candidate-target"
        env={k:v for k,v in os.environ.items() if not k.startswith("WORMHOLE_")}
        env.update(CARGO_TARGET_DIR=str(target),CARGO_BUILD_JOBS="4",
            WORMHOLE_REQUIRE_DEVICE_ID=DEVICE,WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING="1")
        cargo=["cargo","+1.85.1"]
        manifest=["--manifest-path","crates/wormhole-vulkan/Cargo.toml","--locked","--release"]
        with (out/"candidate-build.log").open("w") as log:
            subprocess.run(cargo+["build",*manifest,"--bin","native-host"],cwd=guest_checkout,env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
        control=out/"candidate-integer.log"
        with control.open("w") as log:
            subprocess.run(cargo+["test",*manifest,"--lib","general_integer_attachment_vulkan","--","--ignored","--nocapture","--test-threads=1"],
                cwd=guest_checkout,env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
        from core_hardware_receipt import validate_gpu_log
        data=control.read_text(errors="replace")
        validate_gpu_log(data,"candidate integer attachment")
        match=re.search(r"^V07 INTEGER_ATTACHMENT_MATRIX PASS supported=([0-9]+) unsupported=([0-9]+) pixels=([0-9]+) exact_r32=1$",data,re.M)
        require(match and int(match[1])+int(match[2])==18 and int(match[1])>=2 and int(match[3])>=921753,"incomplete integer matrix")
        host=target/"release/native-host"
        require(os.access(host,os.X_OK),"candidate host missing")
        evidence[str(host)]=digest(host);evidence[str(control)]=digest(control)
        # Qualify the actual BC image path on the selected physical adapter
        # in the same target directory; do not rebuild a second host.
        bc_control=out/"candidate-native-bc.log"
        with bc_control.open("x") as log:
            subprocess.run(cargo+["test",*manifest,"--lib","native_bc_roundtrip_vulkan",
                "--","--ignored","--nocapture","--test-threads=1"],cwd=guest_checkout,
                env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
        bc_log=bc_control.read_text(errors="replace")
        validate_gpu_log(bc_log,"candidate compressed textures")
        require("V07 NATIVE_BC_ROUNDTRIP PASS formats=14" in bc_log,"incomplete BC control")
        for marker in re.findall(r"^V07 NATIVE_BC_EXACT .*",bc_log,re.M):print(marker,flush=True)
        require(len(re.findall(r"^V07 NATIVE_BC_EXACT .*",bc_log,re.M))==2,"missing exact allocation outcomes")
        evidence[str(bc_control)]=digest(bc_control)
        print("V07 NATIVE_BC PHYSICAL CONTROL PASS formats=14",flush=True)
        alpha_control=out/"candidate-native-alpha2d.log"
        with alpha_control.open("x") as log:
            subprocess.run(cargo+["test",*manifest,"--lib","native_alpha_linear_2d_vulkan",
                "--","--ignored","--nocapture","--test-threads=1"],cwd=guest_checkout,
                env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
        alpha_log=alpha_control.read_text(errors="replace")
        validate_gpu_log(alpha_log,"candidate alpha-only linear textures")
        require("V07 ALPHA_LINEAR_2D PASS cases=2" in alpha_log,"physical alpha-only 2D control did not pass")
        evidence[str(alpha_control)]=digest(alpha_control)
        for marker in re.findall(r"^V07 ALPHA_LINEAR_2D.*",alpha_log,re.M):print(marker,flush=True)
        if a.raw_first_draw:
            from raw_graphics_observation import validate_native_graphics_control, validate_physical_read_control
            raster_control=out/"candidate-prepared-graphics.log"
            raster_env=dict(env,WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB="128",
                WORMHOLE_NATIVE_GPU_ARENA_MIB="16")
            with raster_control.open("x") as log:
                subprocess.run(cargo+["test",*manifest,"--lib","graphics_store_heap_draw_vulkan",
                    "--","--ignored","--nocapture","--test-threads=1"],cwd=guest_checkout,
                    env=raster_env,stdout=log,stderr=subprocess.STDOUT,check=True)
            validate_native_graphics_control(raster_control.read_text(errors="replace"))
            evidence[str(raster_control)]=digest(raster_control)
            physical_control=out/"candidate-proven-physical-read.log"
            with physical_control.open("x") as log:
                subprocess.run(cargo+["test",*manifest,"--lib","graphics_proven_physical_read_vulkan",
                    "--","--ignored","--nocapture","--test-threads=1"],cwd=guest_checkout,
                    env=raster_env,stdout=log,stderr=subprocess.STDOUT,check=True)
            validate_physical_read_control(physical_control.read_text(errors="replace"))
            evidence[str(physical_control)]=digest(physical_control)
            print("V07 PREPARED_GRAPHICS PHYSICAL CONTROL PASS",flush=True)
            print("V07 PROVEN_READ_AND_SAMPLE HARDWARE CONTROL PASS",flush=True)
        if a.memory_profile!="baseline":
            memory_evidence=memory_profile.qualify(guest_checkout,out,cargo,manifest,env,
                a.memory_profile,validate_gpu_log,digest)
            evidence.update(memory_evidence)
        print(match[0],flush=True)
        print("CORE CANDIDATE_HOST sha256="+evidence[str(host)],flush=True)
    if a.core_hardware:
        # Original core runner built only host binaries. Build the matching
        # guest source in fresh private storage and qualify the exact DLL.
        build=out/"core-provider"
        build.mkdir(mode=0o700)
        provider=build/"d3d12_xs.dll"
        subprocess.run(["x86_64-w64-mingw32-gcc","-Wl,--no-insert-timestamp",
            "-std=c11","-O2","-Wall","-Wextra","-Werror","-Wno-misleading-indentation",
            *(["-DWH_ENABLE_OPAQUE_DEPTH_HINT=1"] if a.depth_candidate_revision else []),
            "-shared","-static-libgcc","guest/xbox-native-provider.c","guest/rpc-client.c",
            "guest/xmem-backing.c","crates/wormhole-vulkan/fixtures/xbox-native-provider.def",
            "-lws2_32","-luuid","-o",str(provider)],cwd=guest_checkout,check=True)
        evidence[str(provider)]=digest(provider)
        for name,sha in evidence.items():verified(Path(name),sha)
        print("CORE CANDIDATE_PROVIDER sha256="+evidence[str(provider)],flush=True)
    guest_microtile_control(guest_checkout,out,cfg0,observer,host,provider,evidence,bool(a.depth_candidate_revision),a.integer_candidate)
    jit_env={}
    if a.graphics_jit_source:
        source_dir=a.graphics_jit_source.resolve(strict=True)
        require(source_dir.is_dir(),"graphics compiler source is not a directory")
        bridge=guest_checkout/"tools/native-vulkan/compile_runtime_graphics.py"
        require(bridge.is_file() and not bridge.is_symlink(),"graphics compiler bridge unavailable")
        evidence[str(bridge)]=digest(bridge)
        jit_env.update(WORMHOLE_NATIVE_GRAPHICS_JIT_SCRIPT=str(bridge),
                       WORMHOLE_NATIVE_GRAPHICS_JIT_SOURCE=str(source_dir))
        if a.raw_graphics_jit:jit_env["WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT"]=str(bridge)
        if a.graphics_jit_cache:
            from compile_runtime_graphics import cache_directory
            cache_directory(a.graphics_jit_cache,create=True)
            jit_env["WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE"]=str(a.graphics_jit_cache)
        if a.graphics_jit_xdat_helper:
            for name,path in (("WORMHOLE_NATIVE_GRAPHICS_JIT_XDAT_HELPER",a.graphics_jit_xdat_helper),
                              ("WORMHOLE_NATIVE_GRAPHICS_JIT_XDAT_RECEIPT",a.graphics_jit_xdat_receipt)):
                path=path.resolve(strict=True)
                evidence[str(path)]=digest(path)
                jit_env[name]=str(path)
    if a.authorize_initialization:
        resource_helper=Path(resource_view.__file__).resolve()
        evidence[str(resource_helper)]=digest(resource_helper)
        evidence[str(resource_view.REFERENCE)]=digest(resource_view.REFERENCE)
    receipt=out/"general-engine-integration.json"
    receipt.write_text(json.dumps(dict(scope="local_general_engine_hardware_to_title",
        revision=revision,host_revision=host_revision,integer_candidate=a.integer_candidate,guest_revision=guest_revision,depth_candidate=bool(a.depth_candidate_revision),device=DEVICE,production_authorized=False,
        raw_first_draw=a.raw_first_draw,graphics_jit=bool(jit_env),raw_graphics_jit=a.raw_graphics_jit,
        logical_raw_execution=a.execute_logical_raw,proven_raw_execution=a.execute_logical_raw,
        prior_provider_sha256=previous_data["provider_sha256"],
        prior_receipt_sha256=PRIOR_RECEIPT,provider_sha256=evidence[str(provider)],
        native_host_sha256=evidence[str(host)],sha256=evidence,
        original_resources=str(a.original_resources) if a.original_resources else None,
        original_resource_inventory=original_inventory,
        memory_profile=a.memory_profile,memory_environment=memory_profile.flags(a.memory_profile),
        memory_qualification_sha256=memory_evidence),indent=2)+"\n")
    receipt_sha=digest(receipt)
    if a.qualify_only:
        print("G08 QUALIFICATION_ONLY PASS receipt="+receipt_sha,flush=True)
        print("TITLE_STARTED=0",flush=True)
        return 0
    anchor="    return cfg,records,hashes,bundle,compiler"
    require(source.count(anchor)==1,"observer admission anchor not unique")
    addition=f'''
    general_receipt=load(verified(Path({str(receipt)!r}),{receipt_sha!r}))
    require(general_receipt["scope"]=="local_general_engine_hardware_to_title"
        and general_receipt["revision"]=={revision!r}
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
    import runpy
    resource_ops=runpy.run_path({str(resource_helper)!r})
    if general_receipt["original_resources"]:
        records,archive_inventory=resource_ops["rebind"](records,hashes,
            general_receipt["original_resources"],general_receipt["original_resource_inventory"])
        require(resource_ops["validate"](records)==archive_inventory,"native resource inventory differs from original")
    else:
        archive_inventory=resource_ops["validate"](records)
    print("V07 NATIVE RESOURCE PREFLIGHT archives="+str(archive_inventory["archive_count"])+
          " bytes="+str(archive_inventory["archive_bytes"]),flush=True)
'''
    script=source.replace(anchor,addition+"\n"+anchor,1)
    script=replace_host(script,f"verified(Path({str(host)!r}),{evidence[str(host)]!r})")
    if a.capture_pipelines:
        script=capture_environment(script,a.raw_first_draw,a.graphics_library,a.split_graphics_library,
                                   jit_env,a.execute_logical_raw)
    script=memory_profile.wrap_environment(script,a.memory_profile)
    target=write_observer_instance(observer,script)
    argv[3]=str(target)
    argv+=["--timeout",str(a.timeout)]
    subprocess.run(argv+["--check-inputs"],check=True)
    print("V07 GENERAL ENGINE TITLE PREFLIGHT PASS receipt="+receipt_sha,flush=True)
    print("TITLE_OBSERVER="+str(target),flush=True)
    require(shutil.disk_usage(out).free>=8*1024**3,"insufficient disk headroom for title")
    title=out/"title"
    with (out/"launch.log").open("w") as log:
        proc=subprocess.run(argv+["--out",str(title),"--authorize-initialization"],stdout=log,stderr=subprocess.STDOUT)
    if a.graphics_jit_cache:
        from compile_runtime_graphics import promote_cache
        try:
            count=promote_cache(title/"private-graphics-jit-cache",a.graphics_jit_cache)
            print("V07 GRAPHICS_JIT_CACHE_PROMOTED count="+str(count),flush=True)
        except (OSError,RuntimeError) as exc:
            print("V07 GRAPHICS_JIT_CACHE_PROMOTION_REJECT "+type(exc).__name__,flush=True)
    print("TITLE_OBSERVATION_EXIT="+str(proc.returncode),flush=True)
    print("TITLE_RECEIPTS="+str(title),flush=True)
    if a.capture_pipelines:
        host_capture=title/"private-pipeline-captures"
        guest_capture=title/"private-guest-pipeline-captures"
        print("PRIVATE_PIPELINE_CAPTURES="+str(host_capture),flush=True)
        print("PRIVATE_GUEST_PIPELINE_CAPTURES="+str(guest_capture),flush=True)
        counts={"host_packets":sum(1 for _ in host_capture.rglob("*.whpc")),
                "guest_graphics":sum(1 for d in guest_capture.glob("pso-*") if all((d/n).is_file() for n in ("root.dxbc","vs.dxbc","ps.dxbc","state.json"))),
                "guest_compute":sum(1 for d in guest_capture.glob("cs-*") if all((d/n).is_file() for n in ("root.dxbc","cs.dxbc","state.json")))}
        print("V07 PRIVATE_CAPTURE_COUNTS "+json.dumps(counts,sort_keys=True),flush=True)
    if (title/"initialization.json").is_file():print((title/"initialization.json").read_text())
    else:print("\n".join((out/"launch.log").read_text(errors="replace").splitlines()[-25:]))
    # Keep counters separate from the initialization observer's verdict.
    # No raw title shaders, paths inside the guest or proprietary bytes enter
    # the summary. A rejected call is not a successful pipeline or draw.
    markers={
        "guest.log":("V07 RETAIL_RUNTIME_PSO_RESULT","V07 MULTI_ROOT_DRAW_RECORDED",
                     "V07 RETAIL_DRAW_RECORDED","V07 RETAIL_EXECUTE_FRAME_ACCEPT","V07 MICROTILE_PLACED",
                     "WORMHOLE_NATIVE_UNSUPPORTED","EXCEPTION_BREAKPOINT",
                     "V07 ADDRESSED_ATTACHMENT_EXECUTION_OWNED","V07 ADDRESSED_ATTACHMENT_EXECUTION_REJECT",
                     "V07 SPLIT_ROUTE_RECOVERY","V07 PAGE_MAPPING_BATCH"),
        "host.log":("V07 RETAIL_RUNTIME_PSO ","V07 RETAIL_RASTER_FAMILY_CREATED",
                    "V07 RETAIL_DRAW_COMPLETED","V07 MULTI_ROOT_DRAW_REJECT","V07 MICROTILE_NATIVE_CREATE",
                    "V06S PRESENT PASS","Vulkan validation ERROR","P1 INPUT_DRAW_COMPLETED","V07 GRAPHICS_STORAGE_IMAGE_DRAW_COMPLETED","V07 GRAPHICS_INTEGER_SAMPLE_DRAW_COMPLETED",
                    "V07 SPLIT_ROUTE_PROVEN","V07 SPLIT_ROUTE_ARGUMENT_REJECT","V07 SPLIT_ROUTE_COMPILER_REJECT",
                    "V07 LIVE_RAW_NORMALIZED_INPUT_RECOVERY","V07 LIVE_RAW_NORMALIZED_SEMANTIC_REJECT","V07 LIVE_RAW_INPUT_REJECT"),
    }
    counts={}
    for name,fragments in markers.items():
        p=title/"execution"/name
        if not p.is_file():continue
        row=dict.fromkeys(fragments,0)
        with p.open(errors="replace") as log:
            for line in log:
                for fragment in fragments:row[fragment]+=line.count(fragment)
        counts[name]=row
    result=dict(scope="bounded_general_engine_title_observation",revision=revision,
                host_revision=host_revision,integer_candidate=a.integer_candidate,guest_revision=guest_revision,depth_candidate=bool(a.depth_candidate_revision),
                integration_receipt_sha256=receipt_sha,exit=proc.returncode,
                gameplay_verified=False,production_authorized=False,memory_profile=a.memory_profile,markers=counts)
    if a.raw_first_draw:
        from raw_graphics_observation import summarize
        raw=summarize(title/"execution",execute_proven=a.execute_logical_raw)
        raw.update(revision=guest_revision,host_sha256=evidence[str(host)],
            provider_sha256=evidence[str(provider)],integration_receipt_sha256=receipt_sha)
        (out/"raw-first-draw.json").write_text(json.dumps(raw,indent=2)+"\n")
        result["raw_first_draw"]=raw
        print("RAW_FIRST_DRAW_RECEIPT="+str(out/"raw-first-draw.json"),flush=True)
    (out/"general-engine-observation.json").write_text(json.dumps(result,indent=2)+"\n")
    print(json.dumps(result,indent=2),flush=True)
    return proc.returncode

if __name__=="__main__":
    sys.exit(main())
