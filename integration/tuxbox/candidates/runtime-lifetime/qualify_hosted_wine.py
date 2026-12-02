#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent GNU-target DLL link/load qualification on hosted Linux.

Use the already prepared exact public source. No game, SDK download,
provider upload, installation, or optional service exposure. The GNU
build is a separate toolchain result, not a local MSVC binary receipt.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys

import prepare
from qualify_wine import EXPORTS, MARKER, checked_run, digest, exports, imports, verify_native_load

TARGET = "x86_64-pc-windows-gnu"
TOOLCHAIN = "1.95.0"
SHARED_QUEUE = "cb4797c6ad4731f85f61230260571a40c25989a9"
SHARED_CONTROL = "e364688133a9ac9a6c8b0d574491ebe4991eb94c"
SHARED_MARKER = "SHARED TASK PORT DLL PASS routing=exact cancellation=isolated nested=retained stale=rejected"


def run(source, out, shared_ports=False):
    source = source.resolve(strict=True)
    out = out.absolute()
    if not sys.platform.startswith("linux"):
        raise ValueError("hosted GNU control requires Linux")
    if not out.parent.is_dir():
        raise ValueError("output parent must exist")
    expected_sources = dict(prepare.FINAL)
    if shared_ports:
        expected_sources["runtime/xgameruntime/src/queue.rs"] = SHARED_QUEUE
    prepare.verify_files(source, expected_sources)
    if prepare.git(source, "rev-parse", "HEAD").decode().strip() != prepare.REVISION:
        raise ValueError("unexpected upstream identity")
    changed = prepare.git(source, "diff", "--name-only", "-z").decode().split("\0")
    if set(filter(None, changed)) != set(prepare.FINAL):
        raise ValueError("unexpected changed source inventory")
    for tool in ("cargo", "wine", "wineboot", "wineserver",
                 "x86_64-w64-mingw32-gcc", "x86_64-w64-mingw32-g++"):
        if not shutil.which(tool):
            raise ValueError(f"missing tool: {tool}")
    out.mkdir(exist_ok=False)
    env = os.environ.copy()
    for key in ("TUXBOX_WINE_TITLE_TEMP", "TUXBOX_WINE_PACKAGE_DRIVE",
                "TUXBOX_PACKAGED", "WINELOADER", "WINESERVER",
                "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTC_WRAPPER",
                "RUSTC_WORKSPACE_WRAPPER"):
        env.pop(key, None)
    env.update(RUSTUP_TOOLCHAIN=TOOLCHAIN,
               CARGO_TARGET_DIR=str(out / "target"),
               CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="x86_64-w64-mingw32-gcc",
               RUSTFLAGS="-C target-feature=+crt-static",
               WINEPREFIX=str(out / "prefix"), WINEARCH="win64", WINEDEBUG="-all",
               WINEDLLOVERRIDES="mscoree=d;mshtml=d;xgameruntime=n",
               TUXBOX_RUNTIME_SERVICES="0", TUXBOX_RUNTIME_PROBE="0")
    log = out / "staticlib.log"
    checked_run(["cargo", "+" + TOOLCHAIN, "rustc", "--locked", "--release",
                 "-p", "tuxbox-xgameruntime", "--lib", "--target", TARGET,
                 "--", "--print", "native-static-libs"],
                env, source, log, 300)
    # Rust reports the native libraries required by its static archive.
    # Accept only library options, not arbitrary linker or shell commands.
    matches = re.findall(r"(?m)native-static-libs:\s+([^\r\n]+)", log.read_text(errors="replace"))
    if len(matches) != 1:
        raise ValueError("missing or ambiguous Rust static-library dependencies")
    libraries = shlex.split(matches[0])
    if not libraries or any(not re.fullmatch(r"-l[:A-Za-z0-9_.+-]+", lib) for lib in libraries):
        raise ValueError("unexpected native static-library link arguments")
    archive = out / "target" / TARGET / "release" / "libtuxbox_xgameruntime.a"
    if not archive.is_file():
        raise ValueError("Rust static archive missing")
    src = source / "runtime/xgameruntime"
    dll = out / "xgameruntime.dll"
    implib = out / "libxgameruntime.dll.a"
    guest = out / "runtime-control.exe"
    # Exact explicit DEF exports; force the five roots from the archive.
    checked_run(["x86_64-w64-mingw32-gcc", "-shared", "-static",
                 "-Wl,--exclude-all-symbols", "-Wl,--no-undefined",
                 "-Wl,--no-insert-timestamp", f"-Wl,--out-implib,{implib}",
                 "-o", str(dll), str(src / "xgameruntime.def"),
                 *[f"-Wl,-u,{name}" for name in EXPORTS],
                 str(archive), *libraries],
                env, out, out / "dll-link.log", 120)
    checked_run(["x86_64-w64-mingw32-g++", "-std=c++17", "-O2",
                 "-static", "-Wl,--no-insert-timestamp", str(src / "guest.cpp"),
                 str(implib), "-o", str(guest)],
                env, out, out / "guest-link.log", 120)
    if shared_ports:
        control = prepare.REPO / "integration/tuxbox/candidates/shared-task-ports/shared-ports-control.cpp"
        if prepare.blob(control.read_bytes()) != SHARED_CONTROL:
            raise ValueError("unexpected shared-port control source")
        shared_guest = out / "shared-ports-control.exe"
        checked_run(["x86_64-w64-mingw32-g++", "-std=c++17", "-O2",
                     "-Wall", "-Wextra", "-Werror", "-static", "-Wl,--no-insert-timestamp",
                     str(control), str(implib), "-o", str(shared_guest)],
                    env, out, out / "shared-guest-link.log", 120)
        shared_sha = digest(shared_guest)
    dll_sha, guest_sha = digest(dll), digest(guest)
    data = dll.read_bytes()
    if exports(data) != EXPORTS:
        raise ValueError("GNU DLL export contract mismatch")
    dependencies = sorted({entry["dll"] for entry in imports(data, targets=None)})
    try:
        checked_run(["wineboot", "--init"], env, out, out / "wineboot.log", 120)
        checked_run(["wineserver", "-w"], env, out, out / "wineboot-wait.log", 60)
        log = out / "runtime-control.log"
        checked_run(["wine", str(guest)], dict(env, WINEDEBUG="-all,+loaddll"),
                    out, log, 90)
        checked_run(["wineserver", "-w"], env, out, out / "control-wait.log", 60)
        if shared_ports:
            shared_log = out / "shared-ports-control.log"
            checked_run(["wine", str(shared_guest)], dict(env, WINEDEBUG="-all,+loaddll"),
                        out, shared_log, 90)
            checked_run(["wineserver", "-w"], env, out, out / "shared-control-wait.log", 60)
    finally:
        if (out / "prefix").is_dir():
            subprocess.run(["wineserver", "-k"], env=env, cwd=out, timeout=30,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if log.stat().st_size > 8 * 1024 * 1024:
        raise ValueError("control log exceeds limit")
    lines = log.read_text(errors="replace").splitlines()
    if lines.count(MARKER) != 1:
        raise ValueError("independent control marker missing or ambiguous")
    loaded_path = verify_native_load(lines, dll)
    if digest(dll) != dll_sha or digest(guest) != guest_sha:
        raise ValueError("candidate binary changed")
    prepare.verify_files(source, expected_sources)
    receipt = {
        "scope": "hosted_independent_gnu_wine_dll_control",
        "upstream_revision": prepare.REVISION,
        "source_blobs": expected_sources,
        "target": TARGET,
        "rust_toolchain": TOOLCHAIN,
        "provider_sha256": dll_sha,
        "guest_sha256": guest_sha,
        "control_log_sha256": digest(log),
        "exports": EXPORTS,
        "imported_dlls": dependencies,
        "native_load_verified": True,
        "native_load_path": loaded_path,
        "lifecycle_control_verified": True,
        "local_msvc_binary_verified": False,
        "optional_services_enabled": False,
        "service_interoperability_verified": False,
        "title_execution_verified": False,
    }
    if shared_ports:
        if shared_log.stat().st_size > 8 * 1024 * 1024:
            raise ValueError("shared control log exceeds limit")
        shared_lines = shared_log.read_text(errors="replace").splitlines()
        if shared_lines.count(SHARED_MARKER) != 1:
            raise ValueError("shared-port control marker missing or ambiguous")
        verify_native_load(shared_lines, dll)
        if digest(shared_guest) != shared_sha:
            raise ValueError("shared-port guest changed")
        receipt.update(shared_port_control_verified=True,
                       shared_port_guest_sha256=shared_sha,
                       shared_port_log_sha256=digest(shared_log))
        print(SHARED_MARKER, flush=True)
    with (out / "qualification.json").open("x", encoding="utf-8") as file:
        json.dump(receipt, file, indent=2, sort_keys=True)
        file.write("\n")
    print("V07 HOSTED GNU WINE DLL CONTROL PASS", flush=True)
    print(json.dumps(receipt, indent=2, sort_keys=True))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--shared-ports", action="store_true", help="qualify the separately pinned shared-port candidate")
    args = parser.parse_args()
    try:
        run(args.source, args.out, args.shared_ports)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Hosted qualification failed: {error}\n")


if __name__ == "__main__":
    main()
