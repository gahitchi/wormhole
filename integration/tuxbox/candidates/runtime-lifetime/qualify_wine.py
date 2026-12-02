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


SHARED_PATCH = "f2ecb885ac5ca9f55552cfbb59c71eeeca681c29"
SHARED_QUEUE = "cb4797c6ad4731f85f61230260571a40c25989a9"
SHARED_CONTROL = "e364688133a9ac9a6c8b0d574491ebe4991eb94c"
SHARED_MARKER = "SHARED TASK PORT DLL PASS routing=exact cancellation=isolated nested=retained stale=rejected"


def prepare_shared(source, revision, out):
    """Apply the exact hosted-qualified shared-port extension, separately."""
    root = "integration/tuxbox/candidates/shared-task-ports/"
    patch = prepare.git(prepare.REPO, "cat-file", "blob",
                        revision + ":" + root + "0001-shared-task-ports.patch")
    control = prepare.git(prepare.REPO, "cat-file", "blob",
                          revision + ":" + root + "shared-ports-control.cpp")
    if prepare.blob(patch) != SHARED_PATCH or prepare.blob(control) != SHARED_CONTROL:
        raise ValueError("shared-port candidate identity mismatch")
    prepare.verify_files(source, prepare.FINAL)
    prepare.git(source, "apply", "--check", "-", data=patch)
    prepare.git(source, "apply", "-", data=patch)
    expected = dict(prepare.FINAL)
    expected["runtime/xgameruntime/src/queue.rs"] = SHARED_QUEUE
    prepare.verify_files(source, expected)
    prepare.git(source, "diff", "--check")
    changed = prepare.git(source, "diff", "--name-only", "-z").decode().split("\0")
    if set(filter(None, changed)) != set(expected):
        raise ValueError("unexpected shared-port changed source inventory")
    control_path = out / "shared-ports-control.cpp"
    with control_path.open("xb") as stream:
        stream.write(control)
    return expected, control_path


