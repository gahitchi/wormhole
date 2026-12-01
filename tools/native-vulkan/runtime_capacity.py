#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Resource capacity and long-lived authenticated native transport gate."""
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
    env = dict(os.environ, WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB="64")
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
                x, y = allocate(20*MIB), allocate(20*MIB)
                assert x != y
                assert call(10, struct.pack("<Q", 32*MIB), -2) == b""
                offset = 19*MIB
                assert call(13, struct.pack("<QQQI", x, offset, 64, 0x12345678)) == b""
                assert call(14, struct.pack("<5Q", x, offset, y, offset, 64)) == b""
                assert call(12, struct.pack("<QQI", y, offset, 64)) == struct.pack("<I", 0x12345678)*16
                for handle in (x,y):
                    assert call(15, struct.pack("<Q", handle)) == b""
                z = allocate(40*MIB)
                assert z not in (x,y)
                assert call(15, struct.pack("<Q", z)) == b""
                for _ in range(4100):
                    assert len(call(4)) == 8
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
    (a.out / "receipt.txt").write_text("V06 RUNTIME CAPACITY PASS buffers=2 bytes=41943040 requests=4100 budget_rejected=1 recycled=1\n")
    print((a.out / "receipt.txt").read_text(), end="")

if __name__ == "__main__":
    main()
