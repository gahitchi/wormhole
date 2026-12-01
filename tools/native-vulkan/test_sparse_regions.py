#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Disjoint sparse updates and shared physical heap interval exclusion."""
import argparse, os, pathlib, socket, struct, subprocess, time

MIB = 1024 * 1024
def exact(sock, n):
    result = bytearray()
    while len(result) < n:
        part = sock.recv(n - len(result))
        if not part:
            raise RuntimeError("unexpected EOF")
        result.extend(part)
    return bytes(result)

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--host", type=pathlib.Path, required=True)
    p.add_argument("--shaders", type=pathlib.Path, required=True)
    p.add_argument("--out", type=pathlib.Path, required=True)
    a = p.parse_args()
    a.out.mkdir(parents=True, exist_ok=False)
    ready = a.out.resolve() / "ready"
    env = dict(os.environ, WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB="64", WORMHOLE_NATIVE_SPARSE_BUFFERS="1")
    with (a.out / "host.log").open("w") as log:
        proc = subprocess.Popen([str(a.host.resolve()), str(ready), str(a.shaders.resolve())], env=env, stdout=log, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 15
            while not ready.exists() or not ready.read_text().endswith("\n"):
                if proc.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError("host startup failure")
                time.sleep(.025)
            port, token = ready.read_text().split()
            with socket.create_connection(("127.0.0.1", int(port)), timeout=30) as sock:
                sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                def receive(expected=0):
                    code, size = struct.unpack("<iI", exact(sock, 8))
                    assert code == expected, (code, expected)
                    assert size <= 16*MIB
                    return exact(sock, size)
                def call(op, payload=b"", expected=0):
                    sock.sendall(struct.pack("<II", op, len(payload)) + payload)
                    return receive(expected)
                sock.sendall(b"WHR2" + bytes.fromhex(token))
                assert receive() == b""
                assert call(1, struct.pack("<I", 0)) == b""
                def allocate(n):
                    return struct.unpack("<Q", call(10, struct.pack("<Q", n)))[0]
                def new_id(op, *words):
                    return struct.unpack("<Q", call(op, struct.pack("<"+"Q"*len(words), *words)))[0]
                page=65536
                reserved=new_id(45,4*page)
                pool=new_id(48,reserved,4*page)
                view=new_id(57,pool,3*page,64)
                staging=allocate(64)
                def regions(*items,expected=0):
                    payload=struct.pack("<Q",reserved)+b"".join(struct.pack("<4Q",*v) for v in items)
                    assert call(58,payload,expected)==b""
                def copy(src,so,dst,doff,expected=0):
                    assert call(14,struct.pack("<5Q",src,so,dst,doff,64),expected)==b""
                def fill(value):
                    assert call(13,struct.pack("<QQQI",staging,0,64,value))==b""
                def verify(src,offset,value):
                    copy(src,offset,staging,0)
                    assert call(12,struct.pack("<QQI",staging,0,64))==struct.pack("<I",value)*16
                # Reject a late overlapping physical interval, without
                # publishing the first otherwise-valid mapping.
                regions((0,pool,0,1),(2*page,pool,3,1),expected=-1)
                copy(staging,0,reserved,0,-1)
                regions((0,pool,0,1),(2*page,pool,0,1),expected=-1)
                regions((0,pool,0,1),(0,pool,1,1),expected=-1)
                regions((0,pool,0,1),(2*page,pool,1,1))
                assert call(57,struct.pack("<3Q",pool,0,64),-1)==b""
                fill(0x11223344);copy(staging,0,reserved,0)
                fill(0xaabbccdd);copy(staging,0,reserved,2*page)
                fill(0x55667788);copy(staging,0,view,0)
                verify(reserved,0,0x11223344)
                verify(reserved,2*page,0xaabbccdd)
                verify(view,0,0x55667788)
                regions((0,0,0,1),(2*page,0,0,1))
                copy(reserved,0,staging,0,-1)
                regions((page,pool,0,1),(3*page,pool,1,1))
                verify(reserved,page,0x11223344)
                verify(reserved,3*page,0xaabbccdd)
                assert call(47,struct.pack("<Q",reserved))==b""
                assert call(50,struct.pack("<Q",pool),-1)==b""
                verify(view,0,0x55667788)
                assert call(28,struct.pack("<Q",view))==b""
                assert call(50,struct.pack("<Q",pool))==b""
                # Exercise virtual and physical tile indices beyond the old
                # 64-page fixture ceiling, without allocating virtual holes.
                reserved=new_id(45,68*page)
                pool=new_id(48,reserved,66*page)
                regions((64*page,pool,64,2))
                fill(0x1234abcd);copy(staging,0,reserved,64*page)
                fill(0xfedc5678);copy(staging,0,reserved,65*page)
                regions((64*page,0,0,2))
                copy(reserved,64*page,staging,0,-1)
                regions((66*page,pool,64,2))
                verify(reserved,66*page,0x1234abcd)
                verify(reserved,67*page,0xfedc5678)
                # Replace a bound virtual tile with a new physical tile.
                # A rejected late alias must leave both old mappings intact.
                alternate=new_id(48,reserved,2*page)
                regions((66*page,alternate,0,1),(67*page,alternate,0,1),expected=-1)
                verify(reserved,66*page,0x1234abcd)
                verify(reserved,67*page,0xfedc5678)
                regions((66*page,alternate,0,1))
                fill(0x99887766);copy(staging,0,reserved,66*page)
                regions((66*page,alternate,0,1)) # no-op, no new submission
                verify(reserved,66*page,0x99887766)
                regions((64*page,pool,64,1))
                verify(reserved,64*page,0x1234abcd)
                assert call(50,struct.pack("<Q",alternate),-1)==b""
                assert call(47,struct.pack("<Q",reserved))==b""
                assert call(50,struct.pack("<Q",pool))==b""
                assert call(50,struct.pack("<Q",alternate))==b""
                assert call(15,struct.pack("<Q",staging))==b""
                assert call(2) == b""
            assert proc.wait(timeout=15) == 0
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            ready.unlink(missing_ok=True)
            log.flush()
            print((a.out / "host.log").read_text(), end="")
    host = (a.out / "host.log").read_text()
    assert "V06E HOST PASS" in host and "Vulkan validation ERROR" not in host
    assert "V02L SPARSE_BUFFERS enabled=true" in host
    assert host.count("V02L TILE_REGIONS ")==3
    assert host.count("V02L TILE_VIEW_CREATE ")==1
    assert host.count("V02L TILE_POOL_FREE ")==3
    assert host.count("V02L TILE_BATCH ")==5
    assert host.count("V02L TILE_REPLACE ")==1
    assert host.count("V02L TILE_NOOP ")==1
    assert "bytes=4456448" in host and "bytes=4325376" in host
    (a.out / "receipt.txt").write_text("V02L REGIONS HOST PASS batches=3 bytes=384 preflight_rejected=3 overlap_rejected=1 retained=1\nV02L LARGE SPARSE HOST PASS virtual_tiles=68 pool_tiles=66 remap_bytes=128 hole_rejected=1\nV02L REPLACEMENT HOST PASS replacement=1 retained=1 noop=1 late_alias_rejected=1\n")
    print((a.out / "receipt.txt").read_text(), end="")

if __name__ == "__main__":
    main()
