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

from binary_input import assemble_fixture
from prepare_compute_library import fspx_container
from qualify_leonida_compiler import PIN, TREE, TRANSLATOR, git

ROOT = pathlib.Path(__file__).resolve().parents[2]
FORMAT = "wormhole-native-mvp-v1"
BRIDGES = ("compile_runtime_compute.py", "compile_rdna2.py", "binary_input.py",
           "qualify_leonida_compiler.py", "test_pe_rpc.py")
FILES = frozenset(("native-host", "d3d12_xs_native.dll", "xbox-compute-guest.exe",
                   "root.guest", "graphics-root.guest", "vs.guest", "ps.guest",
                   "cs.guest", "pso-library/fixture.whpso", "graphics-receipt.json",
                   "pe-imports.txt", *("bridge/" + n for n in BRIDGES)))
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
    return hashlib.sha256(path.read_bytes()).hexdigest()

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
    require(os.access(bundle / "native-host", os.X_OK), "native host not executable")
    return manifest

def environment(base, out, bundle, source, software, device):
    # No inherited experimental toggles, RPC credentials or DLL overrides.
    env = {k: v for k, v in base.items()
           if not k.startswith("WORMHOLE_") and k not in
           ("WINEDLLOVERRIDES", "WINEDLLPATH", "WINEPREFIX", "WINEARCH", "WINEDEBUG",
            "PYTHONPATH", "PYTHONHOME")}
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

