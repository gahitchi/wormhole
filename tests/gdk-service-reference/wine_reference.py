#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent official PC GDK reference under Wine; never a title provider.

The SDK is downloaded from its public package source, not a game. The Windows
job authenticates the exact runtime signature; this job verifies identical
bytes and observes the documented public API only. No account or service
installation, substitution, or network access is required during execution.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import zipfile

VERSION = "2610.0.9661"
DLL_HASH = "7852dfd8dae0d74d82419a9740af7996725dd8cc2aee0d32ba7e145e8dcb0ac3"
SDK_PATH = "native/261000/windows/bin/x64/xgameruntime.dll"

def classify_diagnostics(lines):
    """Distinguish Wine debug notifications from actual loader failures.

    Counts are log mentions, not unique exception occurrences. Never treat
    a generic debug print or an HRESULT in application text as loader failure.
    """
    diagnostics=[]
    debug_print_mentions=0
    patterns=(
        ("missing_import",r"Library [A-Za-z0-9_.-]+\.dll .* not found"),
        ("unimplemented_function",r"unimplemented function [A-Za-z0-9_.-]+(?:\.[A-Za-z0-9_@?]+)?"),
    )
    for line in lines:
        if re.search(r"\b(?:0x)?4001000[6a]\b",line,re.I):
            debug_print_mentions+=1
        found=[]
        for kind,pattern in patterns:
            match=re.search(pattern,line,re.I)
            if match:
                found.append((kind,match.group(0)))
        if re.search(r"\berr:module:",line,re.I):
            match=re.search(r"(?:status|error|code)[ =:]+(?:0x)?[0-9a-fA-F]{8}\b",line,re.I)
            if match:
                found.append(("loader_error",match.group(0)))
        if re.search(r"\b(?:trace|warn|err):seh:",line,re.I):
            match=re.search(r"\b(?:exception code|code)[ =:]+(?:0x)?([0-9a-fA-F]{8})\b",line,re.I)
            if match and match.group(1).lower() not in ("40010006","4001000a"):
                found.append(("exception_trace","code=0x"+match.group(1).lower()))
        for kind,detail in found:
            record={"kind":kind,"detail":re.sub(r"[^A-Za-z0-9_.@? :()=-]","?",detail)[:240]}
            if record not in diagnostics and len(diagnostics)<24:
                diagnostics.append(record)
    return diagnostics,debug_print_mentions

def digest(path):
    if not path.is_file() or path.is_symlink() or not 0 < path.stat().st_size <= 128*1024**2:
        raise ValueError("invalid input extent")
    return hashlib.sha256(path.read_bytes()).hexdigest()

def stage(package, evidence, out):
    r = json.loads((evidence/"reference-input.json").read_text())
    exe = evidence/"connectivity.exe"
    if (r.get("sdk_version") != VERSION or r.get("runtime_sha256") != DLL_HASH
            or r.get("microsoft_signature_verified") is not True
            or digest(exe) != r.get("executable_sha256")):
        raise ValueError("reference input identity mismatch")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    app = out/"app"
    app.mkdir()
    with zipfile.ZipFile(package) as archive:
        entries = [i for i in archive.infolist() if i.filename == SDK_PATH]
        if len(entries) != 1 or not 0 < entries[0].file_size <= 128*1024**2:
            raise ValueError("unexpected SDK runtime inventory")
        data = archive.read(entries[0])
    if hashlib.sha256(data).hexdigest() != DLL_HASH:
        raise ValueError("official PC runtime hash mismatch")
    (app/"xgameruntime.dll").write_bytes(data)
    shutil.copyfile(exe,app/"connectivity.exe")
    if digest(app/"connectivity.exe") != r["executable_sha256"]:
        raise ValueError("reference executable changed")
    (out/"input.json").write_text(json.dumps(r,indent=2)+"\n")

