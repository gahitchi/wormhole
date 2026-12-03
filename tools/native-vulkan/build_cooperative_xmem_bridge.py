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
from audit_mvp_imports import imports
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

def render_import_thunks(mapping):
    """Normal AMD64 PE imports and register-preserving tail jumps.

    The original allocator wrapper and lease controls are unchanged. Import
    the other symbols by their preserved ordinals, not guessed signatures.
    No runtime code patching or executable-memory allocation is needed.
    """
    defs,header,expected=render(mapping)
    import_defs=["LIBRARY wh_actual_xmem.dll","EXPORTS"]
    asm=[".text"]
    for name,ordinal in sorted(mapping.items(),key=lambda x:x[1]):
        if name=="XMemVirtualAlloc":
            continue
        stub="wh_bridge_{}".format(ordinal)
        old="    {}=wh_actual_xmem.{} @{}".format(name,name,ordinal)
        if defs.splitlines().count(old)!=1:
            raise ValueError("unexpected forwarder definition")
        defs=defs.replace(old,"    {}={} @{}".format(name,stub,ordinal))
        import_defs.append("    {} @{} NONAME".format(name,ordinal))
        asm.extend([".p2align 4",".globl "+stub,stub+":","    jmp *__imp_{}(%rip)".format(name)])
    return defs,header,expected,"\n".join(import_defs)+"\n","\n".join(asm)+"\n"

def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()

def compile_bridge(out, mapping, compiler, *, mode="forwarder", dlltool="x86_64-w64-mingw32-dlltool", runtime_vm=False):
    defs,header,expected=render(mapping)
    extra=[]
    probe_flags=[]
    forwarded={n:o for n,o in mapping.items() if n!="XMemVirtualAlloc"}
    if mode=="import-thunks":
        defs,header,expected,idefs,asm=render_import_thunks(mapping)
        (out/"bridge-import.def").write_text(idefs)
        (out/"bridge-thunks.S").write_text(asm)
        subprocess.run([dlltool,"-d",str(out/"bridge-import.def"),"-D","wh_actual_xmem.dll",
                        "-l",str(out/"bridge-import.a")],check=True)
        extra=[str(out/"bridge-thunks.S"),str(out/"bridge-import.a")]
        probe_flags=["-DWH_IMPORT_THUNKS=1"]
    elif mode!="forwarder":
        raise ValueError("unknown bridge mode")
    (out/"bridge.def").write_text(defs)
    (out/"bridge-original-exports.h").write_text(header)
    source="guest/xmem-wine-vm-bridge.c" if runtime_vm else "guest/xmem-cooperative-bridge.c"
    subprocess.run([compiler,"-std=c11","-O2","-Wall","-Wextra","-Werror","-shared",
                    str(ROOT/source),str(out/"bridge.def"),
                    *extra,"-o",str(out/"xmem.dll")],check=True)
    data=(out/"xmem.dll").read_bytes()
    targets={}
    if exports(data,reference=True,forwarders=targets)!=expected:
        raise ValueError("complete bridge export map mismatch")
    if mode=="forwarder":
        if targets!={n:"wh_actual_xmem."+n for n in forwarded}:
            raise ValueError("forwarding destination mismatch: "+repr(targets))
    else:
        if targets:
            raise ValueError("unexpected PE forwarder in import-thunk bridge")
        records=imports(data,targets={"wh_actual_xmem.dll"})
        ordinals=[r.get("ordinal") for r in records]
        if len(ordinals)!=len(forwarded) or set(ordinals)!=set(forwarded.values()) or any(r["delay"] for r in records):
            raise ValueError("original import ordinal inventory mismatch")
    subprocess.run([compiler,"-std=c11","-O2","-Wall","-Wextra","-Werror",*probe_flags,
                    "-I",str(out),str(ROOT/"crates/wormhole-vulkan/fixtures/xmem-cooperative-bridge-probe.c"),
                    "-o",str(out/"bridge-probe.exe")],check=True)
    return expected

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--xmem",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--cc",default="x86_64-w64-mingw32-gcc")
    p.add_argument("--dlltool",default="x86_64-w64-mingw32-dlltool")
    p.add_argument("--mode",choices=("forwarder","import-thunks"),default="forwarder")
    p.add_argument("--runtime-vm",action="store_true",help="Separate custom Wine lease candidate; never enable on stock Wine")
    a=p.parse_args()
    mapping=xmem_exports(a.xmem)
    a.out.mkdir(mode=0o700,parents=True,exist_ok=False)
    out=a.out.resolve()
    shutil.copyfile(a.xmem,out/"wh_actual_xmem.dll")
    if digest(out/"wh_actual_xmem.dll")!=ACCEPTED_XMEM:
        raise ValueError("copied original changed")
    expected=compile_bridge(out,mapping,a.cc,mode=a.mode,dlltool=a.dlltool,runtime_vm=a.runtime_vm)
    files=("xmem.dll","wh_actual_xmem.dll","bridge.def","bridge-original-exports.h","bridge-probe.exe")
    if a.mode=="import-thunks":
        files+=("bridge-import.def","bridge-import.a","bridge-thunks.S")
    receipt={"scope":"cooperative_bridge_build_only","mode":a.mode,"runtime_vm":a.runtime_vm,"original_exports":len(mapping),
             "lease_exports":len(EXTENSIONS),"control_exports":len(CONTROL),
             "export_map":expected,"production_authorized":False,
             "mutation_coverage_verified":False,"runtime_verified":False,
             "sha256":{n:digest(out/n) for n in files}}
    (out/"build-receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("V07 COOPERATIVE XMEM BUILD PASS original={} total={} production_authorized=0".format(len(mapping),len(expected)))

if __name__=="__main__":
    main()
