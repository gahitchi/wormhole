#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Read-only preflight of the exact V07K runtime and V07L graphics bundle.

This does not launch a title, enable optional services, or grant access.
Original accepted receipts and installations remain unchanged.
"""
import argparse
import json
from pathlib import Path
import tempfile

import launch_supervisor as sup
import mvp_runtime as mvp
import observe_v07 as observation
import prepare_v07 as v07
import prepare_v07_support as support
import production_launch as production
import production_overlay as overlay
import v07_runtime_control as runtime
from check_mvp_exports import exports

REVISION = "4ce3d90e9bdb5516db1c28b7ba73e846a9a1eebe"
INTEGRATED = "f2347aa7a66563f2b53ca2b962866547c0ad1c742e3841cfdb13e06a13597cae"
SUPERVISION = "659c556a3ce25360503e908f3dd9c4fa8859cba092f9e7387212b23bcc3bb9e2"
PROBE = "cd60b1238c9fd6439297db72b5af29426c6e5eebf33a25d38879063ee085abf7"
PLAN = "b7098346f2150c7c86bfb369f12e8aff9793bcbdb7370e67724104a78f88926e"
PROBE_SUPERVISION = "d038d2052b7e607e82c7089198548d6faadb64a85e1cc0f102d0e6c5ad15a446"

def verify_optimized(run):
    run = run.resolve(strict=True)
    summary = json.loads(production.resolved_file(run/"summary.json").read_text())
    mvp.require(summary.get("scope") == "consolidated_launch_qualification"
                and summary.get("passed") is True
                and summary.get("revision") == REVISION
                and summary.get("device") == v07.DEVICE
                and summary.get("software") is False
                and summary.get("dynamic_present") is True
                and summary.get("receipt_sha256") == INTEGRATED
                and summary.get("supervision_sha256") == SUPERVISION
                and summary.get("production_probe_sha256") == PROBE
                and summary.get("title_execution_authorized") is False
                and summary.get("title_execution_verified") is False
                and summary.get("actual_xmem_transfer_verified") is False,
                "optimized acceptance summary mismatch")
    for relative, digest in (
        ("execution/receipt.json", INTEGRATED),
        ("execution/execution/supervision.json", SUPERVISION),
        ("production-probe/receipt.json", PROBE),
        ("production-probe/execution/supervision.json", PROBE_SUPERVISION),
        ("production-plan/plan.json", PLAN),
    ):
        v07.require_hash(run/relative, digest)
    ir = json.loads((run/"execution/receipt.json").read_text())
    pr = json.loads((run/"production-probe/receipt.json").read_text())
    mvp.require(ir.get("passed") is True and ir.get("revision") == REVISION
                and ir.get("supervision_sha256") == SUPERVISION
                and ir.get("synthetic_xmem_sha256")
                and pr.get("passed") is True and pr.get("revision") == REVISION
                and pr.get("actual_xmem_loaded") is True
                and pr.get("actual_xmem_transfer_verified") is False
                and pr.get("plan_sha256") == PLAN
                and pr.get("supervision_sha256") == PROBE_SUPERVISION,
                "optimized qualification contract mismatch")
    plan,bundle,compiler = production.verify_plan(run/"production-plan", accepted_revision=REVISION)
    expected = mvp.capacity_profile(256,192,96,512,False)
    mvp.require(bundle == run/"bundle" and plan["device"] == v07.DEVICE
                and not plan["software"] and plan["capacity_profile"] == expected
                and summary["capacity_profile"] == expected and ir["capacity_profile"] == expected
                and ir.get("manifest_sha256") == mvp.sha(bundle/"manifest.json"),
                "optimized manifest or capacity mismatch")
    return plan,bundle,compiler,run/"production-plan/providers"

def replace_providers(records, providers):
    result = []
    replaced = set()
    for rec in records:
        name = rec["name"]
        if name in overlay.FILES:
            mvp.require(rec["kind"] == "provider", "unexpected core provider record")
            p = production.resolved_file(providers/name)
            s = p.stat()
            result.append(dict(rec, source=str(p), device=s.st_dev, inode=s.st_ino,
                               size=s.st_size, mtime_ns=s.st_mtime_ns))
            replaced.add(name)
        else:
            result.append(dict(rec))
    mvp.require(replaced == overlay.FILES, "incomplete core provider replacement")
    return result

def resolve_inputs(a):
    mvp.require(a.runtime_control is None and a.runtime_qualification is not None,
                "optimized bundle requires the qualified integrated runtime")
    prior,entry,records,old_bundle,old_compiler,old_hashes = observation.load_inputs(a)
    old_plan,_,_,_ = v07.verify_baseline(a.accepted_run.resolve(strict=True))
    plan,bundle,compiler,providers = verify_optimized(a.optimized_run)
    mvp.require(plan["modules"] == old_plan["modules"] and compiler == old_compiler,
                "private input or compiler identity changed")
    new_records = replace_providers(records, providers)
    hashes = dict(old_hashes)
    for name in overlay.FILES:
        hashes[name] = sup.digest(providers/name)
    mvp.require(hashes["xmem.dll"] == old_hashes["xmem.dll"], "XMem identity changed")
    by_name = {r["name"]:Path(r["source"]) for r in new_records}
    mvp.require(len(by_name) == len(new_records), "duplicate mount names")
    maps = {name:exports(by_name[name].read_bytes(), reference=True) for name in support.SUPPORT}
    maps[runtime.NAME] = runtime.EXPORTS
    deps = v07.dependency_inventory(new_records,entry,providers,support_exports=maps)
    mvp.require(set(old_hashes)-{runtime.NAME} <= set(deps["module_hashes"]),
                "previous static dependency closure incomplete")
    mvp.require(all(hashes.get(name) == digest for name,digest in deps["module_hashes"].items()),
                "integrated dependency identity mismatch")
    for name,digest in hashes.items():
        v07.require_hash(by_name[name],digest)
    return prior,entry,new_records,bundle,compiler,hashes,deps

def prepare(a):
    mvp.check_revision(a.revision)
    a.runtime_control = None
    prior,entry,new_records,bundle,compiler,hashes,deps = resolve_inputs(a)
    by_name = {r["name"]:Path(r["source"]) for r in new_records}
    out = a.out.resolve()
    for p in (entry.parent,bundle,compiler,mvp.ROOT,
              a.accepted_run.resolve(),a.optimized_run.resolve(),
              a.runtime_qualification.resolve(),a.support_root.resolve(),
              a.preparation.resolve().parent,a.support_receipt.resolve().parent):
        mvp.require(out!=p and p not in out.parents and out not in p.parents,"output overlaps input")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    report = {"scope":"read_only_integrated_preflight","passed":False,
              "revision":a.revision,"optimized_bundle_revision":REVISION,
              "optimized_plan_sha256":PLAN,"runtime_sha256":runtime.INTEGRATED_SHA256,
              "bundle_manifest_sha256":sup.digest(bundle/"manifest.json"),
              "support_receipt_sha256":sup.digest(a.support_receipt),
              "runtime_qualification_sha256":sup.digest(a.runtime_qualification/"qualification.json"),
              "capacity_profile":prior["capacity_profile"],"device":v07.DEVICE,
              "runtime_service_emulation":False,"runtime_probe":False,
              "title_execution_authorized":False,"title_execution_verified":False,
              "gameplay_verified":False,"actual_xmem_transfer_verified":False}
    try:
        report["headroom"] = v07.headroom(out,prior["capacity_profile"])
        with tempfile.TemporaryDirectory(prefix="mount-",dir=out) as tmp:
            v07.verify_mount(Path(tmp),new_records,entry,prior["entry_sha256"],
                             {n:hashes[n] for n in overlay.FILES|set(support.SUPPORT)|{runtime.NAME}},hashes)
        for name,digest in hashes.items():
            v07.require_hash(by_name[name],digest)
        verify_optimized(a.optimized_run)
        runtime.select_integrated(a.runtime_qualification,[])
        # Private metadata remains local. This is not a launch authorization.
        sup.atomic_json(out/"private-layout.json",{"layout":new_records,"hashes":hashes,
                        "bundle":str(bundle),"compiler":str(compiler),"entry":entry.name})
        report.update(passed=True,staged_entries=len(new_records),
                      reachable_modules=len(deps["modules"]))
    finally:
        sup.atomic_json(out/"preflight.json",report)
    print(json.dumps(report,indent=2))
    print("V07 INTEGRATED PREFLIGHT PASS application_execution=0")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("accepted-run","optimized-run","preparation","support-receipt",
                "support-root","runtime-qualification","out"):
        parser.add_argument("--"+key, type=Path, required=True)
    parser.add_argument("--revision", required=True)
    prepare(parser.parse_args())

if __name__ == "__main__":
    main()