def observe(out):
    out = out.resolve(strict=True)
    app = out/"app"
    r = json.loads((out/"input.json").read_text())
    dll = app/"xgameruntime.dll"
    exe = app/"connectivity.exe"
    if digest(dll) != DLL_HASH or digest(exe) != r["executable_sha256"]:
        raise ValueError("reference binary changed")
    if (out/"prefix").exists():
        raise ValueError("fresh Wine prefix required")
    # Namespace is supplied by the CI invocation. Assert there is only
    # loopback before running any vendor code.
    interfaces = {p.name for p in Path("/sys/class/net").iterdir()}
    if interfaces != {"lo"}:
        # sysfs can reflect host namespace mounts; /proc/net/dev is scoped.
        interfaces = {line.split(":",1)[0].strip() for line in
                      Path("/proc/net/dev").read_text().splitlines()[2:] if ":" in line}
    if interfaces != {"lo"}:
        raise ValueError("isolated network namespace required")
    env = dict(os.environ,WINEPREFIX=str(out/"prefix"),WINEARCH="win64",
               WINEDEBUG="-all",WINEDLLOVERRIDES="mscoree=d;mshtml=d;xgameruntime=n")
    for key in ("WINELOADER","WINESERVER","WINEPATH","WINEDLLPATH"):
        env.pop(key,None)
    report = {"scope":"independent_public_pc_gdk_under_wine",
              "sdk_version":VERSION,"runtime_sha256":DLL_HASH,
              "reference_executable_sha256":r["executable_sha256"],
              "wine_version":subprocess.check_output(["wine","--version"],text=True,timeout=10).strip(),
              "network_isolated":True,"runtime_initialized":False,
              "native_module_observed":False,"connectivity_query_verified":False,
              "console_abi_verified":False,"account_or_entitlement_verified":False,
              "service_interoperability_verified":False,"title_execution_verified":False}
    def run(name,cmd,timeout,debug="-all"):
        with (out/(name+".log")).open("xb") as f:
            return subprocess.run(cmd,cwd=app,env=dict(env,WINEDEBUG=debug),
                                  stdout=f,stderr=subprocess.STDOUT,timeout=timeout).returncode
    try:
        if run("wineboot",["wineboot","--init"],120) or run("wineboot-wait",["wineserver","-w"],60):
            raise RuntimeError("Wine prefix setup failed")
        for mode,args in (("connectivity",[]),("task-queue",["--task-queue"]),
                          ("user-capabilities",["--user-capabilities"]),
                          ("network-events",["--network-events"]),
                          ("user-events",["--user-events"]),
                          ("qualified-controls",["--qualified-controls"])):
            result = {"exit_code":run(mode,["wine",str(exe),*args],60,"-all,err+all,+loaddll,+seh")}
            log = out/(mode+".log")
            if log.stat().st_size > 8*1024**2:
                raise ValueError("reference log exceeds limit")
            lines = log.read_text(errors="replace").splitlines()
            for field in ("runtime_initialize","title_id_query","connectivity_query","user_max_query",
                          "network_queue_create","network_register",
                          "user_event_queue_create","user_event_register"):
                values = [m.group(1).lower() for line in lines if
                          (m:=re.fullmatch(field+r"=(0x[0-9a-fA-F]{8})",line))]
                if len(values)==1: result[field]=values[0]
            paths = [line.split("=",1)[1] for line in lines if line.startswith("runtime_module_path=")]
            expected = ("Z:"+str(dll).replace("/","\\")).casefold()
            result["module_path_matches"] = len(paths)==1 and paths[0].casefold()==expected
            pattern=re.compile(r'\btrace:loaddll:\S+ Loaded L"([^"]+)" at [0-9a-fA-F]+: (native|builtin)$',re.I)
            loaded=[]
            for line in lines:
                match=pattern.search(line)
                if match and match.group(1).replace("\\\\","\\").rsplit("\\",1)[-1].casefold()=="xgameruntime.dll":
                    loaded.append(match.groups())
            result["exact_native_load"] = (len(loaded)==1 and loaded[0][1].casefold()=="native"
                and loaded[0][0].replace("\\\\","\\").casefold()==expected)
            result["task_queue_contract_marker"] = lines.count("task_queue_reference=pass")==1
            # Preserve the specific first loader/exception boundary without
            # publishing arbitrary process output or full debug traces.
            result["initialization_returned"]="runtime_initialize" in result
            diagnostics,debug_print_mentions = classify_diagnostics(lines)
            result["debug_print_code_mentions"]=debug_print_mentions
            result["loader_diagnostics"]=diagnostics
            for field in ("user_max_available","user_signout_supported",
                          "network_initial_notification","network_unregister_completed",
                          "network_post_unregister_quiet","network_invalid_callback",
                          "user_event_unregister_completed","user_event_post_unregister_quiet",
                          "user_event_none_observed"):
                values=[line.split("=",1)[1] for line in lines
                        if re.fullmatch(field+r"=[01]",line)]
                if len(values)==1: result[field]=int(values[0])
            result["network_event_marker"]=lines.count("network_event_reference=pass")==1
            result["user_event_marker"]=lines.count("user_event_reference=pass")==1
            if mode=="qualified-controls":
                for field in ("combined_queue_exit","combined_user_exit","combined_user_events_exit",
                              "combined_session_closed","combined_closed_dispatch_rejected"):
                    values=[m.group(1) for line in lines if
                            (m:=re.fullmatch(field+r"=(\d{1,3})",line))]
                    if len(values)==1: result[field]=int(values[0])
                result["combined_reference_marker"]=lines.count("combined_reference=pass")==1
            report[mode]=result
            if run(mode+"-wait",["wineserver","-w"],60):
                raise RuntimeError("Wine process cleanup failed")
        c=report["connectivity"]
        report["native_module_observed"]=c["exact_native_load"]
        report["runtime_initialized"]=c["exact_native_load"] and c["module_path_matches"] and c.get("runtime_initialize")=="0x00000000"
        report["connectivity_query_verified"]=report["runtime_initialized"] and c["exit_code"]==0 and c.get("connectivity_query")=="0x00000000"
        q=report["task-queue"]
        report["public_queue_control_verified"]=q["exact_native_load"] and q["module_path_matches"] and q["exit_code"]==0 and q["task_queue_contract_marker"]
        u=report["user-capabilities"]
        report["public_user_capabilities_observed"]=(
            u["exact_native_load"] and u["module_path_matches"]
            and u.get("runtime_initialize")=="0x00000000"
            and u.get("user_max_query")=="0x00000000"
            and u.get("user_max_available")==1
            and u.get("user_signout_supported") in (0,1))
        n=report["network-events"]
        report["public_network_events_verified"]=(
            n["exact_native_load"] and n["module_path_matches"]
            and n.get("runtime_initialize")=="0x00000000"
            and n.get("network_register")=="0x00000000"
            and n["exit_code"]==0 and n["network_event_marker"]
            and n.get("network_initial_notification")==1
            and n.get("network_unregister_completed")==1
            and n.get("network_post_unregister_quiet")==1
            and n.get("network_invalid_callback")==0)
        e=report["user-events"]
        report["public_user_event_lifecycle_verified"]=(
            e["exact_native_load"] and e["module_path_matches"]
            and e.get("runtime_initialize")=="0x00000000"
            and e.get("user_event_register")=="0x00000000"
            and e["exit_code"]==0 and e["user_event_marker"]
            and e.get("user_event_unregister_completed")==1
            and e.get("user_event_post_unregister_quiet")==1
            and e.get("user_event_none_observed")==1)
        report["public_user_event_delivery_verified"]=False
        combined=report["qualified-controls"]
        report["public_combined_session_verified"]=(
            combined["exact_native_load"] and combined["module_path_matches"]
            and combined.get("runtime_initialize")=="0x00000000"
            and combined["exit_code"]==0 and combined["combined_reference_marker"]
            and all(combined.get(k)==0 for k in ("combined_queue_exit","combined_user_exit",
                "combined_user_events_exit"))
            and all(combined.get(k)==1 for k in ("combined_session_closed",
                "combined_closed_dispatch_rejected")))
        report["observation_complete"]=True
    except (OSError,ValueError,RuntimeError,subprocess.TimeoutExpired) as exc:
        report["observation_complete"]=False
        report["observation_error"]=type(exc).__name__+": "+str(exc)
        raise
    finally:
        if (out/"prefix").is_dir():
            subprocess.run(["wineserver","-k"],env=env,timeout=30,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        (out/"reference.json").write_text(json.dumps(report,indent=2)+"\n")
        print(json.dumps(report,indent=2))
    if digest(dll)!=DLL_HASH or digest(exe)!=r["executable_sha256"]:
        raise ValueError("reference binary changed during observation")

def main():
    p=argparse.ArgumentParser(description=__doc__)
    sub=p.add_subparsers(dest="action",required=True)
    s=sub.add_parser("stage")
    for key in ("package","evidence","out"): s.add_argument("--"+key,type=Path,required=True)
    o=sub.add_parser("observe")
    o.add_argument("--out",type=Path,required=True)
    a=p.parse_args()
    if a.action=="stage": stage(a.package,a.evidence,a.out)
    else: observe(a.out)

if __name__=="__main__": main()
