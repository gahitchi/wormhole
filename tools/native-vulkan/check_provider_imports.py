#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Fail closed on unbundled dependencies of the native PE provider."""
import argparse
import pathlib
import re
from audit_mvp_imports import imports

SYSTEM_DLLS = frozenset({"kernel32.dll", "msvcrt.dll", "ucrtbase.dll", "ws2_32.dll"})

def validate(records):
    dlls = {row["dll"].lower() for row in records}
    if not dlls:
        raise ValueError("provider has no imports")
    unexpected = sorted(d for d in dlls if d not in SYSTEM_DLLS and
                        not re.fullmatch(r"api-ms-win-crt-[a-z]+-l1-1-0\.dll", d))
    if unexpected:
        raise ValueError("unexpected provider dependency: " + ", ".join(unexpected))
    return sorted(dlls)

def verify(path):
    if path.stat().st_size > 64*1024*1024:
        raise ValueError("provider exceeds size limit")
    return validate(imports(path.read_bytes(), targets=None))

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("provider", type=pathlib.Path)
    print("MVP PROVIDER IMPORTS PASS " + ", ".join(verify(p.parse_args().provider)))
