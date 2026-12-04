#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Validate the exact core hardware runner's local receipts, not pasted logs."""
import hashlib
import json
from pathlib import Path
import re
import subprocess

REVISION = "b3223a03dbbe57da17342a3ff08c61e86aca9720"
DEVICE = "10de:28e1"
CI = "47383395936"
CASES = {
    "unit": r"test result: ok\. 136 passed; 0 failed;",
    "retirement": r"^CORE DEFERRED_BUFFER_RETIRE PASS bytes=64 stale_rejected=1 accounting=1$",
    "sessions": r"^CORE INDEPENDENT_SESSIONS PASS sessions=2 stale_rejected=1$",
    "hazards": r"^CORE RANGE_HAZARDS PASS independent=3 dependent=2 bytes=128$",
    "physical": r"^CORE PHYSICAL_ACCESS PASS placed=2 addressable=1 independent=1 bytes=128$",
    "retirement-order": r"^CORE RESOURCE_RETIRE_ORDER PASS tickets=2 immediate=1 bytes=128$",
    "images": r"^CORE ASYNC_IMAGES PASS submissions=2 copies=3 bytes=256 independent=256 invalid=1$",
    "descriptor-compute": r"^CORE DESCRIPTOR_ASYNC PASS dispatches=1 pixels=32 independent_bytes=128$",
    "reclaim": r"^CORE ASYNC_RECLAIM PASS image_retirement=1 pressure_reclaim=1 independent_allocation=1 bytes=512$",
    "managed": r"^CORE MANAGED_RESIDENCY PASS evictions=2 restores=2 pending_protected=1 bytes=65536$",
    "queue-probe": r"^CORE COPY_LANE enabled=1 physical_queues=2$",
    "copy-join": r"^CORE COPY_JOIN PASS split_batches=2 dependent_fallback=1 verified_bytes=1310720$",
    "microtile": r"^V07 MICROTILE_TRANSFER_CONTROL PASS width=1280 height=720 bytes=3686400$",
    "packed-hdr": r"^V07 PACKED_HDR_MICROTILE_TRANSFER PASS width=1280 height=720 bytes=3686400$",
    "packed-5551": r"^V07 PACKED_5551_CONTROL PASS width=2560 height=1440 pixels=7372800 encoding=134$",
    "mip-plane": r"^G03 MIP_PLANE_CONTROL PASS cases=19 subresources=228 pixels=[0-9]+$",
    "projected-mip": r"^G05 PROJECTED_MIP_CONTROL PASS cases=3 subresources=30 pixels=[0-9]+$",
    "raster": r"^V07 GENERAL_RASTER MATRIX PASS coordinates=3 families_per_coordinate=2 draws=21 pixels=1344 negatives=2$",
}
EXPECTED_RASTER = dict(draws=21,pixels=1344,negatives=2,validation_errors=0,
    shared_srv_draws=3,access_negatives=2,mixed_draws=3,mixed_pixels=192,
    mixed_missing_rejections=3,additional_control_draws=21,additional_control_pixels=1344,
    wire_draws=3,wire_pixels=192,wire_negatives=18,ordered_draws=3,
    ordered_pixels=192,ordered_split_rejections=3,jit_draws=6,jit_pixels=384,
    jit_negatives=1,jit_translation_verified=False,descriptor_free_draws=1,
    descriptor_free_pixels=64,descriptor_free_negatives=2)
def require(ok, message):
    if not ok:
        raise RuntimeError(message)

def digest(path):
    require(path.is_file() and not path.is_symlink() and path.resolve()==path,
            "non-regular or redirected receipt: "+str(path))
    with path.open("rb") as stream:
        return hashlib.file_digest(stream,"sha256").hexdigest()

def validate_results(text):
    rows=text.splitlines()
    require(rows and rows[0]=="test\tstatus\texit","invalid hardware results header")
    require(rows[1:]==[name+"\tPASS\t0" for name in CASES],"incomplete or failed hardware matrix")

def validate_case_marker(name,data,full):
    require(re.search(CASES[name],data,re.M),"missing control marker: "+name)
    require(full.splitlines().count("HARDWARE_CASE name="+name+" status=PASS exit=0")==1,
            "missing overall case marker: "+name)
    # The runner's post-raster JSON/adapter check writes to the overall
    # qualification stream after the raster.log tee has closed.
    if name=="raster":
        require(full.splitlines().count("CORE RASTER_RECEIPT PASS")==1,
                "missing overall raster receipt marker")

