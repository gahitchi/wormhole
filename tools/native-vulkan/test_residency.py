#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Transactional residency preflight and content retention."""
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
    env = dict(os.environ, WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB="64", WORMHOLE_NATIVE_RESIDENCY="1", WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB="16")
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
                x,y=allocate(4*MIB),allocate(4*MIB)
                def residency(make,*ids,expected=0):
                    assert call(52,struct.pack("<I"+"Q"*len(ids),make,*ids),expected)==b""
                assert call(13,struct.pack("<QQQI",x,0,64,0x11223344))==b""
                assert call(13,struct.pack("<QQQI",y,0,64,0xaabbccdd))==b""
                residency(0,x,y)
                assert call(12,struct.pack("<QQI",x,0,64),-1)==b""
                # A rejected batch must not restore any preceding member.
                residency(1,x,0xffffffffffffffff,expected=-1)
                assert call(12,struct.pack("<QQI",x,0,64),-1)==b""
                residency(1,x,x,expected=-1)
                # Independent 16 MiB physical cap, 64 MiB logical cap.
                # 11 MiB live + 4 MiB staged restoration fits; the second
                # 4 MiB restoration must fail and roll back the first.
                pressure=allocate(11*MIB)
                residency(1,x,y,expected=-2)
                for obj in (x,y):
                    assert call(12,struct.pack("<QQI",obj,0,64),-1)==b""
                assert call(15,struct.pack("<Q",pressure))==b""
                residency(1,x,y)
                assert call(12,struct.pack("<QQI",x,0,64))==struct.pack("<I",0x11223344)*16
                assert call(12,struct.pack("<QQI",y,0,64))==struct.pack("<I",0xaabbccdd)*16
                residency(0,x)
                assert call(15,struct.pack("<Q",x))==b""
                assert call(15,struct.pack("<Q",y))==b""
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
    assert host.count("V02L RESIDENT_EVICT ")==3
    assert host.count("V02L RESIDENT_RESTORE ")==2
    assert host.count("V02L RESIDENT_RESTORE_ROLLBACK staged=1")==1
    (a.out / "receipt.txt").write_text("V02L RESIDENCY HOST PASS evictions=3 restores=2 invalid_batch_unchanged=1 rollback=1 bytes=128\n")
    print((a.out / "receipt.txt").read_text(), end="")

if __name__ == "__main__":
    main()