def qualify(out, sdk, local_source, shared_ports=False, error_diagnostics=False):
    if error_diagnostics and not shared_ports:
        raise ValueError("error diagnostics require the qualified shared-port base")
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
    expected_sources = dict(prepare.FINAL)
    if shared_ports:
        expected_sources, control_source = prepare_shared(source, prepared["wormhole_revision"], out)
    if error_diagnostics:
        import prepare_diagnostics as diagnostics
        lib = source / diagnostics.LIB
        after = diagnostics.transform(lib.read_bytes())
        lib.write_bytes(after)
        expected_sources[diagnostics.LIB] = prepare.blob(after)
        prepare.verify_files(source, expected_sources)
        prepare.git(source, "diff", "--check")
        relative = "integration/tuxbox/candidates/runtime-lifetime/error-diagnostics-control.cpp"
        diagnostic_control = out / "error-diagnostics-control.cpp"
        control_bytes = prepare.git(prepare.REPO, "cat-file", "blob",
                                    prepared["wormhole_revision"] + ":" + relative)
        diagnostic_control.write_bytes(control_bytes)
        diagnostic_control_blob = prepare.blob(control_bytes)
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
    if shared_ports:
        # Use the pinned upstream cross-MSVC toolchain exactly as build.py
        # uses it for the original independent runtime-control executable.
        builder = source / "build.py"
        if builder.read_bytes() != prepare.git(source, "cat-file", "blob", prepare.REVISION + ":build.py"):
            raise ValueError("upstream build helper identity mismatch")
        shared_guest = provider / "shared-ports-control.exe"
        checked_run([sys.executable, "-I", "-B", "-c",
                     "import runpy,sys; from pathlib import Path; "
                     "b=runpy.run_path(sys.argv[1]); t=b['Toolchain'](); "
                     "s=Path(sys.argv[2]); o=Path(sys.argv[3]); "
                     "obj=t.compile(s,o.parent,'/W4','/WX'); "
                     "t.link(o,obj,'xgameruntime.lib','kernel32.lib')",
                     str(builder), str(control_source), str(shared_guest)],
                    env, source, out / "shared-control-build.log", 120)
        shared_sha = digest(shared_guest)
    if error_diagnostics:
        diagnostic_guest = provider / "error-diagnostics-control.exe"
        checked_run([sys.executable, "-I", "-B", "-c",
                     "import runpy,sys; from pathlib import Path; "
                     "b=runpy.run_path(sys.argv[1]); t=b['Toolchain'](); "
                     "s=Path(sys.argv[2]); o=Path(sys.argv[3]); "
                     "obj=t.compile(s,o.parent,'/W4','/WX'); "
                     "t.link(o,obj,'xgameruntime.lib','kernel32.lib')",
                     str(builder), str(diagnostic_control), str(diagnostic_guest)],
                    env, source, out / "diagnostics-control-build.log", 120)
        diagnostic_sha = digest(diagnostic_guest)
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
        if shared_ports:
            shared_log = out / "shared-ports-control.log"
            checked_run(["wine", str(shared_guest)], control_env, provider, shared_log, 90)
            checked_run(["wineserver", "-w"], env, out, out / "shared-control-wait.log", 60)
        if error_diagnostics:
            diagnostic_log = out / "error-diagnostics-control.log"
            checked_run(["wine", str(diagnostic_guest)],
                        dict(env, WINEDEBUG="-all,+loaddll,+seh"),
                        provider, diagnostic_log, 90)
            checked_run(["wineserver", "-w"], env, out, out / "diagnostics-control-wait.log", 60)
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
    prepare.verify_files(source, expected_sources)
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
    if shared_ports:
        if shared_log.stat().st_size > 8 * 1024 * 1024:
            raise ValueError("shared-port log exceeds reviewed limit")
        shared_lines = shared_log.read_text(errors="replace").splitlines()
        if shared_lines.count(SHARED_MARKER) != 1:
            raise ValueError("missing or ambiguous shared-port control marker")
        shared_loaded_path = verify_native_load(shared_lines, dll)
        if digest(shared_guest) != shared_sha:
            raise ValueError("shared-port executable changed during validation")
        if prepare.blob(control_source.read_bytes()) != SHARED_CONTROL:
            raise ValueError("shared-port control source changed")
        receipt.update(shared_port_control_verified=True,
                       shared_port_patch_blob=SHARED_PATCH,
                       shared_port_control_blob=SHARED_CONTROL,
                       shared_port_guest_sha256=shared_sha,
                       shared_port_log_sha256=digest(shared_log),
                       shared_port_native_load_path=shared_loaded_path,
                       final_source_blobs=expected_sources)
        print(SHARED_MARKER, flush=True)
    if error_diagnostics:
        diagnostics.verify_log(diagnostic_log)
        diagnostic_lines = diagnostic_log.read_text(errors="replace").splitlines()
        if diagnostic_lines.count("V07 ERROR DIAGNOSTICS CONTROL PASS") != 1:
            raise ValueError("missing or ambiguous DLL diagnostics marker")
        diagnostic_loaded = verify_native_load(diagnostic_lines, dll)
        if digest(diagnostic_guest) != diagnostic_sha or digest(dll) != dll_sha:
            raise ValueError("diagnostics binary changed")
        if prepare.blob(diagnostic_control.read_bytes()) != diagnostic_control_blob:
            raise ValueError("diagnostics control source changed")
        receipt.update(error_diagnostics_control_verified=True,
                       error_diagnostics_control_blob=diagnostic_control_blob,
                       error_diagnostics_guest_sha256=diagnostic_sha,
                       error_diagnostics_log_sha256=digest(diagnostic_log),
                       error_diagnostics_native_load_path=diagnostic_loaded)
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
    parser.add_argument("--shared-ports", action="store_true", help="qualify the separately pinned shared-port extension")
    parser.add_argument("--error-diagnostics", action="store_true", help="qualify numeric diagnostics with the shared-port DLL")
    args = parser.parse_args()
    try:
        print(json.dumps(qualify(args.out, args.sdk, args.local_source, args.shared_ports, args.error_diagnostics), indent=2))
    except (ValueError, RuntimeError, OSError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Qualification failed: {error}\n")


if __name__ == "__main__":
    main()
