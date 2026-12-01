#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Select the locally qualified Gaming Runtime lifecycle/queue provider.

The existing control result establishes only the scoped offline lifecycle
and queue contract. It does not establish identity, licensing or privileges.
"""
import re
from pathlib import Path

import mvp_runtime as mvp
import prepare_v07 as v07
import production_launch as production
from check_mvp_exports import exports
from audit_mvp_imports import imports

NAME="xgameruntime.dll"
SHA256="3255943209eedbaea71a54fca85166ac5b639c7dbeee6bcd05b9d082f98799ce"
EXPORTS={"InitializeApiImpl":1,"InitializeApiImplEx":2,"QueryApiImpl":3,
         "UninitializeApiImpl":4,"XErrorReport":5}
DEPENDENCIES={"kernel32.dll","api-ms-win-core-synch-l1-2-0.dll",
              "ntdll.dll","bcryptprimitives.dll"}
MARKER="xgameruntime PASS init=balanced interfaces=checked manual=ordered termination=canceled automatic=3 stale=rejected"

def select(control,records):
    control=Path(control).resolve(strict=True)
    mvp.require(control.is_dir(),"runtime control directory required")
    mvp.require(NAME not in {r["name"].casefold() for r in records},"runtime provider collision")
    dll=production.resolved_file(control/NAME)
    log=production.resolved_file(control/"runtime-control.log")
    mvp.require(dll.parent==control and log.parent==control,"runtime control inputs escaped directory")
    mvp.require(0<dll.stat().st_size<=64*1024*1024,"runtime provider size outside reviewed range")
    mvp.require(0<log.stat().st_size<=8*1024*1024,"runtime control log size outside reviewed range")
    v07.require_hash(dll,SHA256)
    data=dll.read_bytes()
    import hashlib
    mvp.require(hashlib.sha256(data).hexdigest()==SHA256,"runtime provider changed")
    mvp.require(exports(data)==EXPORTS,"runtime export identity mismatch")
    mvp.require({r["dll"] for r in imports(data,targets=None)}==DEPENDENCIES,
                "runtime dependency inventory mismatch")
    lines=log.read_text(errors="replace").splitlines()
    mvp.require(lines.count(MARKER)==1,"missing or repeated runtime control marker")
    loaded=[line for line in lines if "trace:loaddll:" in line and
            re.search(r'\\xgameruntime\.dll" at [0-9a-fA-F]+: native$',line,re.I)]
    mvp.require(len(loaded)==1,"runtime native load evidence missing or ambiguous")
    s=dll.stat()
    return {"name":NAME,"source":str(dll),"kind":"provider","device":s.st_dev,
            "inode":s.st_ino,"size":s.st_size,"mtime_ns":s.st_mtime_ns}

def configure(env,enabled):
    # Disable unqualified offline user/service emulation and unknown-class
    # probing even if ambient variables requested them. Do not impersonate
    # identities, privileges, account or entitlement services.
    env.update(TUXBOX_RUNTIME_SERVICES="0",TUXBOX_RUNTIME_PROBE="0")
    if enabled:
        env["WINEDLLOVERRIDES"]+=";xgameruntime=n"
    return env
