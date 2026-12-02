#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Read the static dependency closure of the official PC SDK's x64 runtime.

Inventory only. The caller must separately authenticate vendor signatures
before deployment into an independently authored reference application's
temporary directory. No DLLs are loaded or copied here. Dynamic loads and
service/identity requirements are not resolved by static imports.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools/native-vulkan"))
from audit_mvp_imports import imports

RUNTIME = "xgameruntime.dll"
MAX_FILE = 128 * 1024 * 1024
MAX_FILES = 128
MAX_TOTAL = 512 * 1024 * 1024


def inventory(directory):
    directory = Path(directory).resolve(strict=True)
    if not directory.is_dir():
        raise ValueError("SDK runtime directory required")
    files = {}
    for path in directory.iterdir():
        if path.suffix.casefold() != ".dll":
            continue
        if path.is_symlink() or not path.is_file() or path.resolve().parent != directory:
            raise ValueError("unexpected SDK DLL path")
        name = path.name.casefold()
        if name in files or not re.fullmatch(r"[a-z0-9_.-]+\.dll", name):
            raise ValueError("ambiguous or invalid SDK DLL name")
        files[name] = path
    if RUNTIME not in files:
        raise ValueError("official SDK runtime DLL missing")
    pending = [RUNTIME]
    result = {}
    external = set()
    total = 0
    while pending:
        name = pending.pop()
        if name in result:
            continue
        path = files[name]
        size = path.stat().st_size
        total += size
        if len(result) >= MAX_FILES or not 0 < size <= MAX_FILE or total > MAX_TOTAL:
            raise ValueError("SDK dependency inventory exceeds limit")
        data = path.read_bytes()
        if len(data) != size:
            raise ValueError("SDK DLL changed during inventory")
        deps = sorted({entry["dll"] for entry in imports(data, targets=None)})
        result[name] = {
            "name": path.name,
            "size": size,
            "sha256": hashlib.sha256(data).hexdigest(),
            "imported_dlls": deps,
        }
        for dependency in deps:
            if dependency in files:
                pending.append(dependency)
            else:
                external.add(dependency)
    return {
        "scope": "static_and_delay_import_inventory_only",
        "files": [result[name] for name in sorted(result)],
        "external_imports": sorted(external),
        "dynamic_dependencies_verified": False,
        "runtime_initialized": False,
        "service_interoperability_verified": False,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk-bin", type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(inventory(args.sdk_bin), indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
