#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Fetch the exact compiler pin from an explicitly authorized HTTPS source.
No credentials, alternate discovery, or pin substitutions.
"""
import argparse
import os
import pathlib
import subprocess
import time
from urllib.parse import urlsplit
from qualify_leonida_compiler import PIN, TREE, TRANSLATOR, git

DEFAULT = "https://git.tuxy.dev/tuxy/Leonida.git"

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=pathlib.Path, required=True)
    a = p.parse_args()
    url = os.environ.get("WORMHOLE_LEONIDA_SOURCE_URL") or DEFAULT
    parsed = urlsplit(url)
    if (parsed.scheme != "https" or not parsed.hostname or parsed.username is not None
            or parsed.password is not None or parsed.query or parsed.fragment
            or any(c.isspace() for c in url)):
        raise SystemExit("Authorized compiler source must be a credential-free HTTPS Git URL")
    out = a.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    env = dict(os.environ, GIT_TERMINAL_PROMPT="0")
    subprocess.run(["git", "init", "-q", str(out)], check=True, env=env)
    for attempt in range(3):
        try:
            r = subprocess.run(["git", "-C", str(out), "-c", "credential.helper=",
                                "fetch", "--no-tags", "--depth=1", url, PIN],
                               env=env, capture_output=True, text=True, timeout=90)
            if r.returncode == 0:
                break
            if any(x in r.stderr.lower() for x in ("could not read username", "authentication failed", "401", "403")):
                raise SystemExit("BLOCKED: compiler source requires authorization; configure an authorized URL or use the existing local pinned checkout")
            print("Compiler fetch failed on attempt", attempt + 1, flush=True)
        except subprocess.TimeoutExpired:
            print("Compiler fetch timed out on attempt", attempt + 1, flush=True)
        if attempt != 2:
            time.sleep(3)
    else:
        raise SystemExit("BLOCKED: exact compiler revision unavailable")
    if (git(out, "rev-parse", PIN + "^{tree}").decode().strip() != TREE
            or git(out, "rev-parse", PIN + ":tools/rdna2spirv.py").decode().strip() != TRANSLATOR):
        raise SystemExit("Compiler identity mismatch")
    print("MVP COMPILER SOURCE PASS exact_pin=" + PIN)

if __name__ == "__main__":
    main()
