#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Select the locally qualified Gaming Runtime lifecycle/queue provider.

The existing control result establishes only the scoped offline lifecycle
and queue contract. It does not establish identity, licensing or privileges.
"""
import re
import json
import hashlib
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


# Exact independently qualified local V07K result. This is a diagnostic
# candidate only: services/probe stay disabled and the old baseline remains.
INTEGRATED_SHA256="d1d51959d0dad7ae659cfa2a206583bba1edd84b73b3df958fc16acf07141c1a"
INTEGRATED_REV="08dadf3a3de297cd87971a6911e9225fe6f72d18"
INTEGRATED_UPSTREAM="11a278a993652c6d0b39399531282d10705daddc"
INTEGRATED_BLOBS={
    "runtime/xgameruntime/Cargo.toml":"a9d9521aefa292b978ccc42291dc4df431422c63",
    "runtime/xgameruntime/src/lib.rs":"7b8a10f7e5a28a544b0ef16b9dc181493d6e27c9",
    "runtime/xgameruntime/src/probe.rs":"5a02631b426f8d4de8f887098d866a4c5f43229b",
    "runtime/xgameruntime/src/queue.rs":"cb4797c6ad4731f85f61230260571a40c25989a9",
    "runtime/xgameruntime/src/services.rs":"77432fde4ea0091eba1dba39dabcdf37f1ae469e",
}
INTEGRATED_CONTROLS=(
    ("runtime-control.log","control_log_sha256",
     "4196d9ef395761991845919c4c6301412114428d399ff39dfdcdc355a6cc585d",MARKER,
     "native_load_path"),
    ("shared-ports-control.log","shared_port_log_sha256",
     "09004b8ae2aab1440caa177e85371d36ee6a08f356f8eb2ae04663c1a6b039c5",
     "SHARED TASK PORT DLL PASS routing=exact cancellation=isolated nested=retained stale=rejected",
     "shared_port_native_load_path"),
    ("error-diagnostics-control.log","error_diagnostics_log_sha256",
     "dce328084e888c97e3d47c327513c11f43c7e9b49368a884d4b7c5359f38752e",
     "V07 ERROR DIAGNOSTICS CONTROL PASS","error_diagnostics_native_load_path"),
)

def integrated_file(root,relative,limit):
    # Reject aliases, including parent components inside the qualification.
    p=root
    for part in Path(relative).parts:
        p=p/part
        mvp.require(not p.is_symlink(),"qualification input symlink")
    resolved=production.resolved_file(p)
    mvp.require(resolved==p and 0<resolved.stat().st_size<=limit,
                "qualification input extent or identity mismatch")
    return resolved

def select_integrated(root,records):
    root=Path(root).resolve(strict=True)
    mvp.require(root.is_dir(),"runtime qualification directory required")
    mvp.require(NAME not in {r["name"].casefold() for r in records},"runtime provider collision")
    receipt=integrated_file(root,"qualification.json",1024*1024)
    r=json.loads(receipt.read_text())
    mvp.require(r.get("scope")=="independent_wine_dll_lifecycle_control"
                and r.get("provider_sha256")==INTEGRATED_SHA256
                and r.get("final_source_blobs")==INTEGRATED_BLOBS
                and r.get("exports")==EXPORTS
                and set(r.get("imported_dlls",[]))==DEPENDENCIES,
                "integrated qualification identity mismatch")
    prep=r.get("source_preparation",{})
    mvp.require(prep.get("wormhole_revision")==INTEGRATED_REV
                and prep.get("upstream_revision")==INTEGRATED_UPSTREAM,
                "integrated preparation revision mismatch")
    mvp.require(all(r.get(k) is True for k in ("native_load_verified","lifecycle_control_verified",
                "shared_port_control_verified","error_diagnostics_control_verified"))
                and all(r.get(k) is False for k in ("optional_services_enabled","service_interoperability_verified",
                "title_execution_verified","gameplay_verified")),
                "integrated qualification scope mismatch")
    dll=integrated_file(root,"source/build/xgameruntime/"+NAME,64*1024*1024)
    data=dll.read_bytes()
    mvp.require(hashlib.sha256(data).hexdigest()==INTEGRATED_SHA256,"integrated provider identity mismatch")
    mvp.require(exports(data)==EXPORTS and {e["dll"] for e in imports(data,targets=None)}==DEPENDENCIES,
                "integrated provider ABI inventory mismatch")
    expected=("Z:"+str(dll).replace("/","\\")).casefold()
    expected_escaped=expected.replace("\\","\\\\")
    pattern=re.compile(r'\btrace:loaddll:\S+ Loaded L"([^"]+)" at [0-9a-fA-F]+: (native|builtin)
    # Disable unqualified offline user/service emulation and unknown-class
    # probing even if ambient variables requested them. Do not impersonate
    # identities, privileges, account or entitlement services.
    env.update(TUXBOX_RUNTIME_SERVICES="0",TUXBOX_RUNTIME_PROBE="0")
    if enabled:
        env["WINEDLLOVERRIDES"]+=";xgameruntime=n"
    return env
,re.I)
    for name,key,digest,marker,pathkey in INTEGRATED_CONTROLS:
        log=integrated_file(root,name,8*1024*1024)
        raw=log.read_bytes()
        mvp.require(r.get(key)==digest and hashlib.sha256(raw).hexdigest()==digest,
                    "integrated control log identity mismatch: "+name)
        lines=raw.decode(errors="replace").splitlines()
        mvp.require(lines.count(marker)==1,"integrated control marker mismatch: "+name)
        loaded=[]
        for line in lines:
            match=pattern.search(line)
            if match and match.group(1).replace("\\\\","\\").rsplit("\\",1)[-1].casefold()==NAME:
                loaded.append(match.groups())
        mvp.require(len(loaded)==1 and loaded[0][1].casefold()=="native"
                    and loaded[0][0].casefold() in (expected,expected_escaped)
                    and loaded[0][0]==r.get(pathkey),"integrated native load mismatch: "+name)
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
