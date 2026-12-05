#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Isolated native depth/storage protocol qualification; no game inputs."""
import argparse
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import time

def receive(sock, size):
    data = bytearray()
    while len(data) < size:
        chunk = sock.recv(size-len(data))
        if not chunk:
            raise RuntimeError("truncated RPC reply")
        data.extend(chunk)
    return bytes(data)

def response(sock, expected=0, size=0):
    status, n = struct.unpack("<iI", receive(sock, 8))
    if (status,n) != (expected,size):
        raise RuntimeError(f"unexpected RPC reply {(status,n)} expected {(expected,size)}")
    return receive(sock,n)

def rpc(sock, op, body=b"", expected=0, size=0):
    sock.sendall(struct.pack("<II",op,len(body))+body)
    return response(sock,expected,size)

def control(sock, command, body=b"", expected=0, size=0, version=1):
    return rpc(sock,122,struct.pack("<II",version,command)+body,expected,size)

def check(host, root, enabled, device, full_size):
    ready = root/"ready"
    log = root/"host.log"
    env = {k:v for k,v in os.environ.items() if not k.startswith("WORMHOLE_NATIVE_")}
    env["WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING"]="1"
    if device:
        env["WORMHOLE_REQUIRE_DEVICE_ID"]=device
        env.pop("WORMHOLE_REQUIRE_CPU",None)
    if enabled:
        env["WORMHOLE_NATIVE_DEPTH_STORAGE_CONTROL"]="1"
        if full_size:
            env["WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB"]="128"
    with log.open("x") as stream:
        proc=subprocess.Popen([str(host),str(ready),str(root)],env=env,stdout=stream,stderr=subprocess.STDOUT)
        try:
            deadline=time.monotonic()+15
            while not ready.exists() or not ready.read_text().endswith("\n"):
                if proc.poll() is not None or time.monotonic()>deadline:
                    raise RuntimeError("host startup failed")
                time.sleep(.025)
            port,token=ready.read_text().split()
            if ready.stat().st_mode & 0o077:
                raise RuntimeError("insecure ready file")
            with socket.create_connection(("127.0.0.1",int(port)),timeout=30) as sock:
                sock.sendall(b"WHR2"+bytes.fromhex(token))
                response(sock)
                rpc(sock,1,struct.pack("<I",34))
                request=struct.pack("<III",17,9,19)
                if not enabled:
                    control(sock,1,request,expected=-1)
                else:
                    control(sock,1,request,expected=-1,version=2)
                    control(sock,1,request+b"\0",expected=-1)
                    control(sock,1,struct.pack("<III",17,9,28),expected=-1)
                    req=struct.unpack("<5Q",control(sock,1,request,size=40))
                    assert req[0]>=17*9*8 and req[2]>=768 and req[4]==768
                    assert all(v and not (v&(v-1)) for v in (req[1],req[3]))
                    large=struct.unpack("<5Q",control(sock,1,struct.pack("<III",2560,1440,19),size=40))
                    assert large[0]>=2560*1440*8 and large[2]>=large[4]==18432000
                    print("V07 DEPTH_STORAGE_NATIVE_REQUIREMENTS width=2560 height=1440 format=19 attachment_bytes=%d attachment_alignment=%d backing_bytes=%d backing_alignment=%d plane_bytes=%d"%large)
                    ids=[control(sock,2,request,size=8) for _ in range(2)]
                    assert ids[0]!=ids[1] and all(x!=bytes(8) for x in ids)
                    a,b=ids
                    n=struct.pack("<I",768)
                    control(sock,6,a+n,expected=-1)
                    control(sock,6,a+struct.pack("<I",767),expected=-1)
                    control(sock,3,a+struct.pack("<fI",1.,0x5a))
                    control(sock,3,b+struct.pack("<fI",1.,0x23))
                    first=control(sock,6,a+n,size=768)
                    assert first[:612]==struct.pack("<f",1.)*153 and first[612:765]==bytes([0x5a])*153
                    control(sock,4,a)
                    control(sock,5,a)
                    assert control(sock,6,a+n,size=768)==bytes(768)
                    other=control(sock,6,b+n,size=768)
                    assert other[612:765]==bytes([0x23])*153
                    control(sock,7,a)
                    control(sock,7,a,expected=-1)
                    control(sock,6,a+n,expected=-1)
                    assert control(sock,6,b+n,size=768)==other
                    control(sock,7,b)
                    if full_size:
                        # Actual 1440p allocation and transfers, not just a
                        # metadata query. Read bounded samples at both ends
                        # of each aspect; no giant reply or private assets.
                        pixels=2560*1440
                        pair=control(sock,2,struct.pack("<III",2560,1440,19),size=8)
                        def sample(offset,n,expected=0):
                            return control(sock,8,pair+struct.pack("<QI",offset,n),
                                           expected=expected,size=n if expected==0 else 0)
                        sample(0,4,expected=-1)
                        sample(2**64-2,4,expected=-1)
                        sample(large[4]-1,4,expected=-1)
                        sample(0,1024*1024+1,expected=-1)
                        control(sock,3,pair+struct.pack("<fI",0.5,0xa7))
                        samples=[(0,64,struct.pack("<f",0.5)*16),
                                 (pixels*4-64,64,struct.pack("<f",0.5)*16),
                                 (pixels*4,64,bytes([0xa7])*64),
                                 (pixels*5-64,64,bytes([0xa7])*64)]
                        for off,n,expected in samples:
                            assert sample(off,n)==expected
                        control(sock,4,pair)
                        control(sock,5,pair)
                        for off,n,_ in samples:
                            assert sample(off,n)==bytes(n)
                        control(sock,7,pair)
                        sample(0,4,expected=-1)
                        print("V07 DEPTH_STORAGE_FULL_SIZE PASS width=2560 height=1440 pixels=3686400 sampled_bytes=512 budget_mib=128")
                rpc(sock,2)
            if proc.wait(timeout=15)!=0:
                raise RuntimeError("host exit failure")
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
    data=log.read_text(errors="replace")
    print(data,end="")
    assert "V06E HOST PASS" in data and "Vulkan validation ERROR" not in data
    if device:
        vendor,ident=device.lower().split(":")
        assert f"selected_identity vendor={vendor} device={ident} type=DISCRETE_GPU" in data

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host",required=True,type=Path)
    parser.add_argument("--require-device")
    parser.add_argument("--full-size",action="store_true",help="Allocate and transfer the full 2560x1440 resource under a 128 MiB budget")
    args=parser.parse_args()
    host=args.host.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="wh-depth-storage-") as directory:
        root=Path(directory)
        for enabled in (False,True):
            out=root/str(int(enabled))
            out.mkdir(mode=0o700)
            check(host,out,enabled,args.require_device,args.full_size)
    print("V07 DEPTH_STORAGE_RPC PASS version=1 pairs=2 gate=1 independent=1 stale=1 native_query=1")
if __name__=="__main__":
    main()