def build(a):
    check_revision(a.revision)
    source = a.source.resolve()
    compiler_identity(source)
    out = a.out.resolve()
    require(not out.exists(), "bundle output already exists")
    crate = ROOT / "crates/wormhole-vulkan"
    fixture = crate / "fixtures"
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".mvp-build-", dir=out.parent) as tmp:
        tmp = pathlib.Path(tmp)
        stage = tmp / "bundle"
        stage.mkdir(mode=0o700)
        target = a.cargo_target.resolve() if a.cargo_target else tmp / "target"
        run(["cargo", "+1.85.1", "build", "--locked", "--release", "--bin", "native-host"],
            cwd=crate, env=dict(os.environ, CARGO_TARGET_DIR=str(target)))
        copy_file(target / "release/native-host", stage / "native-host")
        cc = "x86_64-w64-mingw32-gcc"
        run([cc, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-Wno-misleading-indentation",
             "-shared", fixture / "xbox-native-provider.c", fixture / "rpc-client.c",
             fixture / "xmem-backing.c", "-lws2_32", "-luuid", "-o", stage / "d3d12_xs_native.dll"])
        run([cc, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", fixture / "xbox-compute-guest.c",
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
        cmd = [sys.executable, pathlib.Path(__file__).with_name("prepare_pso_library.py"),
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
                    "profile": PROFILE, "files": {n: sha(stage / n) for n in sorted(FILES)}}
        (stage / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        verify_bundle(stage, a.revision, a.software)
        require(not out.exists(), "bundle output appeared during build")
        stage.rename(out)
    print("MVP BUNDLE PASS revision=" + a.revision)

def host_evidence(host, software, device, validation_spec=None):
    """Require the actual selected device and validation layer in the receipt."""
    for marker in HOST_MARKERS:
        require(host.count(marker) == 1, "missing or repeated native marker: " + marker)
    require("Vulkan validation ERROR" not in host, "Vulkan validation error")
    layers = re.findall(r"^validation_layer spec=(\d+\.\d+\.\d+) implementation=(\d+)\s*$",
                        host, re.MULTILINE)
    devices = re.findall(r"^selected_identity vendor=([0-9a-f]{4}) device=([0-9a-f]{4}) "
                         r"type=(\w+) driver_version_raw=(\d+) api_version_raw=(\d+)\s*$",
                         host, re.MULTILINE)
    require(len(layers) == 1 and len(devices) == 1, "missing or ambiguous host identity")
    spec, implementation = layers[0]
    vendor, product, kind, driver, api = devices[0]
    require(validation_spec is None or spec == validation_spec, "validation layer version mismatch")
    require((kind == "CPU") if software else
            (kind != "CPU" and device is not None and vendor + ":" + product == device.lower()),
            "unexpected selected device")
    return {"validation_layer": {"spec": spec, "implementation": int(implementation)},
            "selected_device": {"id": vendor + ":" + product, "type": kind,
                                "driver_version_raw": int(driver), "api_version_raw": int(api)}}


def write_receipt(out, receipt):
    # A failure is evidence, never a successful qualification. Preserve any
    # logs that exist even when startup fails before the peer is launched.
    receipt["logs"] = {n: sha(out / "execution" / n)
                       for n in ("host.log", "guest.log")
                       if (out / "execution" / n).is_file()}
    if (out / "wineboot.log").is_file():
        receipt["wineboot_sha256"] = sha(out / "wineboot.log")
    with tempfile.NamedTemporaryFile(mode="w", dir=out, prefix=".receipt-",
                                     delete=False) as tmp:
        pending = pathlib.Path(tmp.name)
        try:
            tmp.write(json.dumps(receipt, indent=2) + "\n")
            tmp.flush()
            os.fsync(tmp.fileno())
        except BaseException:
            pending.unlink(missing_ok=True)
            raise
    try:
        pending.replace(out / "receipt.json")
    finally:
        pending.unlink(missing_ok=True)


def launch(a):
    bundle, out, source = a.bundle.resolve(), a.out.resolve(), a.source.resolve()
    require(out != bundle and bundle not in out.parents and out not in bundle.parents,
            "receipt must be separate from bundle")
    require(a.validation_spec is None or re.fullmatch(r"\d+\.\d+\.\d+", a.validation_spec),
            "invalid required validation layer version")
    verify_bundle(bundle, a.revision, a.software)
    compiler_identity(source)
    env = environment(os.environ, out, bundle, source, a.software, a.device)
    manifest_identity = sha(bundle / "manifest.json")
    out.mkdir(mode=0o700, parents=True, exist_ok=False)
    receipt = {"passed": False, "scope": "synthetic_consolidated_mvp",
               "revision": a.revision, "backend": "native-vulkan", "software": a.software,
               "device": a.device, "required_validation_spec": a.validation_spec,
               "title_execution_authorized": False, "title_execution_verified": False,
               "manifest_sha256": manifest_identity}
    stage = "wineboot"
    try:
        # Initialize the isolated prefix before opening the host's 60s accept window.
        with (out / "wineboot.log").open("w") as log:
            run([a.wine, "wineboot.exe", "--init"], env=env, stdout=log, stderr=subprocess.STDOUT, timeout=120)
        stage = "native_peer_execution"
        cmd = [sys.executable, "-B", bundle / "bridge/test_pe_rpc.py", "--host", bundle / "native-host",
               "--guest", bundle / "xbox-compute-guest.exe", "--shaders", bundle,
               "--out", out / "execution", "--wine", a.wine, "--guest-timeout", "330",
               "--marker", GUEST_MARKER, "--host-marker", "V06 MIXED_NATIVE groups=5 dispatches=2 copies=1 image_ops=4 submissions=1"]
        if not a.software:
            cmd.extend(["--require-device", a.device])
        run(cmd, env=env)
        stage = "host_evidence"
        host = (out / "execution/host.log").read_text()
        receipt.update(host_evidence(host, a.software, a.device, a.validation_spec))
        require((out / "execution/guest.log").is_file(), "missing guest log")
        stage = "post_launch_bundle_identity"
        verify_bundle(bundle, a.revision, a.software)
        require(sha(bundle / "manifest.json") == manifest_identity, "manifest changed during launch")
        receipt["passed"] = True
    except Exception as exc:
        receipt["failure"] = {"stage": stage, "type": type(exc).__name__, "message": str(exc)}
        write_receipt(out, receipt)
        raise
    write_receipt(out, receipt)
    print("MVP LAUNCH PASS")

def main():
    p = argparse.ArgumentParser(description=__doc__)
    sub = p.add_subparsers(dest="action", required=True)
    b = sub.add_parser("build")
    b.add_argument("--graphics", type=pathlib.Path, required=True)
    b.add_argument("--cargo-target", type=pathlib.Path)
    b.add_argument("--software", action="store_true")
    l = sub.add_parser("launch")
    l.add_argument("--bundle", type=pathlib.Path, required=True)
    l.add_argument("--wine", default="wine")
    l.add_argument("--validation-spec", help="Require exact Vulkan validation layer spec version")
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
