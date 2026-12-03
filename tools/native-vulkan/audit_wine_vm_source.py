#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Read-only inventory of the pinned public Wine VM implementation.

An inventory is a review aid, not a coverage proof or a runtime patch.
The installed distribution binary is not identified by the upstream tag.
"""
import argparse
import hashlib
import json
import pathlib
import re
import subprocess

WINE_REV="6a4bd25bb98dd0a840bef4a5ee8e8f4e07f3a987"
VM="dlls/ntdll/unix/virtual.c"
SPEC="dlls/ntdll/ntdll.spec"
FUNCTIONS=(
    "virtual_release_address_space","unregister_view","delete_view","register_view",
    "create_view","set_vprot","set_protection","map_view","decommit_pages",
    "remove_pages_from_view","free_pages","free_pages_preserve_placeholder",
    "coalesce_placeholders","virtual_handle_fault","virtual_set_force_exec",
    "allocate_virtual_memory","NtAllocateVirtualMemory","NtAllocateVirtualMemoryEx",
    "NtFreeVirtualMemory","NtProtectVirtualMemory","NtMapViewOfSection",
    "NtMapViewOfSectionEx","unmap_view_of_section","NtUnmapViewOfSection",
    "NtUnmapViewOfSectionEx","NtSetInformationVirtualMemory",
)
MUTATORS=("delete_view","unregister_view","free_view","set_vprot","set_protection",
          "reset_page_vprot","set_page_vprot","free_pages","decommit_pages",
          "remove_pages_from_view","anon_mmap_fixed","unmap_area","mprotect_range",
          "madvise","map_view","coalesce_placeholders")
SYSCALLS=tuple(n for n in FUNCTIONS if n.startswith("Nt"))

def git(root,*args):
    return subprocess.check_output(["git","-C",str(root),*args],timeout=30)

def inventory(vm,spec):
    # This is deliberately a textual review inventory, not a C parser.
    # The pinned revision and exact definition anchors prevent applying it
    # to an arbitrary source version. Callsite candidates may include comments.
    lines=vm.splitlines()
    definitions={}
    for name in FUNCTIONS:
        pattern=re.compile(r"^(?:static )?(?:NTSTATUS|unsigned int|void|BOOL|int|SIZE_T|size_t|BYTE|DWORD)\s+(?:WINAPI\s+)?"+re.escape(name)+r"\s*\(")
        hits=[i for i,line in enumerate(lines,1) if pattern.match(line)]
        if len(hits)!=1:
            raise ValueError("unexpected definition inventory: "+name)
        definitions[name]=hits[0]
    callsites={}
    for name in MUTATORS:
        pattern=re.compile(r"\b"+re.escape(name)+r"\s*\(")
        hits=[i for i,line in enumerate(lines,1) if pattern.search(line)]
        if not hits:
            raise ValueError("missing mutation candidate: "+name)
        callsites[name]=hits
    lock_enter=[i for i,line in enumerate(lines,1) if "server_enter_uninterrupted_section( &virtual_mutex" in line]
    lock_leave=[i for i,line in enumerate(lines,1) if "server_leave_uninterrupted_section( &virtual_mutex" in line]
    if not lock_enter or not lock_leave:
        raise ValueError("missing VM lock anchors")
    exports={}
    for name in SYSCALLS:
        hits=[i for i,line in enumerate(spec.splitlines(),1) if re.search(r"\s"+re.escape(name)+r"\(",line) and "-syscall" in line]
        if len(hits)!=1:
            raise ValueError("unexpected syscall export: "+name)
        exports[name]=hits[0]
    return {"scope":"public_wine_source_textual_review_inventory",
            "source_revision":WINE_REV,"definitions":definitions,
            "mutation_candidates":callsites,"lock_enter_candidates":lock_enter,
            "lock_leave_candidates":lock_leave,"native_syscall_exports":exports,
            "installed_arch_package_source_verified":False,
            "mutation_coverage_verified":False,"production_authorized":False}

def audit(root):
    if git(root,"rev-parse","HEAD").decode().strip()!=WINE_REV:
        raise ValueError("unexpected Wine source revision")
    # Use immutable committed bytes, not a possibly edited working tree.
    vm=git(root,"show",WINE_REV+":"+VM)
    spec=git(root,"show",WINE_REV+":"+SPEC)
    result=inventory(vm.decode("utf-8"),spec.decode("utf-8"))
    result["source_sha256"]={VM:hashlib.sha256(vm).hexdigest(),
                             SPEC:hashlib.sha256(spec).hexdigest()}
    return result

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--wine",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    a=p.parse_args()
    result=audit(a.wine)
    with a.out.open("x",encoding="utf-8") as f:
        json.dump(result,f,indent=2);f.write("\n")
    print("V07 WINE VM SOURCE INVENTORY PASS definitions={} syscall_exports={} production_authorized=0".format(len(result["definitions"]),len(result["native_syscall_exports"])))

if __name__=="__main__":
    main()
