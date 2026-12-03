#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Check the exact reviewed native Xbox PE export contract.

Read only the native provider binary. No title inputs or PE execution.
"""
import argparse
import json
import pathlib
import struct

EXPECTED = {"GetFrameBufferPreserveMemorySizeBytes": 2,
            "D3D12ConfigureVirtualMemoryX": 5,
            "D3D12SerializeVersionedRootSignature": 11,
            "D3D12XboxCreateDevice": 13,
            "D3D12XboxGetProcessDebugFlags": 15,
            "D3D12XboxSetProcessDebugFlags": 16}

LEGACY_ABI = "mvp"
RETAIL_ABI = "v07-bvh"
CONTRACTS = {LEGACY_ABI: EXPECTED, RETAIL_ABI: {**EXPECTED, "WhNativeBvhPrebuild": 4096}}

def exports(data, *, reference=False, forwarders=None):
    def fail(msg):
        raise ValueError(msg)
    def unpack(fmt, off):
        size = struct.calcsize(fmt)
        if off < 0 or off + size > len(data):
            fail("truncated PE")
        return struct.unpack_from(fmt, data, off)
    if data[:2] != b"MZ":
        fail("missing DOS header")
    pe, = unpack("<I", 60)
    if data[pe:pe+4] != b"PE\0\0":
        fail("missing PE signature")
    machine, count, _, _, _, opt_size, characteristics = unpack("<HHIIIHH", pe+4)
    if machine != 0x8664 or not characteristics & 0x2000 or not 1 <= count <= 96:
        fail("expected AMD64 PE DLL")
    opt = pe+24
    if opt_size < 120 or unpack("<H", opt)[0] != 0x20b or unpack("<I", opt+108)[0] < 1:
        fail("invalid PE32+ optional header")
    exp_rva, exp_size = unpack("<II", opt+112)
    if not exp_rva or exp_size < 40 or exp_rva + exp_size > 2**32:
        fail("invalid export directory")
    sections = []
    for i in range(count):
        off = opt+opt_size+40*i
        unpack("<40s", off)
        virtual_size, va, raw_size, raw = unpack("<IIII", off+8)
        if raw_size and raw+raw_size > len(data):
            fail("section outside file")
        if va+max(virtual_size, raw_size) > 2**32:
            fail("section RVA overflow")
        sections.append((va, raw_size, raw, max(virtual_size, raw_size)))
    def rva(addr, size):
        if not addr or size < 1 or addr+size > 2**32:
            fail("invalid RVA extent")
        hits = [(raw+addr-va, raw_size-(addr-va)) for va, raw_size, raw, extent in sections
                if va <= addr and addr+size <= va+raw_size and addr+size <= va+extent]
        if len(hits) != 1:
            fail("RVA not uniquely backed by section bytes")
        return hits[0]
    def string(addr):
        off, available = rva(addr, 1)
        end = data.find(b"\0", off, off+min(available, 4096))
        if end < 0:
            fail("unterminated export name")
        try:
            return data[off:end].decode("ascii")
        except UnicodeDecodeError:
            fail("non-ASCII export name")
    off, _ = rva(exp_rva, 40)
    _, _, _, _, _, base, nf, nn, funcs, names, ords = unpack("<IIHHIIIIIII", off)
    # Forwarding bridges preserve low original ordinals and reserve sparse
    # optional entries above 4096. Keep the strict native bound unchanged.
    limit = 8192 if reference else 4096
    if not 1 <= nf <= limit or not 1 <= nn <= nf or base+nf > 65536:
        fail("export count/ordinal range")
    fp, _ = rva(funcs, nf*4)
    np, _ = rva(names, nn*4)
    op, _ = rva(ords, nn*2)
    result = {}
    seen = set()
    for i in range(nn):
        name = string(unpack("<I", np+i*4)[0])
        idx, = unpack("<H", op+i*2)
        if not name or name in result or idx >= nf or (idx in seen and not reference):
            fail("duplicate or invalid export")
        target, = unpack("<I", fp+idx*4)
        if not target:
            fail("missing export: " + name)
        if exp_rva <= target < exp_rva+exp_size:
            if not reference:
                fail("forwarded export: " + name)
            destination = string(target)
            if "." not in destination:
                fail("invalid reference forwarder")
            if forwarders is not None:
                forwarders[name] = destination
        else:
            rva(target, 1)
        result[name] = base+idx
        seen.add(idx)
    # Holes in the ordinal range are permitted, but unnamed nonzero entries are not.
    if any(unpack("<I", fp+i*4)[0] and i not in seen for i in range(nf)):
        fail("unexpected ordinal-only export")
    return result

def verify(path, *, abi=LEGACY_ABI):
    if path.stat().st_size > 64*1024*1024:
        raise ValueError("provider exceeds size limit")
    found = exports(path.read_bytes())
    if abi not in CONTRACTS or found != CONTRACTS[abi]:
        raise ValueError("native export contract mismatch: " + json.dumps(found, sort_keys=True))
    return found

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("provider", type=pathlib.Path)
    p.add_argument("--abi", choices=CONTRACTS, default=LEGACY_ABI)
    a = p.parse_args()
    print("MVP ABI EXPORT PASS " + json.dumps(verify(a.provider, abi=a.abi), sort_keys=True))

if __name__ == "__main__":
    main()
