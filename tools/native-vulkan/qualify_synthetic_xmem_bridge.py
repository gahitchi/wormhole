#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Generate and run a synthetic full-layout XMem bridge control.
No accepted binary, title, private source, or real GPU is needed.
All dummy exports are synthetic and must never be used with a title.
"""
import argparse
import pathlib
import subprocess
from build_cooperative_xmem_bridge import ROOT,compile_bridge
from check_mvp_exports import exports

# Named/ordinal layout from the accepted local export inventory, not its code.
NAMES="""XMemAlloc XMemAllocDefault XMemAllocatePhysicalPages
XMemCreateWin32Heap XMemDumpMemoryStats XMemFree XMemFreeDefault
XMemFreePhysicalPages XMemGetAllocationHysteresis XMemGetAllocationStatistics
XMemGetFreePageStatistics XMemGetPartitionHandleAndId XMemGetPhysicalMemoryLayout
XMemGetTitleHeap XMemGetWin32HeapName XMemGetWin32HeapStatistics
XMemGetWorkingSetStatistics XMemGetWriteWatch XMemHistoryData XMemIsToolsMemAvailable
XMemMakeTag XMemMapPhysicalPages XMemMapPhysicalPagesScatter XMemPreallocateFreeSpace
XMemRegisterGraphicsMemoryConfiguration XMemResetWriteWatch XMemResumeWriteWatch
XMemSetAllocationHooks XMemSetAllocationHysteresis XMemSetOption XMemSetWin32HeapName
XMemSetWin32HeapTrackingHooks XMemSetWinHttpHooks XMemTransferMemory XMemVirtualAlloc
XMemVirtualQuery TuxBoxAcquirePhysicalAccess TuxBoxAcquirePhysicalBacking
TuxBoxAcquirePhysicalBackingRuns TuxBoxClassifyPhysicalRange TuxBoxCopyPageMappings
TuxBoxIsPhysicalBacked TuxBoxNotePhysicalWrite TuxBoxPhysicalPageBytes
TuxBoxRearmPhysicalWatch TuxBoxReleasePhysicalBacking TuxBoxScanPhysicalWrites
TuxBoxSetBackingInvalidationCallback TuxBoxUnwatchPhysicalRange
TuxBoxValidatePinnedPageMappings TuxBoxWatchHeldPages TuxBoxWatchPhysicalRange
TuxBoxWritePhysicalPages""".split()
MAPPING={name:i for i,name in enumerate(NAMES,1)}

def run(args,**kw):
    subprocess.run([str(x) for x in args],check=True,timeout=120,**kw)

def build(out,cc,mode,dll_name):
    if len(MAPPING)!=53 or MAPPING.get("XMemVirtualAlloc")!=35:
        raise ValueError("synthetic export layout changed")
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    out=out.resolve()
    # Deliberately give the synthetic original either the same internal
    # DLL name as the bridge or its renamed filesystem name.
    defs=["LIBRARY "+dll_name,"EXPORTS"]
    lines=["#include <windows.h>","#include <stdint.h>"]
    http_name="XMemSetWinHttpHooks"
    http_target="tuxbox_xhttp.XbSetWinHttpHooks"
    for name,ordinal in MAPPING.items():
        if name==http_name:
            defs.append("    {}={} @{}".format(name,http_target,ordinal))
            continue
        defs.append("    {} @{}".format(name,ordinal))
        if name=="XMemVirtualAlloc":
            continue
        lines.append("uint64_t WINAPI {}(uint64_t a,uint64_t b,uint64_t c,uint64_t d,uint64_t e,uint64_t f)"
                     "{{return UINT64_C({})+a+3*b+5*c+7*d+11*e+13*f;}}".format(name,ordinal))
    (out/"original.def").write_text("\n".join(defs)+"\n")
    (out/"synthetic.c").write_text("\n".join(lines)+"\n")
    # Independent allocation fixture supplies only the reviewed allocator.
    # Its unrelated helper is not exported by the explicit .def file.
    run([cc,"-std=c11","-O2","-Wall","-Wextra","-Werror","-shared",out/"synthetic.c",
         ROOT/"crates/wormhole-vulkan/fixtures/xmem-cooperative-fake.c",
         out/"original.def","-o",out/"wh_actual_xmem.dll"])
    forwarded={}
    if exports((out/"wh_actual_xmem.dll").read_bytes(),reference=True,forwarders=forwarded)!=MAPPING or forwarded!={http_name:http_target}:
        raise ValueError("synthetic original export or nested forwarder mismatch")
    # Model the actual nested forwarder with a known synthetic six-argument
    # implementation, not a reconstruction of the original HTTP function.
    (out/"http.c").write_text("#include <windows.h>\n#include <stdint.h>\n"
        "uint64_t WINAPI XbSetWinHttpHooks(uint64_t a,uint64_t b,uint64_t c,uint64_t d,uint64_t e,uint64_t f)"
        "{return UINT64_C(33)+a+3*b+5*c+7*d+11*e+13*f;}\n")
    (out/"http.def").write_text("LIBRARY tuxbox_xhttp\nEXPORTS\n XbSetWinHttpHooks @1\n")
    run([cc,"-std=c11","-O2","-Wall","-Wextra","-Werror","-shared",out/"http.c",
         out/"http.def","-o",out/"tuxbox_xhttp.dll"])
    if exports((out/"tuxbox_xhttp.dll").read_bytes(),reference=True)!={"XbSetWinHttpHooks":1}:
        raise ValueError("synthetic HTTP export mismatch")
    compile_bridge(out,MAPPING,cc,mode=mode)
    run([cc,"-std=c11","-O2","-Wall","-Wextra","-Werror","-I",out,
         ROOT/"crates/wormhole-vulkan/fixtures/xmem-synthetic-forwarding-call.c",
         "-o",out/"synthetic-call.exe"])

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--mode",choices=("forwarder","import-thunks"),required=True)
    p.add_argument("--internal-name",choices=("xmem","wh_actual_xmem"),default="xmem")
    p.add_argument("--cc",default="x86_64-w64-mingw32-gcc")
    a=p.parse_args()
    build(a.out,a.cc,a.mode,a.internal_name)
    print("V07 FULL SYNTHETIC XMEM BUILD PASS original=53 mode="+a.mode)

if __name__=="__main__":
    main()
