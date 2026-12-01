#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Bounded physical Vulkan idle-arena reclamation and live-view protection."""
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
    p.add_argument("--mvp-capacity", action="store_true", help="Exercise explicit 256/192/96 MiB profile on software Vulkan")
    a = p.parse_args()
    a.out.mkdir(parents=True, exist_ok=False)
    ready = a.out.resolve() / "ready"
    env = dict(os.environ, WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB="64", WORMHOLE_NATIVE_GPU_ARENA_MIB="32")
    arena_mib, pressure_mib, mask = 32, 40, 32
    if a.mvp_capacity:
        # Keep this test independent of the pinned shader compiler.
        import mvp_runtime as mvp
        env = mvp.environment(os.environ,a.out.resolve(),a.shaders.resolve(),a.shaders.resolve(),True,None)
        env.update(WORMHOLE_NATIVE_MVP_CAPACITY="1", WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB="256",
                   WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB="192", WORMHOLE_NATIVE_GPU_ARENA_MIB="96")
        arena_mib, pressure_mib, mask = 96, 104, 18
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
                assert call(1, struct.pack("<I", mask)) == b""
                def allocate(n):
                    return struct.unpack("<Q", call(10, struct.pack("<Q", n)))[0]
                def new_id(op, *words):
                    return struct.unpack("<Q", call(op, struct.pack("<"+"Q"*len(words), *words)))[0]
                # Rejected oversize arena requests must not reserve memory.
                assert call(25, struct.pack("<Q", arena_mib*MIB), -2) == b""
                heap = new_id(25, 65536)
                view = new_id(27, heap, 0, 64)
                staging = allocate(64)
                assert call(13, struct.pack("<QQQI", staging, 0, 64, 0x12345678)) == b""
                assert call(14, struct.pack("<5Q", staging, 0, view, 0, 64)) == b""
                assert call(10, struct.pack("<Q", pressure_mib*MIB), -2) == b""
                assert call(26, struct.pack("<Q", heap)) == b""
                # Closing a heap does not free its retained placed view.
                assert call(10, struct.pack("<Q", pressure_mib*MIB), -2) == b""
                assert call(14, struct.pack("<5Q", view, 0, staging, 0, 64)) == b""
                assert call(12, struct.pack("<QQI", staging, 0, 64)) == struct.pack("<I", 0x12345678)*16
                assert call(28, struct.pack("<Q", view)) == b""
                assert call(12, struct.pack("<QQI", view, 0, 64), -1) == b""
                # The larger staging allocation fits only after the empty arena is released.
                z = allocate(pressure_mib*MIB)
                assert call(15, struct.pack("<Q", z)) == b""
                fresh = new_id(29, 64)
                assert fresh != view
                assert call(14, struct.pack("<5Q", staging, 0, fresh, 0, 64)) == b""
                assert call(13, struct.pack("<QQQI", staging, 0, 64, 0)) == b""
                assert call(14, struct.pack("<5Q", fresh, 0, staging, 0, 64)) == b""
                assert call(12, struct.pack("<QQI", staging, 0, 64)) == struct.pack("<I", 0x12345678)*16
                assert call(28, struct.pack("<Q", fresh)) == b""
                assert call(15, struct.pack("<Q", staging)) == b""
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
    assert host.count("V06 GPU_ARENA_CREATE ") == 2, host
    assert host.count("V02L ARENA_TRIM ") == 1, host
    if a.mvp_capacity:
        assert "V02K PHYSICAL_CAP bytes=201326592 logical=268435456" in host
        assert "V06 GPU_ARENA_CREATE bytes=100663296" in host
        marker="MVP CAPACITY PASS logical_mib=256 physical_mib=192 arena_mib=96 live_rejected=2 trim=1 recreated=1"
    else:
        marker="V02L ARENA PRESSURE PASS live_rejected=2 trim=1 recreated=1 stale_rejected=1 bytes=128"
    (a.out / "receipt.txt").write_text(marker+"\n")
    print((a.out / "receipt.txt").read_text(), end="")

if __name__ == "__main__":
    main()
