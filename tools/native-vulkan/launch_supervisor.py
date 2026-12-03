#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Supervise one native host and Wine PE peer with private RPC and receipts.

The caller supplies verified fixture paths. No title launch authorization
is granted by this module. No inherited RPC credentials are retained.
"""
import hashlib
import json
import os
import pathlib
import re
import signal
import stat
import subprocess
import tempfile
import time

class LaunchFailure(RuntimeError):
    pass

def digest(path):
    h=hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda:f.read(1024*1024),b""):
            h.update(chunk)
    return h.hexdigest()

def private_file(path,size=None):
    s=path.lstat()
    if not stat.S_ISREG(s.st_mode) or s.st_mode&0o077 or s.st_uid!=os.getuid():
        raise LaunchFailure("RPC file is not private")
    if size is not None and s.st_size!=size:
        raise LaunchFailure("RPC file has unexpected extent")

def read_ready(path):
    private_file(path)
    if path.stat().st_size>128:
        raise LaunchFailure("oversized RPC readiness record")
    raw=path.read_text(encoding="ascii")
    if not raw.endswith("\n"):
        return None
    match=re.fullmatch(r"([0-9]{1,5}) ([0-9a-f]{64})\n",raw)
    if not match or not 1<=int(match[1])<=65535:
        raise LaunchFailure("invalid RPC readiness record")
    private_file(path.with_suffix(".arena"),16*1024*1024)
    return match[1],match[2]

def stop_group(proc):
    if proc is None or proc.poll() is not None:
        return
    try:
        os.killpg(proc.pid,signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        try:os.killpg(proc.pid,signal.SIGKILL)
        except ProcessLookupError:pass
        proc.wait(timeout=5)

def atomic_json(path,value):
    temp=path.with_suffix(".tmp")
    with temp.open("x",encoding="utf-8") as f:
        json.dump(value,f,indent=2);f.write("\n")
    temp.replace(path)

# Bound qualification memory independently of total log size.
MAX_LOG_LINE = 1024 * 1024

def log_lines(path):
    with path.open(encoding="utf-8", errors="replace", newline=None) as f:
        while True:
            line=f.readline(MAX_LOG_LINE+1)
            if not line:
                return
            if len(line)>MAX_LOG_LINE:
                raise LaunchFailure("oversized qualification log record")
            yield line.removesuffix("\n")

def scan_log(path, *, exact=(), fragments=(), prefixes=()):
    exact_counts=dict.fromkeys(exact,0)
    fragment_counts=dict.fromkeys(fragments,0)
    first_prefix=dict.fromkeys(prefixes)
    for line in log_lines(path):
        if line in exact_counts:
            exact_counts[line]+=1
        for marker in fragment_counts:
            fragment_counts[marker]+=line.count(marker)
        for prefix in first_prefix:
            if first_prefix[prefix] is None and line.startswith(prefix):
                first_prefix[prefix]=line
    return exact_counts,fragment_counts,first_prefix

def first_diagnostic(paths):
    # Extract the first actionable line, not arbitrary title/module data,
    # credentials or command arguments. Keep full logs local.
    for path in paths:
        if not path.is_file():continue
        try:
            for line in log_lines(path):
                # Report a rejected runtime interface before its downstream
                # exception when the chronological log establishes that order.
                rejected=re.search(r"TuxBox xgameruntime: unsupported API class ([0-9a-fA-F-]{36}) \(interface ([0-9a-fA-F-]{36})\)",line)
                if rejected:
                    return {"log":path.name,"line":rejected.group(0)}
                if any(marker in line for marker in (
                    "WORMHOLE_NATIVE_UNSUPPORTED","MVP RPC FATAL","V06E HOST FAIL",
                    "Vulkan validation ERROR","MVP PRODUCTION LOADER failed",
                    "MVP VM failed","MVP SERIALIZER failure",
                    "err:module:import_dll","err:module:LdrInitializeThunk",
                    "Unhandled exception","err:mscoree:","err:mshtml:","err:setupapi:")):
                    return {"log":path.name,"line":line.strip()[:512]}
        except LaunchFailure:
            return {"log":path.name,"line":"oversized qualification log record"}
    return None

def run_peer(host,guest,shaders,out,env,wine,wineserver,*,marker,host_markers=(),
             guest_markers=(),timeout=330,observe=False,guard=None):
    if observe != (marker is None):
        raise LaunchFailure("observation mode requires no synthetic success marker")
    if not 1<=timeout<=3600:
        raise LaunchFailure("invalid guest timeout")
    host,guest,shaders,out=map(lambda p:pathlib.Path(p).resolve(),(host,guest,shaders,out))
    if not host.is_file() or not guest.is_file() or not shaders.is_dir():
        raise LaunchFailure("missing verified launch input")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    env={k:v for k,v in env.items() if k not in (
        "WORMHOLE_NATIVE_PORT","WORMHOLE_NATIVE_TOKEN","WORMHOLE_NATIVE_ARENA")}
    # This directory did not exist before this call; never kill or modify
    # a Wine server belonging to an existing user prefix.
    prefix=out/"wine-prefix"
    env.update(WINEPREFIX=str(prefix),WINEARCH="win64",WINEDEBUG="-all")
    if observe:
        # The isolated namespace is offline. Do not start optional .NET or
        # HTML component download dialogs. Preserve all provider overrides.
        overrides=env.get("WINEDLLOVERRIDES","").rstrip(";")
        env["WINEDLLOVERRIDES"]=";".join(filter(None,(overrides,"mscoree=d","mshtml=d")))
        env["WINEDEBUG"]="-all,err+all"
    started=time.monotonic()
    report={"passed":False,"phase":"wineboot","host_exit":None,"guest_exit":None,
            "title_execution_verified":False,"title_execution_authorized":False}
    if observe:
        report.update(scope="initialization_observation",guest_started=False,observation_complete=False,
                      optional_wine_components="disabled_for_offline_observation")
    host_proc=guest_proc=aux=None
    prefix_started=False
    def phase(name):
        report["phase"]=name
    def auxiliary(args,log,deadline,stdout_path=None):
        nonlocal aux
        with log.open("wb") as stream:
            if stdout_path is None:
                aux=subprocess.Popen([str(x) for x in args],env=env,stdout=stream,
                                     stderr=subprocess.STDOUT,start_new_session=True)
                code=aux.wait(timeout=deadline)
            else:
                with stdout_path.open("wb") as output:
                    aux=subprocess.Popen([str(x) for x in args],env=env,stdout=output,
                                         stderr=stream,start_new_session=True)
                    code=aux.wait(timeout=deadline)
            aux=None
        if code!=0:raise LaunchFailure("auxiliary process failed")
    try:
        prefix_started=True
        auxiliary([wine,"wineboot.exe","--init"],out/"wineboot.log",120)
        auxiliary([wineserver,"-w"],out/"wineboot-wait.log",45)
        phase("host_ready")
        with tempfile.TemporaryDirectory(prefix="rpc-",dir=out) as tmp:
            ready=pathlib.Path(tmp)/"ready"
            with (out/"host.log").open("wb") as hl,(out/"guest.log").open("wb") as gl:
                try:
                    host_proc=subprocess.Popen([str(host),str(ready),str(shaders)],env=env,
                                               stdout=hl,stderr=subprocess.STDOUT,start_new_session=True)
                    deadline=time.monotonic()+15
                    while True:
                        if host_proc.poll() is not None:raise LaunchFailure("native host exited before readiness")
                        if ready.exists():
                            credentials=read_ready(ready)
                            if credentials is not None:break
                        if time.monotonic()>=deadline:raise LaunchFailure("native host readiness timeout")
                        time.sleep(.025)
                    phase("arena_mapping")
                    auxiliary([wine,"winepath.exe","-w",ready.with_suffix(".arena")],
                              out/"winepath-stderr.log",30,stdout_path=out/"winepath.log")
                    arena_win=(out/"winepath.log").read_text(errors="strict").strip()
                    if not re.fullmatch(r"[A-Za-z]:\\[^\r\n\x00]+",arena_win):
                        raise LaunchFailure("invalid Wine arena path")
                    port,token=credentials
                    guest_env=dict(env,WORMHOLE_NATIVE_PORT=port,WORMHOLE_NATIVE_TOKEN=token,
                                   WORMHOLE_NATIVE_ARENA=arena_win)
                    if observe:
                        guest_env["WINEDEBUG"]="-all,+loaddll,+seh"
                    phase("guest_execution")
                    guest_proc=subprocess.Popen([str(wine),str(guest)],cwd=guest.parent,env=guest_env,
                                                stdout=gl,stderr=subprocess.STDOUT,start_new_session=True)
                    if observe:report["guest_started"]=True
                    deadline=time.monotonic()+timeout
                    next_guard=0.0
                    while True:
                        now=time.monotonic()
                        if guard is not None and now>=next_guard:
                            guard(out)
                            next_guard=now+1.0
                        g=guest_proc.poll();h=host_proc.poll()
                        if h is not None and h!=0:raise LaunchFailure("native host failed during guest execution")
                        if g is not None:
                            if g!=0:raise LaunchFailure("guest returned nonzero status")
                            break
                        if time.monotonic()>=deadline:raise LaunchFailure("guest execution timeout")
                        time.sleep(.05)
                    phase("host_shutdown")
                    if host_proc.wait(timeout=15)!=0:raise LaunchFailure("native host shutdown failed")
                finally:
                    stop_group(guest_proc);stop_group(host_proc);stop_group(aux)
                    if guest_proc is not None:report["guest_exit"]=guest_proc.returncode
                    if host_proc is not None:report["host_exit"]=host_proc.returncode
        phase("receipt_validation")
        if not observe:
            guest_counts,_,_=scan_log(out/"guest.log",exact=(marker,*guest_markers))
            if any(count!=1 for count in guest_counts.values()):
                raise LaunchFailure("missing guest qualification marker or repeated marker")
        required=("V06E HOST PASS",*host_markers)
        _,host_counts,_=scan_log(out/"host.log",fragments=(*required,"Vulkan validation ERROR"))
        if any(host_counts[s]==0 for s in required):
            raise LaunchFailure("missing native host qualification marker")
        if host_counts["Vulkan validation ERROR"]:
            raise LaunchFailure("Vulkan validation failure")
        phase("wine_shutdown")
        auxiliary([wineserver,"-w"],out/"wineserver-wait.log",45)
        if observe:
            report["observation_complete"]=True
        else:
            report["passed"]=True
        phase("complete")
    except (Exception,KeyboardInterrupt) as exc:
        # Never serialize the environment, command arguments or RPC token.
        report["failure"]=str(exc)[:512] if isinstance(exc,LaunchFailure) else type(exc).__name__
        raise
    finally:
        stop_group(aux);stop_group(guest_proc);stop_group(host_proc)
        if prefix_started and not (report["passed"] or report.get("observation_complete")):
            try:
                auxiliary([wineserver,"-k"],out/"wineserver-stop.log",15)
                auxiliary([wineserver,"-w"],out/"wineserver-wait-failure.log",15)
                report["wine_cleanup"]="isolated server stopped"
            except (OSError,subprocess.SubprocessError,LaunchFailure):
                stop_group(aux)
                report["wine_cleanup"]="not confirmed; prefix retained"
        report["seconds"]=round(time.monotonic()-started,3)
        report["diagnostic"]=first_diagnostic([out/"guest.log",out/"host.log",out/"wineboot.log",out/"winepath-stderr.log"])
        report["logs"]={p.name:digest(p) for p in sorted(out.glob("*.log")) if p.is_file()}
        atomic_json(out/"supervision.json",report)
    return report
