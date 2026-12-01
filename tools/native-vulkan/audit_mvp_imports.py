#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Read-only private title import inventory for the native Xbox ABI.
Reads PE metadata only; never executes, modifies or uploads inputs.
Static imports are a lower bound: runtime GetProcAddress and COM slots
require separate evidence. Report only relevant DLL symbols.
"""
import argparse
import json
import mmap
import pathlib
import struct
from check_mvp_exports import verify

TARGETS = {"d3d12_xs.dll", "d3d12_xs_native.dll", "xmem.dll", "xhttp.dll", "tuxbox_xhttp.dll"}
MAX_SYMBOLS = 65536

def imports(data, *, targets=TARGETS):
    def unpack(fmt, offset):
        size = struct.calcsize(fmt)
        if offset < 0 or offset + size > len(data):
            raise ValueError("truncated PE metadata")
        return struct.unpack_from(fmt, data, offset)
    if data[:2] != b"MZ":
        raise ValueError("missing DOS header")
    pe, = unpack("<I", 60)
    if data[pe:pe+4] != b"PE\0\0":
        raise ValueError("missing PE signature")
    machine, count, _, _, _, opt_size, _ = unpack("<HHIIIHH", pe+4)
    opt = pe+24
    if machine != 0x8664 or not 1 <= count <= 96 or opt_size < 112 or unpack("<H", opt)[0] != 0x20b:
        raise ValueError("expected AMD64 PE32+")
    n_dirs, = unpack("<I", opt+108)
    if n_dirs > (opt_size-112)//8:
        raise ValueError("directory count outside optional header")
    sections = []
    for i in range(count):
        off = opt+opt_size+40*i
        unpack("<40s", off)
        vs, va, rs, raw = unpack("<IIII", off+8)
        if raw+rs > len(data) or va+max(vs, rs) > 2**32:
            raise ValueError("invalid section extent")
        sections.append((va, rs, raw))
    def loc(addr, size):
        if not 0 < addr < 2**32 or size < 1 or addr+size > 2**32:
            raise ValueError("invalid RVA")
        hits = [(raw+addr-va, rs-(addr-va)) for va, rs, raw in sections
                if va <= addr and addr+size <= va+rs]
        if len(hits) != 1:
            raise ValueError("RVA not uniquely file-backed")
        return hits[0]
    def string(addr):
        off, available = loc(addr, 1)
        end = data.find(b"\0", off, off+min(available, 4096))
        if end < 0:
            raise ValueError("unterminated name")
        try:
            name = data[off:end].decode("ascii")
        except UnicodeDecodeError as e:
            raise ValueError("non-ASCII import name") from e
        if not name or any(ord(c)<32 or ord(c)>126 for c in name):
            raise ValueError("invalid import name")
        return name
    total = 0
    records = []
    for index, width, delay in ((1,20,False),(13,32,True)):
        if index >= n_dirs:
            continue
        address, size = unpack("<II", opt+112+8*index)
        if not address and not size:
            continue
        if not address or size < width or size > 4*1024*1024:
            raise ValueError("invalid import directory extent")
        off, _ = loc(address, size)
        ended = False
        for pos in range(off, off+size-width+1, width):
            desc = unpack("<" + "I"*(width//4), pos)
            if not any(desc):
                ended = True
                break
            if delay:
                attr, name_rva, _, _, table, _, _, _ = desc
                if attr != 1:
                    raise ValueError("unsupported non-RVA delay import descriptor")
            else:
                lookup, _, _, name_rva, iat = desc
                table = lookup or iat
            dll = string(name_rva).lower()
            table_off, remaining = loc(table, 8)
            thunk_ended = False
            for i in range(min(remaining//8, MAX_SYMBOLS+1)):
                value, = unpack("<Q", table_off+i*8)
                if value == 0:
                    thunk_ended = True
                    break
                total += 1
                if total > MAX_SYMBOLS:
                    raise ValueError("import symbol budget")
                if value & (1<<63):
                    if value & ~((1<<63)|0xffff) or not value & 0xffff:
                        raise ValueError("invalid ordinal thunk")
                    symbol = {"ordinal": value & 0xffff}
                else:
                    if value >= 2**32-2:
                        raise ValueError("invalid import name RVA")
                    loc(value, 3)
                    symbol = {"name": string(value+2)}
                if targets is None or dll in targets:
                    records.append({"dll": dll, "delay": delay, **symbol})
            if not thunk_ended:
                raise ValueError("unterminated import thunk array")
        if not ended:
            raise ValueError("unterminated import descriptor array")
    return records

def inventory(modules, provider):
    native = verify(provider)
    result = []
    for module in modules:
        if not module.is_file():
            raise ValueError("module is not a regular file")
        with module.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as data:
            records = imports(data)
        for record in records:
            if record["dll"] in ("d3d12_xs.dll", "d3d12_xs_native.dll"):
                if "ordinal" in record:
                    present = record["ordinal"] in native.values()
                else:
                    present = record["name"] in native
                record["status"] = "native_export_present" if present else "missing_native_export"
            else:
                record["status"] = "external_provider_unqualified"
        result.append({"module": module.name, "imports": records})
    missing = sum(r["status"]=="missing_native_export" for m in result for r in m["imports"])
    external = sum(r["status"]=="external_provider_unqualified" for m in result for r in m["imports"])
    return {"scope": "static_and_delay_import_metadata_only", "modules": result,
            "missing_native_exports": missing, "external_provider_imports": external,
            "dynamic_lookup_verified": False, "com_slots_verified": False,
            "title_execution_authorized": False, "title_execution_verified": False}

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--provider", type=pathlib.Path, required=True, help="Ordinal-qualified native DLL")
    p.add_argument("--module", type=pathlib.Path, action="append", required=True)
    p.add_argument("--out", type=pathlib.Path, required=True)
    a = p.parse_args()
    if len(a.module)>256:
        raise SystemExit("too many modules")
    report = inventory(a.module, a.provider)
    with a.out.open("x", encoding="utf-8") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    print("MVP ABI INVENTORY modules={} missing_native_exports={} external_provider_imports={}".format(
        len(report["modules"]), report["missing_native_exports"], report["external_provider_imports"]))
    print("Private metadata report written locally; no title execution.")

if __name__ == "__main__":
    main()
