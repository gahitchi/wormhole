#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare a sealed, private native provider overlay; never launch a title.

The existing reference launcher, title files and Wine prefix are untouched.
A verified synthetic bundle is the build provenance, not title readiness.
Only the two known provider DLLs are staged under production import names.
"""
import argparse
import hashlib
import json
import mmap
import pathlib
import tempfile

import mvp_runtime as mvp
import typed_candidate
from audit_mvp_imports import imports
from check_mvp_exports import verify as native_exports, exports
from reconcile_mvp_dependencies import ACCEPTED_XMEM, XMEM

FORMAT = "wormhole-production-provider-overlay-v1"
FILES = {"d3d12_xs.dll", "xmem.dll"}
D3D12 = {"D3D12ConfigureVirtualMemoryX", "D3D12SerializeVersionedRootSignature",
         "D3D12XboxCreateDevice"}
EXTENSIONS = {"TuxBoxAcquirePhysicalAccess":37,"TuxBoxAcquirePhysicalBacking":38,
              "TuxBoxAcquirePhysicalBackingRuns":39,"TuxBoxNotePhysicalWrite":43,
              "TuxBoxReleasePhysicalBacking":46,"TuxBoxScanPhysicalWrites":47,
              "TuxBoxSetBackingInvalidationCallback":48,"TuxBoxValidatePinnedPageMappings":50,
              "TuxBoxWatchHeldPages":51}

def xmem_exports(path):
    mvp.require(path.is_file() and not path.is_symlink() and
                0 < path.stat().st_size <= 64*1024*1024,"invalid XMem input")
    data = path.read_bytes()
    mvp.require(hashlib.sha256(data).hexdigest()==ACCEPTED_XMEM,
                "XMem is not the previously accepted binary")
    result = exports(data, reference=True)
    mvp.require(XMEM <= result.keys() and all(result.get(k)==v for k,v in EXTENSIONS.items()),
                "XMem required export contract mismatch")
    return result

def audit_modules(modules, native, memory):
    found = { "d3d12_xs.dll":set(), "xmem.dll":set() }
    records = []
    mvp.require(1 <= len(modules) <= 256,"explicit module inventory required")
    for module in modules:
        mvp.require(module.is_file() and not module.is_symlink(),"invalid module input")
        with module.open("rb") as f, mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ) as data:
            entries = imports(data)
        for r in entries:
            dll = r["dll"]
            mvp.require(dll in found,"unqualified provider dependency: "+dll)
            symbols = native if dll=="d3d12_xs.dll" else memory
            if "ordinal" in r:
                mvp.require(r["ordinal"] in symbols.values(),"missing provider ordinal")
                found[dll].update(k for k,v in symbols.items() if v==r["ordinal"])
            else:
                mvp.require(r["name"] in symbols,"missing provider export: "+r["name"])
                found[dll].add(r["name"])
        # Do not publish title bytes, absolute paths or unrelated import names.
        records.append({"module":module.name,"provider_imports":entries})
    mvp.require(D3D12 <= found["d3d12_xs.dll"] and XMEM <= found["xmem.dll"],
                "inventory does not include the reviewed main executable imports")
    return records

def bundle_source(bundle, revision, software, typed_run=None):
    if typed_run is None:
        manifest = mvp.verify_bundle(bundle, revision, software)
        return bundle/"d3d12_xs_native.dll", manifest["files"]["d3d12_xs_native.dll"], {
            "bundle_manifest_sha256":mvp.sha(bundle/"manifest.json")}
    mvp.require(software is True,"typed CI bundle has software-only provenance")
    manifest = typed_candidate.verify_bundle(bundle,revision,typed_run)
    return bundle/"d3d12_xs.dll",manifest["files"]["d3d12_xs.dll"],{
        "typed_candidate_checksums_sha256":manifest["checksums_sha256"],
        "typed_candidate_run_id":typed_run}

def verify_overlay(overlay, bundle, revision, software, *, typed_run=None):
    _, provider_hash, provenance = bundle_source(bundle,revision,software,typed_run)
    mvp.require(overlay.is_dir() and not overlay.is_symlink(),"invalid overlay")
    entries = {p.name:p for p in overlay.iterdir()}
    mvp.require(set(entries)==FILES|{"manifest.json"},"overlay inventory mismatch")
    mvp.require(all(p.is_file() and not p.is_symlink() for p in entries.values()),"invalid overlay file")
    receipt = json.loads(entries["manifest.json"].read_text())
    mvp.require(receipt.get("format")==FORMAT and receipt.get("revision")==revision and
                receipt.get("backend")=="native-vulkan" and receipt.get("software") is software and
                all(receipt.get(k)==v for k,v in provenance.items()) and
                receipt.get("title_execution_authorized") is False and
                receipt.get("title_execution_verified") is False and
                receipt.get("files")=={"d3d12_xs.dll":provider_hash,
                                       "xmem.dll":ACCEPTED_XMEM},"overlay identity mismatch")
    for name in FILES:
        mvp.require(mvp.sha(entries[name])==receipt["files"][name],"overlay hash mismatch: "+name)
    if typed_run is None:
        native_exports(entries["d3d12_xs.dll"])
    else:
        native_exports(entries["d3d12_xs.dll"],bvh_extension=True)
    xmem_exports(entries["xmem.dll"])
    return receipt

def prepare(bundle, revision, software, xmem, modules, out, *, typed_run=None):
    provider, provider_hash, provenance = bundle_source(bundle,revision,software,typed_run)
    native = native_exports(provider) if typed_run is None else native_exports(provider,bvh_extension=True)
    memory = xmem_exports(xmem)
    records = audit_modules(modules,native,memory)
    mvp.require(not out.exists() and out!=bundle and bundle not in out.parents and
                out not in bundle.parents,"output must be a new independent directory")
    out.parent.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".production-overlay-",dir=out.parent) as tmp:
        stage = pathlib.Path(tmp)/"overlay"
        stage.mkdir(mode=0o700)
        mvp.copy_file(provider,stage/"d3d12_xs.dll")
        mvp.copy_file(xmem,stage/"xmem.dll")
        receipt = {"format":FORMAT,"revision":revision,"backend":"native-vulkan",
                   "software":software,**provenance,
                   "files":{"d3d12_xs.dll":provider_hash,
                            "xmem.dll":ACCEPTED_XMEM},
                   "static_imports":records,"dynamic_lookup_verified":False,
                   "com_slots_verified":False,"title_execution_authorized":False,
                   "title_execution_verified":False}
        (stage/"manifest.json").write_text(json.dumps(receipt,indent=2)+"\n")
        verify_overlay(stage,bundle,revision,software,typed_run=typed_run)
        mvp.require(not out.exists(),"output appeared during staging")
        stage.rename(out)
    print("MVP PRODUCTION OVERLAY PASS providers=2 title_execution=0")
    return receipt

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--bundle",type=pathlib.Path,required=True)
    p.add_argument("--revision",required=True)
    p.add_argument("--software",action="store_true")
    p.add_argument("--xmem",type=pathlib.Path,required=True)
    p.add_argument("--module",type=pathlib.Path,action="append",required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--typed-ci-run",help="Use exact typed candidate artifact from this CI run; requires --software")
    a=p.parse_args()
    mvp.check_revision(a.revision)
    prepare(a.bundle.absolute(),a.revision,a.software,a.xmem,a.module,a.out.absolute(),typed_run=a.typed_ci_run)

if __name__=="__main__":
    main()
