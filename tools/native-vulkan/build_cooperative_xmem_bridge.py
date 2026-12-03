#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Build a cooperative XMem bridge in a fresh private directory.

No title or production staging. The original DLL remains byte-identical.
The four additional routing/control exports are distinct from the original
53 and the three allocator lease extensions. Activation is caller-owned.
"""
import argparse
import hashlib
import json
import pathlib
import shutil
import subprocess
from check_mvp_exports import exports
from plan_xmem_bridge import plan, EXTENSIONS
from production_overlay import xmem_exports
from reconcile_mvp_dependencies import ACCEPTED_XMEM

ROOT=pathlib.Path(__file__).resolve().parents[2]
CONTROL={
    "WormholeEnableCooperativeVirtualMemoryV1":4099,
    "WormholeVirtualFreeV1":4100,
    "WormholeVirtualProtectV1":4101,
    "WormholeVirtualAllocV1":4102,
}

def render(mapping):
    p=plan(mapping)
    if mapping.keys() & CONTROL.keys() or set(mapping.values()) & set(CONTROL.values()):
        raise ValueError("control export collision")
    rows=p["entries"]+[
        {"name":n,"ordinal":o,"kind":"cooperative_control","target":n}
        for n,o in CONTROL.items()
    ]
    defs=["LIBRARY xmem","EXPORTS"]
    for row in rows:
        n,o,t=row["name"],row["ordinal"],row["target"]
        defs.append("    {}{} @{}".format(n,"="+t if t!=n else "",o))
    header=["/* Generated local export probe inventory. */",
            "static const struct { const char *name; unsigned ordinal; } original_exports[]={"]
    for n,o in sorted(mapping.items(),key=lambda x:x[1]):
        header.append('    {"%s",%d},'%(n,o))
    header.append("};")
    return "\n".join(defs)+"\n","\n".join(header)+"\n",{**mapping,**EXTENSIONS,**CONTROL}

def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()

def compile_bridge(out, mapping, compiler):
    defs,header,expected=render(mapping)
    (out/"bridge.def").write_text(defs)
    (out/"bridge-original-exports.h").write_text(header)
    subprocess.run([compiler,"-std=c11","-O2","-Wall","-Wextra","-Werror","-shared",
                    str(ROOT/"guest/xmem-cooperative-bridge.c"),str(out/"bridge.def"),
                    "-o",str(out/"xmem.dll")],check=True)
    data=(out/"xmem.dll").read_bytes()
    if exports(data,reference=True)!=expected:
        raise ValueError("complete bridge export map mismatch")
    subprocess.run([compiler,"-std=c11","-O2","-Wall","-Wextra","-Werror",
                    "-I",str(out),str(ROOT/"crates/wormhole-vulkan/fixtures/xmem-cooperative-bridge-probe.c"),
                    "-o",str(out/"bridge-probe.exe")],check=True)
    return expected

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--xmem",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--cc",default="x86_64-w64-mingw32-gcc")
    a=p.parse_args()
    mapping=xmem_exports(a.xmem)
    a.out.mkdir(mode=0o700,parents=True,exist_ok=False)
    out=a.out.resolve()
    shutil.copyfile(a.xmem,out/"wh_actual_xmem.dll")
    if digest(out/"wh_actual_xmem.dll")!=ACCEPTED_XMEM:
        raise ValueError("copied original changed")
    expected=compile_bridge(out,mapping,a.cc)
    files=("xmem.dll","wh_actual_xmem.dll","bridge.def","bridge-original-exports.h","bridge-probe.exe")
    receipt={"scope":"cooperative_bridge_build_only","original_exports":len(mapping),
             "lease_exports":len(EXTENSIONS),"control_exports":len(CONTROL),
             "export_map":expected,"production_authorized":False,
             "mutation_coverage_verified":False,"runtime_verified":False,
             "sha256":{n:digest(out/n) for n in files}}
    (out/"build-receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("V07 COOPERATIVE XMEM BUILD PASS original={} total={} production_authorized=0".format(len(mapping),len(expected)))

if __name__=="__main__":
    main()
