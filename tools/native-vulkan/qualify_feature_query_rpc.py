#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Actual native RPC format capability control on a Vulkan device."""
import argparse
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import time
from qualify_depth_storage_rpc import rpc, response

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--host",required=True,type=Path)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="wh-feature-rpc.") as tmp:
        root=Path(tmp); ready=root/"ready"; log=root/"host.log"
        env={k:v for k,v in os.environ.items() if not k.startswith("WORMHOLE_NATIVE_")}
        env["WORMHOLE_REQUIRE_CPU"]="1"
        with log.open("w") as stream:
            proc=subprocess.Popen([str(args.host.resolve()),str(ready),str(root)],env=env,stdout=stream,stderr=subprocess.STDOUT)
            try:
                deadline=time.monotonic()+20
                while not ready.exists() or not ready.read_text().endswith("\n"):
                    if proc.poll() is not None or time.monotonic()>deadline:
                        raise RuntimeError("native host startup failed")
                    time.sleep(.025)
                port,token=ready.read_text().split()
                with socket.create_connection(("127.0.0.1",int(port)),timeout=30) as sock:
                    sock.sendall(b"WHR2"+bytes.fromhex(token));response(sock)
                    rpc(sock,1,struct.pack("<I",0))
                    def query(fmt,samples):
                        return struct.unpack("<3I",rpc(sock,126,struct.pack("<2I",fmt,samples),size=12))
                    a=query(28,1)
                    assert a[0]&0x20 and a[0]&0x100 and a[0]&0x4000 and a[1]==0 and a[2]==1,a
                    assert query(191,1)==(0,0,0)
                    assert query(98,1)==(0,0,0) # dense BC path not yet admitted
                    assert query(28,4)[2] in (0,1)
                    rpc(sock,126,struct.pack("<2I",192,1),expected=-1)
                    rpc(sock,126,struct.pack("<2I",28,3),expected=-1)
                    rpc(sock,126,bytes(7),expected=-1)
                    rpc(sock,2)
                if proc.wait(timeout=30)!=0:raise RuntimeError("host returned failure")
            except Exception:
                print(log.read_text(errors="replace"));raise
            finally:
                if proc.poll() is None:proc.kill();proc.wait()
    print("V07 FEATURE_QUERY_RPC PASS native=1 unknown=1 rejected=3")

if __name__=="__main__":main()