def validate_gpu_log(text, label):
    require("Vulkan validation ERROR" not in text,"validation error: "+label)
    ids=re.findall(r"selected_identity vendor=([0-9a-f]{4}) device=([0-9a-f]{4}) type=(\S+)",text)
    require(ids and all((v,d,t)==("10de","28e1","DISCRETE_GPU") for v,d,t in ids),
            "wrong or missing physical adapter: "+label)

def validate_raster(r):
    require(r.get("scope")=="synthetic_vulkan_raster_matrix" and
            all(r.get(k)==v for k,v in EXPECTED_RASTER.items()),"incomplete raster receipt")
    require([(c["space"],c["register"]) for c in r["coordinates"]]==[(3,0),(1,7),(0,19)] and
            all(c["draws"]==7 and c["pixels"]==448 and c["validation_errors"]==0 for c in r["coordinates"]),
            "raster coordinate coverage mismatch")

def hardware_inputs(hw,checkout,revision):
    require(revision==REVISION,"core hardware source revision not qualified")
    require(checkout==hw/"source","core runner checkout mismatch")
    # The runner intentionally cloned depth=1. Exact pinned commit and clean
    # tracked tree replace the older ancestry test, not its identity guarantee.
    def git(*args):
        return subprocess.check_output(["git","-C",str(checkout),*args],text=True).strip()
    require(git("rev-parse","HEAD")==REVISION and not git("status","--porcelain","--untracked-files=no"),
            "dirty or incorrect core checkout")
    evidence={}
    def read(path):
        evidence[str(path)]=digest(path)
        return path.read_text(errors="strict")
    require(read(hw/"identity.txt").splitlines()==["REVISION="+REVISION,"DEVICE="+DEVICE,"CI="+CI],
            "hardware identity mismatch")
    summary=read(hw/"summary.txt").splitlines()
    require([x for x in summary if x]==["REVISION="+REVISION,"DEVICE="+DEVICE,
        "PASSED=18","FAILED=0","SKIPPED=0","OUTPUT="+str(hw)],"hardware summary mismatch")
    validate_results(read(hw/"results.tsv"))
    full=read(hw/"qualification.log")
    require(full.splitlines().count("QUALIFICATION_EXIT=0")==1,"hardware run did not complete")
    for name,marker in CASES.items():
        data=read(hw/(name+".log"))
        validate_case_marker(name,data,full)
        require("Vulkan validation ERROR" not in data,"validation failure: "+name)
        if name!="unit":
            validate_gpu_log(data,name)
    for name,marker in (("microtile","V07 MICROTILE_TRANSFER_CONTROL PASS width=9 height=9 bytes=1024"),
        ("packed-hdr","V07 PACKED_HDR_TRANSFER_CONTROL PASS format=67 encoding=132 pixels=6"),
        ("packed-5551","V07 PACKED_5551_PLACEMENT PASS overlap_rejected=1 reuse=1 stale_view_rejected=1")):
        require(marker in (hw/(name+".log")).read_text().splitlines(),"missing secondary marker: "+name)
    root=hw/"render"
    validate_raster(json.loads(read(root/"receipt.json")))
    names={f"s{s}-t{t}/{name}" for s,t in ((3,0),(1,7),(0,19))
        for name in ("render.log","mixed-render.log","wire-render.log","jit-render.log")}
    names.update({"s3-t0/jit-wrong-identity-render.log","descriptor-free/render.log",
        "descriptor-free/cold-cache-render.log","descriptor-free/warm-cache-render.log"})
    require({str(p.relative_to(root)) for p in root.rglob("*render.log")}==names,"incomplete raster log inventory")
    for name in sorted(names):
        validate_gpu_log(read(root/name),name)
    require("CORE PIPELINE_CACHE_MISS" in (root/"descriptor-free/cold-cache-render.log").read_text()
        and "CORE PIPELINE_CACHE_HIT bytes=" in (root/"descriptor-free/warm-cache-render.log").read_text(),
        "missing cold/warm cache receipts")
    binaries=[hw/"target/release/native-host",hw/"target/release/wormhole-vulkan"]
    expected={str(p) for p in binaries}
    hashes={}
    for line in read(hw/"binaries.sha256").splitlines():
        m=re.fullmatch(r"([0-9a-f]{64}) [ *](.+)",line)
        require(m and m[2] in expected and m[2] not in hashes,"unexpected binary manifest entry")
        hashes[m[2]]=m[1]
    require(set(hashes)==expected,"incomplete binary hashes")
    for name,sha in hashes.items():
        require(digest(Path(name))==sha,"binary identity mismatch: "+name)
        evidence[name]=sha
    return binaries[0],evidence
