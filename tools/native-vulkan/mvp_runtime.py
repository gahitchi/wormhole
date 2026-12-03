#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Revision-pinned, synthetic-only consolidated Vulkan MVP bundle.
No game data, reference DLL replacement or desktop D3D12 fallback.
"""
import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import struct
import subprocess
import sys
import tempfile

import launch_supervisor as supervisor
from binary_input import assemble_fixture
from check_mvp_exports import RETAIL_ABI, verify as verify_exports
from prepare_compute_library import fspx_container
from qualify_leonida_compiler import PIN, TREE, TRANSLATOR, git

ROOT = pathlib.Path(__file__).resolve().parents[2]
FORMAT = "wormhole-native-mvp-v1"
BUILD_PROFILES = ("release", "native-tuned")
BRIDGES = ("compile_runtime_compute.py", "compile_rdna2.py", "binary_input.py",
           "qualify_leonida_compiler.py", "test_pe_rpc.py")
FILES = frozenset(("native-host", "d3d12_xs_native.dll", "xbox-compute-guest.exe",
                   "root.guest", "graphics-root.guest", "vs.guest", "ps.guest",
                   "cs.guest", "pso-library/fixture.whpso", "graphics-receipt.json",
                   "pe-imports.txt", "build-inventory.json", *("bridge/" + n for n in BRIDGES)))
PROFILE = {
    "WORMHOLE_NATIVE_MVP": "1",
    "WORMHOLE_NATIVE_GRAPHICS": "1",
    "WORMHOLE_NATIVE_COMPUTE": "1",
    "WORMHOLE_NATIVE_PRESENT": "1",
    "WORMHOLE_NATIVE_INLINE_ROOTS": "1",
    "WORMHOLE_NATIVE_DESCRIPTOR_HEAPS": "1",
    "WORMHOLE_NATIVE_BUFFER_TABLES": "1",
    "WORMHOLE_NATIVE_TEXTURE_HEAPS": "1",
    "WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB": "128",
    "WORMHOLE_NATIVE_GPU_ARENA_MIB": "32",
}
GUEST_MARKER = "MVP CONSOLIDATED PASS devices=1 lists=1 dispatches=2 draws=2 words=128 pixels=64 presents=1"
HOST_MARKERS = (
    "MVP PROFILE accepted mask=18 backend=native-vulkan",
    "V02M IMAGE_PLACE ",
    "V02M IMAGE_HEAP_CLOSE ",
    "V02M IMAGE_HEAP_FREE ",
    "V06 COMPUTE_JIT_COMPILE packages=1",
    "V06 COMPUTE_DISK_CACHE hit=0",
    "V06 TABLE_BATCH_UPLOAD snapshots=2 bytes=64 extra_submissions=0",
    "V06 MIXED_NATIVE groups=5 dispatches=2 copies=1 image_ops=4 submissions=1",
    "V06S PRESENT PASS frame=1 token=11",
    "V06I PIPELINE_CREATE",
    "V06Q COMPUTE_CREATE",
    "V06 GPU_ARENA_CREATE bytes=33554432",
)

def require(condition, message):
    if not condition:
        raise RuntimeError(message)

def sha(path):
    return supervisor.digest(path)

def run(args, **kw):
    subprocess.run([str(x) for x in args], check=True, **kw)

def compiler_identity(source):
    require(git(source, "rev-parse", PIN + "^{tree}").decode().strip() == TREE,
            "compiler tree mismatch")
    require(git(source, "rev-parse", PIN + ":tools/rdna2spirv.py").decode().strip() == TRANSLATOR,
            "compiler translator mismatch")

def check_revision(revision):
    require(re.fullmatch(r"[0-9a-f]{40}", revision) is not None, "full commit required")
    require(git(ROOT, "rev-parse", "HEAD").decode().strip() == revision, "checkout identity mismatch")
    run(["git", "-C", ROOT, "diff", "--quiet"])
    run(["git", "-C", ROOT, "diff", "--cached", "--quiet"])

def copy_file(source, destination):
    destination.parent.mkdir(parents=True, exist_ok=True)
    require(source.is_file() and not source.is_symlink(), "invalid input: " + source.name)
    shutil.copy2(source, destination)

def verify_bundle(bundle, revision, software):
    manifest_path = bundle / "manifest.json"
    require(manifest_path.is_file() and not manifest_path.is_symlink(), "invalid manifest")
    manifest = json.loads(manifest_path.read_text())
    require(manifest.get("format") == FORMAT and manifest.get("backend") == "native-vulkan"
            and manifest.get("revision") == revision and manifest.get("software") is software
            and manifest.get("title_execution_authorized") is False
            and manifest.get("compiler") == {"commit": PIN, "tree": TREE, "translator": TRANSLATOR}
            and manifest.get("profile") == PROFILE, "bundle identity/profile mismatch")
    require(set(manifest.get("files", {})) == FILES, "unexpected manifest entries")
    observed = set()
    for path in bundle.rglob("*"):
        require(not path.is_symlink(), "symlink in bundle")
        if path.is_file():
            observed.add(path.relative_to(bundle).as_posix())
        else:
            require(path.is_dir(), "unexpected file type")
    require(observed == FILES | {"manifest.json"}, "unexpected bundle file inventory")
    for name in sorted(FILES):
        require(sha(bundle / name) == manifest["files"][name], "bundle hash mismatch: " + name)
    # Legacy accepted manifests did not have this top-level field.
    # A new explicit profile must match the sealed build inventory.
    if "provider_abi" in manifest:
        require(manifest["provider_abi"] == RETAIL_ABI, "unknown provider ABI")
    if "cargo_profile" in manifest:
        profile = build_profile(manifest["cargo_profile"])
        inventory = json.loads((bundle / "build-inventory.json").read_text())
        require(inventory.get("cargo_profile") == profile, "Cargo build profile mismatch")
    require(os.access(bundle / "native-host", os.X_OK), "native host not executable")
    return manifest

def capacity_profile(logical, physical, arena, reserve, software):
    values=(logical,physical,arena)
    require(all(type(n) is int for n in values),"capacity values must be integer MiB")
    require(128<=logical<=8192 and 32<=arena<=4095 and arena+64<=physical<=logical,
            "invalid logical/physical/arena capacity relationship")
    require(reserve is None if software else type(reserve) is int and 64<=reserve<=1024,
            "software requires no explicit reserve; hardware requires 64..1024 MiB")
    profile={"WORMHOLE_NATIVE_MVP_CAPACITY":"1",
             "WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB":str(logical),
             "WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB":str(physical),
             "WORMHOLE_NATIVE_GPU_ARENA_MIB":str(arena)}
    if reserve is not None:
        profile["WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB"]=str(reserve)
    return profile

def environment(base, out, bundle, source, software, device):
    # No inherited experimental toggles, RPC credentials or DLL overrides.
    env = {k: v for k, v in base.items()
           if not k.startswith("WORMHOLE_") and k not in
           ("WINEDLLOVERRIDES", "WINEDLLPATH", "WINEPREFIX", "WINEARCH", "WINEDEBUG",
            "PYTHONPATH", "PYTHONHOME", "PYTHONOPTIMIZE")}
    env.update(PROFILE)
    env.update(WINEPREFIX=str(out / "wine-prefix"), WINEARCH="win64", WINEDEBUG="-all",
               PYTHONDONTWRITEBYTECODE="1", PYTHONNOUSERSITE="1",
               VK_LAYER_ENABLES="VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT",
               WORMHOLE_NATIVE_COMPUTE_JIT_SCRIPT=str(bundle / "bridge/compile_runtime_compute.py"),
               WORMHOLE_NATIVE_COMPUTE_JIT_SOURCE=str(source),
               WORMHOLE_NATIVE_SHADER_CACHE=str(out / "shader-cache"))
    if software:
        env["WORMHOLE_REQUIRE_CPU"] = "1"
    else:
        require(device is not None and re.fullmatch(r"[0-9a-fA-F]{4}:[0-9a-fA-F]{4}", device),
                "explicit hardware vendor:device required")
        env["WORMHOLE_REQUIRE_DEVICE_ID"] = device.lower()
    return env

def build_profile(profile):
    require(profile in BUILD_PROFILES, "unsupported Cargo build profile")
    return profile

def native_build_command(profile):
    return ["cargo", "+1.85.1", "build", "--locked", "--profile",
            build_profile(profile), "--bin", "native-host"]

def native_build_environment(base, target):
    blocked = {"RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTC",
               "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET",
               "CARGO_BUILD_RUSTFLAGS", "CARGO_BUILD_RUSTC",
               "CARGO_BUILD_RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER"}
    env = {k: v for k, v in base.items()
           if k not in blocked and not k.startswith("CARGO_PROFILE_")
           and not (k.startswith("CARGO_TARGET_") and k.endswith("_RUSTFLAGS"))}
    env["CARGO_TARGET_DIR"] = str(target)
    return env

def build(a):
    check_revision(a.revision)
    profile = build_profile(getattr(a, "cargo_profile", "release"))
    source = a.source.resolve()
    compiler_identity(source)
    out = a.out.resolve()
    require(not out.exists(), "bundle output already exists")
    crate = ROOT / "crates/wormhole-vulkan"
    fixture = crate / "fixtures"
    guest = ROOT / "guest"
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".mvp-build-", dir=out.parent) as tmp:
        tmp = pathlib.Path(tmp)
        stage = tmp / "bundle"
        stage.mkdir(mode=0o700)
        target = a.cargo_target.resolve() if a.cargo_target else tmp / "target"
        build_env = native_build_environment(os.environ, target)
        run(native_build_command(profile), cwd=crate, env=build_env)
        commands = {"cargo": ["cargo", "+1.85.1", "--version"],
                    "rustc": ["rustc", "+1.85.1", "--version"],
                    "mingw": ["x86_64-w64-mingw32-gcc", "--version"],
                    "llvm": ["llvm-mc", "--version"], "spirv_val": ["spirv-val", "--version"]}
        inventory = {name: subprocess.check_output(args, text=True, timeout=30, env=build_env).splitlines()[0]
                     for name, args in commands.items()}
        inventory["python"] = sys.version
        inventory["cargo_profile"] = profile
        (stage / "build-inventory.json").write_text(json.dumps(inventory, indent=2) + "\n")
        copy_file(target / profile / "native-host", stage / "native-host")
        cc = "x86_64-w64-mingw32-gcc"
        run([cc, "-Wl,--no-insert-timestamp", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-Wno-misleading-indentation",
             "-shared", guest / "xbox-native-provider.c", guest / "rpc-client.c",
             guest / "xmem-backing.c", fixture / "xbox-native-provider.def", "-lws2_32", "-luuid", "-o", stage / "d3d12_xs_native.dll"])
        verify_exports(stage / "d3d12_xs_native.dll", abi=RETAIL_ABI)
        run([cc, "-Wl,--no-insert-timestamp", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", fixture / "xbox-compute-guest.c",
             "-luuid", "-o", stage / "xbox-compute-guest.exe"])
        imports = subprocess.check_output(["x86_64-w64-mingw32-objdump", "-p",
                                           str(stage / "d3d12_xs_native.dll")], text=True)
        dlls = [l.split("DLL Name:")[1].strip().lower() for l in imports.splitlines() if "DLL Name:" in l]
        require(bool(dlls) and not set(dlls).intersection(("d3d12.dll", "dxgi.dll", "d3d12_xs.dll")),
                "unexpected reference provider import")
        (stage / "pe-imports.txt").write_text(imports)
        for name in BRIDGES:
            copy_file(pathlib.Path(__file__).with_name(name), stage / "bridge" / name)
        graphics = tmp / "graphics"
        cmd = [sys.executable, "-E", "-B", pathlib.Path(__file__).with_name("prepare_pso_library.py"),
               "--compiler", a.graphics.resolve(), "--out", graphics]
        if a.software:
            cmd.append("--software")
        run(cmd)
        for name in ("vs.guest", "ps.guest", "pso-library/fixture.whpso"):
            copy_file(graphics / name, stage / name)
        copy_file(graphics / "root.guest", stage / "graphics-root.guest")
        copy_file(graphics / "receipt.json", stage / "graphics-receipt.json")
        # Independent synthetic native compute container used by the existing raw-table gate.
        def words(*x):
            return struct.pack("<" + "I" * len(x), *x)
        root = words(1,2,24,0,0,0,0,0,48,1,0,76,1,56,1,1,0,0,0,0,0,1)
        (stage / "root.guest").write_bytes(b"DXBC" + bytes(16) + words(1,44+len(root),1,36)
                                          + b"RTS0" + words(len(root)) + root)
        code = tmp / "table.bin"
        assemble_fixture(["s_mov_b32 s6, s4","s_mov_b32 s7, 0","s_load_dwordx4 s[8:11], s[6:7], 0x0",
                          "s_waitcnt lgkmcnt(0)","v_lshlrev_b32 v1, 2, v0","v_mov_b32 v2, s5",
                          "buffer_store_dword v2, v1, s[8:11], 0 offen","s_endpgm"], 64, code)
        blob = bytearray(fspx_container(code.read_bytes(), configured=True))
        off = struct.unpack_from("<I", blob, 32)[0]
        require(blob[off:off+4] == b"ACCC", "unexpected compute container")
        struct.pack_into("<I", blob, off+8+48+24, 12)
        (stage / "cs.guest").write_bytes(blob)
        manifest = {"format": FORMAT, "backend": "native-vulkan", "revision": a.revision,
                    "software": a.software, "title_execution_authorized": False,
                    "compiler": {"commit": PIN, "tree": TREE, "translator": TRANSLATOR},
                    "profile": PROFILE, "cargo_profile": profile, "provider_abi": RETAIL_ABI, "files": {n: sha(stage / n) for n in sorted(FILES)}}
        (stage / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        verify_bundle(stage, a.revision, a.software)
        require(not out.exists(), "bundle output appeared during build")
        stage.rename(out)
    print("MVP BUNDLE PASS revision=" + a.revision)

def launch(a):
    bundle, out, source = a.bundle.resolve(), a.out.resolve(), a.source.resolve()
    require(out != bundle and bundle not in out.parents and out not in bundle.parents,
            "receipt must be separate from bundle")
    check_revision(a.revision)
    manifest = verify_bundle(bundle, a.revision, a.software)
    profile = manifest.get("cargo_profile", "release")
    compiler_identity(source)
    env = environment(os.environ, out, bundle, source, a.software, a.device)
    # Capacity overrides are receipt-scoped, not changes to sealed binaries.
    requested=(a.logical_mib,a.physical_mib,a.arena_mib,a.reserve_mib)
    capacity=None
    if any(n is not None for n in requested):
        capacity=capacity_profile(*requested,a.software)
        env.update(capacity)
    if a.dynamic_present:
        env["WORMHOLE_NATIVE_DYNAMIC_PRESENT"]="1"
    out.mkdir(mode=0o700, parents=True, exist_ok=False)
    guest = bundle / "xbox-compute-guest.exe"
    fixture_hash = None
    if a.xmem_fixture:
        # Only the repository-owned fake provider may be used here. Preserve
        # the sealed bundle and keep fixture DLLs away from production staging.
        check_revision(a.revision)
        stage = out / "synthetic-xmem-stage"
        shutil.copytree(bundle, stage)
        verify_bundle(stage, a.revision, a.software)
        fake = stage / "xmem.dll"
        run(["x86_64-w64-mingw32-gcc", "-std=c11", "-Wall", "-Wextra", "-Werror",
             "-shared", ROOT / "crates/wormhole-vulkan/fixtures/xmem-backing-fake.c", "-o", fake])
        fixture_hash = sha(fake)
        guest = stage / "xbox-compute-guest.exe"
        env.update(WORMHOLE_NATIVE_MVP_XMEM="1", WORMHOLE_NATIVE_XMEM_ACCESS="1",
                   WORMHOLE_NATIVE_XMEM_WRITEBACK="1", WINEDLLOVERRIDES="xmem=n;d3d12_xs_native=n;d3d12=b")
    # Reuse the qualified production supervisor for the consolidated run.
    wine=shutil.which(a.wine)
    require(wine is not None,"Wine executable unavailable")
    server=pathlib.Path(wine).parent/"wineserver"
    require(server.is_file() and os.access(server,os.X_OK),"matching wineserver unavailable")
    env["WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"]="1"
    host_markers=["V06 MIXED_NATIVE groups=5 dispatches=2 copies=1 image_ops=4 submissions=1"]
    if not a.software:
        vendor,device=a.device.lower().split(":")
        host_markers.append(f"selected_identity vendor={vendor} device={device} ")
    guest_markers=("MVP XMEM DATAFLOW PASS compute_words=16 cross_page_bytes=64 writes=2 guards=2 leases_balanced=1",) if a.xmem_fixture else ()
    supervisor.run_peer(bundle/"native-host",guest,bundle,out/"execution",env,wine,str(server),
                        marker=GUEST_MARKER,host_markers=host_markers,guest_markers=guest_markers,timeout=330)
    required_markers = tuple(
        "V06 GPU_ARENA_CREATE bytes="+str(a.arena_mib*1024*1024)
        if capacity and marker.startswith("V06 GPU_ARENA_CREATE bytes=") else marker
        for marker in HOST_MARKERS)
    dynamic_marker="MVP WSI GENERATION id=1 extent="
    xmem_marker="MVP XMEM PROFILE accepted staged_copy_only=1"
    error_marker="Vulkan validation ERROR"
    capacity_marker=("V06 RUNTIME_BUDGET bytes="+str(a.physical_mib*1024*1024)+" ") if capacity else None
    fragments=(*required_markers,dynamic_marker,xmem_marker,error_marker)
    if capacity_marker:
        fragments+= (capacity_marker,)
    _,counts,selected=supervisor.scan_log(out/"execution/host.log",fragments=fragments,
                                         prefixes=("selected_identity ",))
    if not a.software:
        identity=selected["selected_identity "]
        require(identity is not None,"hardware identity not observed")
        vendor,device=a.device.lower().split(":")
        require(f"vendor={vendor} device={device} " in identity and "type=CPU" not in identity,
                "CPU substitution or device mismatch rejected")
    for marker in required_markers:
        require(counts[marker]==1,"missing or repeated native marker: "+marker)
    if a.dynamic_present:
        require(counts[dynamic_marker]==1,"dynamic presentation not observed")
    if capacity_marker:
        require(counts[capacity_marker]>0,"capacity not observed")
    require(counts[error_marker]==0,"Vulkan validation error")
    verify_bundle(bundle, a.revision, a.software)
    if a.xmem_fixture:
        require(counts[xmem_marker]==1,"combined profile not observed")
        require(sha(fake)==fixture_hash, "fixture DLL changed")
        for name in FILES:
            require(sha(stage / name)==sha(bundle / name), "fixture stage changed: "+name)
    receipt = {"passed": True, "scope": "synthetic_consolidated_mvp_xmem" if a.xmem_fixture else "synthetic_consolidated_mvp",
               "synthetic_xmem_sha256": fixture_hash,
               "capacity_profile": capacity,
               "dynamic_present": a.dynamic_present, "revision": a.revision,
               "backend": "native-vulkan", "software": a.software, "device": a.device,
               "cargo_profile": profile,
               "title_execution_authorized": False, "title_execution_verified": False,
               "manifest_sha256": sha(bundle / "manifest.json"),
               "logs": {n: sha(out / "execution" / n) for n in ("host.log", "guest.log")},
               "wineboot_sha256": sha(out / "execution/wineboot.log"),
               "supervision_sha256": sha(out / "execution/supervision.json")}
    supervisor.atomic_json(out / "receipt.json",receipt)
    print("MVP LAUNCH PASS")

def main():
    p = argparse.ArgumentParser(description=__doc__)
    sub = p.add_subparsers(dest="action", required=True)
    b = sub.add_parser("build")
    b.add_argument("--graphics", type=pathlib.Path, required=True)
    b.add_argument("--cargo-target", type=pathlib.Path)
    b.add_argument("--cargo-profile", choices=BUILD_PROFILES, default="release")
    b.add_argument("--software", action="store_true")
    l = sub.add_parser("launch")
    l.add_argument("--bundle", type=pathlib.Path, required=True)
    l.add_argument("--wine", default="wine")
    l.add_argument("--dynamic-present", action="store_true", help="Opt into native X11 lifecycle in the synthetic run")
    l.add_argument("--xmem-fixture", action="store_true", help="Run the independent synthetic XMem extension, never a title")
    for key in ("logical","physical","arena","reserve"):
        l.add_argument("--"+key+"-mib",type=int,help="Explicit capacity qualification; no title execution")
    g = l.add_mutually_exclusive_group(required=True)
    g.add_argument("--software", action="store_true")
    g.add_argument("--device")
    for q in (b, l):
        q.add_argument("--revision", required=True)
        q.add_argument("--source", type=pathlib.Path, required=True)
        q.add_argument("--out", type=pathlib.Path, required=True)
    a = p.parse_args()
    require(re.fullmatch(r"[0-9a-f]{40}", a.revision) is not None, "full revision required")
    (build if a.action == "build" else launch)(a)

if __name__ == "__main__":
    main()
