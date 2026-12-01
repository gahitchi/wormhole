#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Native sparse-buffer reserve, map, unmap and checked transfer fixture."""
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
                reserved=new_id(45,3*page)
                staging=allocate(64)
                def bind(offset, flag, expected=0):
                    assert call(46,struct.pack("<QQI",reserved,offset,flag),expected)==b""
                def copy(src,so,dst,doff,expected=0):
                    assert call(14,struct.pack("<5Q",src,so,dst,doff,64),expected)==b""
                copy(staging,0,reserved,0,-1)
                bind(0,1);bind(2*page,1)
                bind(0,1,-1);bind(1,1,-1)
                copy(staging,0,reserved,page-32,-1)
                assert call(13,struct.pack("<QQQI",staging,0,64,0x11223344))==b""
                copy(staging,0,reserved,0)
                assert call(13,struct.pack("<QQQI",staging,0,64,0xaabbccdd))==b""
                copy(staging,0,reserved,2*page)
                copy(reserved,0,staging,0)
                assert call(12,struct.pack("<QQI",staging,0,64))==struct.pack("<I",0x11223344)*16
                bind(0,0)
                copy(reserved,0,staging,0,-1)
                copy(reserved,2*page,staging,0)
                assert call(12,struct.pack("<QQI",staging,0,64))==struct.pack("<I",0xaabbccdd)*16
                bind(0,1)
                copy(staging,0,reserved,0)
                copy(reserved,0,staging,0)
                assert call(12,struct.pack("<QQI",staging,0,64))==struct.pack("<I",0xaabbccdd)*16
                assert call(47,struct.pack("<Q",reserved))==b""
                bind(0,1,-1)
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
    assert host.count("V02L SPARSE_BIND ")==3
    assert host.count("V02L SPARSE_UNBIND ")==1
    (a.out / "receipt.txt").write_text("V02L SPARSE PASS binds=3 unbinds=1 bytes=192 hole_rejected=3 stale_rejected=1\n")
    print((a.out / "receipt.txt").read_text(), end="")

if __name__ == "__main__":
    main()
