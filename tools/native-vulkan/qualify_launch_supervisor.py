#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Hosted synthetic-only production-name loader supervision gate."""
import argparse
import json
import os
import pathlib
import shutil
import mvp_runtime as mvp
import production_launch as production
import launch_supervisor as supervisor
from check_mvp_exports import verify

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for key in ("host","provider","shaders","out"):
        p.add_argument("--"+key,type=pathlib.Path,required=True)
    a=p.parse_args()
    out=a.out.resolve()
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    verify(a.provider)
    guest=production.build_probe(out/"probe")
    provider=guest.parent/"d3d12_xs.dll"
    mvp.copy_file(a.provider,provider)
    hashes={p:mvp.sha(p) for p in (guest,provider)}
    wine=shutil.which("wine");server=shutil.which("wineserver")
    mvp.require(wine and server,"Wine unavailable")
    # Loader probe performs no translated shader compilation. Do not fetch
    # a compiler or substitute a fake one; these paths are not invoked.
    def environment(root):
        e=mvp.environment(os.environ,root,a.shaders.resolve(),a.shaders.resolve(),True,None)
        e.update(mvp.capacity_profile(256,192,96,None,True))
        e.update(WORMHOLE_NATIVE_DYNAMIC_PRESENT="1",WORMHOLE_NATIVE_MVP_XMEM="1",
                 WORMHOLE_NATIVE_XMEM_ACCESS="1",WORMHOLE_NATIVE_XMEM_WRITEBACK="1",
                 WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS="1",
                 WINEDLLOVERRIDES="d3d12_xs=n;d3d12=b")
        return e
    positive=out/"positive"
    report=supervisor.run_peer(a.host,guest,a.shaders,positive,environment(positive),wine,server,
                 marker=production.MARKER,host_markers=("MVP PROFILE accepted mask=18 backend=native-vulkan",
                   "MVP XMEM PROFILE accepted staged_copy_only=1","V06 RUNTIME_BUDGET bytes=201326592 "),timeout=90)
    mvp.require(report["passed"] and report["host_exit"]==report["guest_exit"]==0,"positive supervision failed")
    # Invalid capacity must be rejected before native device creation.
    # Preserve the real failed guest and termination receipt, not a PASS stub.
    negative=out/"invalid-capacity"
    env=environment(negative)
    env["WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB"]="159"
    try:
        supervisor.run_peer(a.host,guest,a.shaders,negative,env,wine,server,
                            marker=production.MARKER,timeout=30)
    except supervisor.LaunchFailure:
        pass
    else:
        raise RuntimeError("invalid capacity unexpectedly succeeded")
    failed=json.loads((negative/"supervision.json").read_text())
    mvp.require(not failed["passed"] and failed["phase"]=="guest_execution" and
                failed["guest_exit"] not in (0,None) and failed["wine_cleanup"]=="isolated server stopped",
                "invalid capacity failure receipt incomplete")
    mvp.require(all(mvp.sha(p)==h for p,h in hashes.items()),"probe inputs changed")
    mvp.require(not any(positive.glob("rpc-*")) and not any(negative.glob("rpc-*")),
                "temporary RPC files retained")
    print("MVP ORCHESTRATION PASS production_loader=1 invalid_capacity=1 isolated_cleanup=1")
if __name__=="__main__":
    main()
