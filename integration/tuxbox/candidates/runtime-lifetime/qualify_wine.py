#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Build and qualify the independent runtime DLL under local Wine.

Uses an existing SDK and compiler; no title inputs, provider installation,
network service access, or launcher changes. Output stays on the local host.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

import prepare

sys.path.insert(0, str(prepare.REPO / "tools/native-vulkan"))
from check_mvp_exports import exports
from audit_mvp_imports import imports

EXPORTS = {"InitializeApiImpl": 1, "InitializeApiImplEx": 2, "QueryApiImpl": 3,
           "UninitializeApiImpl": 4, "XErrorReport": 5}
MARKER = ("xgameruntime PASS init=balanced interfaces=checked manual=ordered "
          "termination=canceled automatic=3 stale=rejected")


def checked_run(args, env, cwd, log, timeout):
    print(f"=== {log.name} ===", flush=True)
    with log.open("xb") as stream:
        result = subprocess.run(args, cwd=cwd, env=env, stdout=stream,
                                stderr=subprocess.STDOUT, timeout=timeout)
    if result.returncode:
        raise RuntimeError(f"exit {result.returncode}: {log}")


def digest(path):
    if not path.is_file() or path.is_symlink() or not 0 < path.stat().st_size <= 64 * 1024 * 1024:
        raise ValueError(f"invalid candidate binary: {path}")
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify_native_load(lines, dll):
    """Match Wine's debugstr_w escaped path, or a literal Windows path.

    Require exactly one native load of the DLL basename. Do not accept
    basename-only matches, another directory, or builtin loads.
    """
    pattern = re.compile(r'\btrace:loaddll:\S+ Loaded L"([^"]+)" at [0-9a-fA-F]+: (native|builtin)$', re.I)
    expected = ("Z:" + str(dll).replace("/", "\\")).casefold()
    expected_escaped = expected.replace("\\", "\\\\")
    records = []
    for line in lines:
        match = pattern.search(line)
        if match and match.group(1).replace("\\\\", "\\").rsplit("\\", 1)[-1].casefold() == dll.name.casefold():
            records.append(match.groups())
    if len(records) != 1:
        raise ValueError(f"expected exactly one DLL load, found {len(records)}")
    observed, kind = records[0]
    if kind.casefold() != "native" or observed.casefold() not in (expected, expected_escaped):
        raise ValueError(f"native DLL load mismatch: {observed!r} ({kind})")
    return observed


def qualify(out, sdk, local_source):
    if not sys.platform.startswith("linux"):
        raise ValueError("this procedure requires Linux")
    out = Path(out).absolute()
    sdk = Path(sdk).resolve(strict=True)
    for name in ("crt/lib/x86_64", "sdk/lib/ucrt/x86_64", "sdk/lib/um/x86_64",
                 "sdk/include/um/windows.h"):
        if not (sdk / name).exists():
            raise ValueError(f"missing SDK component: {sdk / name}")
    for tool in ("git", "cargo", "rustc", "clang-cl", "lld-link", "wine", "wineboot", "wineserver"):
        if not shutil.which(tool):
            raise ValueError(f"missing tool: {tool}")
    out.mkdir(exist_ok=False)
    print(f"RUN_DIRECTORY={out}", flush=True)
    source = out / "source"
    prepared = prepare.prepare(source, local_source)
    env = os.environ.copy()
    # Do not inherit settings that select optional runtime services or
    # redirect a package drive. Use a fresh private Wine prefix.
    for key in ("TUXBOX_WINE_TITLE_TEMP", "TUXBOX_WINE_PACKAGE_DRIVE",
                "TUXBOX_PACKAGED", "WINELOADER", "WINESERVER",
                "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_TARGET_DIR",
                "CARGO_BUILD_TARGET", "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER",
                "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS",
                "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"):
        env.pop(key, None)
    env.update(XWIN_SDK_ROOT=str(sdk), RUSTUP_TOOLCHAIN="1.100.0",
               CARGO_BUILD_JOBS="4", WINEPREFIX=str(out / "prefix"),
               WINEARCH="win64", WINEDEBUG="-all",
               WINEDLLOVERRIDES="mscoree=d;mshtml=d;xgameruntime=n",
               TUXBOX_RUNTIME_SERVICES="0", TUXBOX_RUNTIME_PROBE="0")
    checked_run(["rustc", "--version"], env, source, out / "rust-version.log", 30)
    checked_run(["wine", "--version"], env, source, out / "wine-version.log", 30)
    checked_run([sys.executable, "build.py", "xgameruntime"], env, source,
                out / "provider-build.log", 300)
    provider = source / "build/xgameruntime"
    dll = provider / "xgameruntime.dll"
    guest = provider / "runtime-control.exe"
    dll_sha = digest(dll)
    guest_sha = digest(guest)
    data = dll.read_bytes()
    if exports(data) != EXPORTS:
        raise ValueError("unexpected runtime export contract")
    dependencies = sorted({entry["dll"] for entry in imports(data, targets=None)})
    # Static dependency inventory is recorded, not silently trusted as proof
    # that the title's imports or the complete service ABI are supported.
    try:
        checked_run(["wineboot", "--init"], env, out, out / "wineboot.log", 120)
        checked_run(["wineserver", "-w"], env, out, out / "wineboot-wait.log", 60)
        control_env = dict(env, WINEDEBUG="-all,+loaddll")
        control_log = out / "runtime-control.log"
        checked_run(["wine", str(guest)], control_env, provider, control_log, 90)
        checked_run(["wineserver", "-w"], env, out, out / "control-wait.log", 60)
    finally:
        if (out / "prefix").is_dir():
            subprocess.run(["wineserver", "-k"], env=env, cwd=out, timeout=30,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if control_log.stat().st_size > 8 * 1024 * 1024:
        raise ValueError("control log exceeds reviewed limit")
    lines = control_log.read_text(errors="replace").splitlines()
    if lines.count(MARKER) != 1:
        raise ValueError("missing or ambiguous independent control marker")
    loaded_path = verify_native_load(lines, dll)
    if digest(dll) != dll_sha or digest(guest) != guest_sha:
        raise ValueError("candidate binary changed during validation")
    prepare.verify_files(source, prepare.FINAL)
    receipt = {
        "scope": "independent_wine_dll_lifecycle_control",
        "source_preparation": prepared,
        "provider_sha256": dll_sha,
        "guest_sha256": guest_sha,
        "control_log_sha256": digest(control_log),
        "exports": EXPORTS,
        "imported_dlls": dependencies,
        "wine_version": (out / "wine-version.log").read_text().strip(),
        "rust_version": (out / "rust-version.log").read_text().strip(),
        "native_load_verified": True,
        "native_load_path": loaded_path,
        "lifecycle_control_verified": True,
        "optional_services_enabled": False,
        "service_interoperability_verified": False,
        "title_execution_verified": False,
        "gameplay_verified": False,
    }
    with (out / "qualification.json").open("x", encoding="utf-8") as file:
        json.dump(receipt, file, indent=2, sort_keys=True)
        file.write("\n")
    print("V07 INDEPENDENT WINE DLL CONTROL PASS", flush=True)
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--local-source", type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(qualify(args.out, args.sdk, args.local_source), indent=2))
    except (ValueError, RuntimeError, OSError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Qualification failed: {error}\n")


if __name__ == "__main__":
    main()
