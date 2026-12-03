#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Apply a bounded internal lease candidate to a clean pinned Wine checkout.
Append one private AMD64 PE/Unix call; no syscall numbering changes or system installation.
"""
import argparse
import pathlib
import subprocess
from audit_wine_vm_source import WINE_REV, VM, SPEC

ROOT = pathlib.Path(__file__).resolve().parents[2]
SOURCES = ROOT / "integration/wine/vm-lease"
UNIX = pathlib.Path("dlls/ntdll/unix")

def replace(text, old, new):
    if text.count(old) != 1:
        raise ValueError("unexpected upstream anchor: " + old[:100])
    return text.replace(old, new)

def insert_entry(text, signature, declaration, guard):
    start = text.index(signature)
    end = text.index("\n}", start)
    body = text[start:end]
    body = replace(body, declaration, declaration + "\n" + guard)
    return text[:start] + body + text[end:]

def transform(vm, private):
    vm = replace(vm, '#include "unix_private.h"', '#include "unix_private.h"\n#include "wh_vm_state.h"')
    vm = replace(vm, 'static pthread_mutex_t virtual_mutex;', 'static pthread_mutex_t virtual_mutex;\nstatic struct wh_vm_state wh_vm_state;')
    vm = replace(vm, 'static void unregister_view( struct file_view *view )\n{\n',
        'static void unregister_view( struct file_view *view )\n{\n'
        '    if (wh_vm_revoke(&wh_vm_state, view)) WARN("revoked active private VM leases\\n");\n')
    vm = replace(vm, 'static BOOL set_vprot( struct file_view *view, void *base, size_t size, BYTE vprot )\n{\n',
        'static BOOL set_vprot( struct file_view *view, void *base, size_t size, BYTE vprot )\n{\n'
        '    if (wh_vm_by_identity(&wh_vm_state, view)) return FALSE;\n')
    vm = insert_entry(vm, "static NTSTATUS set_protection(", "    NTSTATUS status;",
        "    if (wh_vm_by_identity(&wh_vm_state, view)) return STATUS_DEVICE_BUSY;")
    vm = insert_entry(vm, "static NTSTATUS map_file_into_view(", "    unsigned int flags = MAP_FIXED;",
        "    if (wh_vm_by_identity(&wh_vm_state, view)) return STATUS_DEVICE_BUSY;")
    vm = insert_entry(vm, "static NTSTATUS decommit_pages(", "    char *host_end, *host_start = (char *)ROUND_SIZE( 0, base, host_page_mask );",
        "    if (wh_vm_by_identity(&wh_vm_state, view)) return STATUS_DEVICE_BUSY;")
    vm = replace(vm, "static NTSTATUS remove_pages_from_view( struct file_view *view, char *base, size_t size )\n{\n",
        "static NTSTATUS remove_pages_from_view( struct file_view *view, char *base, size_t size )\n{\n"
        "    if (wh_vm_by_identity(&wh_vm_state, view)) return STATUS_DEVICE_BUSY;\n")
    vm = insert_entry(vm, "static NTSTATUS free_pages(", "    NTSTATUS status;",
        "    struct wh_vm_view *owned = wh_vm_by_identity(&wh_vm_state, view);\n"
        "    if (owned && (owned->holds || base != view->base || size != view->size)) return STATUS_DEVICE_BUSY;")
    vm = insert_entry(vm, "static NTSTATUS free_pages_preserve_placeholder(", "    NTSTATUS status;",
        "    if (wh_vm_by_identity(&wh_vm_state, view)) return STATUS_DEVICE_BUSY;")
    start = vm.index("static NTSTATUS allocate_virtual_memory(")
    end = vm.index("\n}", start)
    part = vm[start:end]
    part = replace(part, "    if ((type & MEM_RESERVE) || !base)\n",
        "    if (base && wh_vm_overlap(&wh_vm_state, (uintptr_t)base, size)) status = STATUS_DEVICE_BUSY;\n"
        "    else if ((type & MEM_RESERVE) || !base)\n")
    vm = vm[:start] + part + vm[end:]
    vm = replace(vm, "\n\n/***********************************************************************\n *           map_file_into_view",
        '\n\n#include "wh_vm_adapter.h"\n\n/***********************************************************************\n *           map_file_into_view')
    private = replace(private, "extern void virtual_init(void);",
        "extern void virtual_init(void);\n"
        "extern NTSTATUS wine_wh_vm_allocate(void **out);\n"
        "extern NTSTATUS wine_wh_vm_acquire(void *base, ULONGLONG *cookie);\n"
        "extern NTSTATUS wine_wh_vm_release(ULONGLONG cookie);\n"
        "extern NTSTATUS wine_wh_vm_publish(ULONGLONG cookie, ULONG offset, ULONG value);")
    private = replace(private, "extern NTSTATUS wine_wh_vm_publish(ULONGLONG cookie, ULONG offset, ULONG value);",
        "extern NTSTATUS wine_wh_vm_publish(ULONGLONG cookie, ULONG offset, ULONG value);\n"
        "extern NTSTATUS wine_wh_vm_dispatch(void *args);")
    return vm, private

def run(root, *args):
    return subprocess.check_output(["git", "-C", str(root), *args], timeout=30)

def prepare(root):
    root = root.resolve(strict=True)
    if run(root, "rev-parse", "HEAD").decode().strip() != WINE_REV:
        raise ValueError("unexpected Wine source revision")
    if run(root, "status", "--porcelain", "--untracked-files=all"):
        raise ValueError("Wine checkout must be clean")
    p = UNIX / "unix_private.h"
    vm, private = transform(run(root, "show", WINE_REV + ":" + VM).decode(),
                            run(root, "show", WINE_REV + ":" + p.as_posix()).decode())
    def original(name):
        return run(root, "show", WINE_REV + ":" + name).decode()
    unixlib = "dlls/ntdll/unixlib.h"
    loader = "dlls/ntdll/unix/loader.c"
    time = "dlls/ntdll/time.c"
    unix_text = replace(original(unixlib), '#include "wine/unixlib.h"',
        '#include "wine/unixlib.h"\n#include "wh_vm_abi.h"')
    unix_text = replace(unix_text, "    unix_system_time_precise,",
        "    unix_system_time_precise,\n    unix_wh_vm_control,")
    loader_text = original(loader)
    anchor = "    system_time_precise,\n};"
    if loader_text.count(anchor) != 2:
        raise ValueError("unexpected Unix-call tables")
    loader_text = loader_text.replace(anchor,
        "    system_time_precise,\n    wine_wh_vm_dispatch,\n};", 1)
    loader_text = replace(loader_text, "const unixlib_entry_t unix_call_wow64_funcs[] =",
        "static NTSTATUS wow64_wh_vm_control(void *args) { return STATUS_NOT_SUPPORTED; }\n\n"
        "const unixlib_entry_t unix_call_wow64_funcs[] =")
    loader_text = replace(loader_text, anchor,
        "    system_time_precise,\n    wow64_wh_vm_control,\n};")
    spec = original(SPEC)
    # Explicit high ordinal avoids renumbering existing automatically assigned exports.
    if any(line.startswith("4096 ") for line in spec.splitlines()):
        raise ValueError("private export ordinal collision")
    spec = spec.rstrip() + "\n4096 stdcall -arch=x86_64 wine_wh_vm_control_v1(long int64 long long ptr)\n"
    files = {pathlib.Path(VM): vm, p: private,
             UNIX / "wh_vm_state.h": (SOURCES / "wh_vm_state.h").read_text(),
             UNIX / "wh_vm_adapter.h": (SOURCES / "wh_vm_adapter.h").read_text(),
             pathlib.Path("dlls/ntdll/wh_vm_abi.h"): (SOURCES / "wh_vm_abi.h").read_text(),
             pathlib.Path(unixlib): unix_text, pathlib.Path(loader): loader_text,
             pathlib.Path(time): original(time) + "\n" + (SOURCES / "wh_vm_pe.h").read_text(),
             pathlib.Path(SPEC): spec}
    for name in files:
        dest = root / name
        if dest.is_symlink() or (name.name.startswith("wh_") and dest.exists()):
            raise ValueError("unexpected destination: " + str(name))
    for name, content in files.items():
        (root / name).write_text(content, encoding="utf-8")
    if (root / "dlls/ntdll/ntsyscalls.h").read_bytes() != run(root, "show", WINE_REV + ":dlls/ntdll/ntsyscalls.h"):
        raise ValueError("syscall table changed")
    old_syscalls = [line for line in original(SPEC).splitlines() if "-syscall" in line]
    if [line for line in spec.splitlines() if "-syscall" in line] != old_syscalls:
        raise ValueError("existing syscall exports changed")
    print("V07 WINE VM CANDIDATE PREPARED files=9 pe_exports=1 production_authorized=0")

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--wine", type=pathlib.Path, required=True)
    a = p.parse_args()
    prepare(a.wine)

if __name__ == "__main__":
    main()
