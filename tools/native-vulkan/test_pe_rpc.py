#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Launch one isolated native host and actual PE peer; no title inputs."""
import argparse, os, pathlib, subprocess, time, tempfile
def main():
    p=argparse.ArgumentParser()
    p.add_argument("--host",type=pathlib.Path,required=True)
    p.add_argument("--guest",type=pathlib.Path,required=True)
    p.add_argument("--shaders",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--marker",default="V06E PE RPC PASS bytes=64 batch_bytes=272 timeline=4 stale_rejected=1")
    p.add_argument("--wine",default="wine")
    p.add_argument("--guest-timeout",type=int,default=90)
    p.add_argument("--host-marker",help="Additional required native host log marker")
    p.add_argument("--guest-marker",help="Additional required PE guest log marker")
    p.add_argument("--require-device",help="Require exact Vulkan vendor:device in host log")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="wormhole-rpc-") as tmp:
        ready=pathlib.Path(tmp)/"ready"
        with (a.out/"host.log").open("w") as log:
            proc=subprocess.Popen([str(a.host.resolve()),str(ready),str(a.shaders.resolve())],stdout=log,stderr=subprocess.STDOUT)
            try:
                deadline=time.monotonic()+15
                while not ready.exists() or not ready.read_text().endswith("\n"):
                    if proc.poll() is not None or time.monotonic()>deadline:raise RuntimeError("native host did not become ready")
                    time.sleep(.025)
                port,token=ready.read_text().split()
                assert ready.stat().st_mode & 0o077 == 0
                arena=ready.with_suffix(".arena")
                assert arena.stat().st_mode & 0o077 == 0 and arena.stat().st_size==16*1024*1024
                env=dict(os.environ,WORMHOLE_NATIVE_PORT=port,WORMHOLE_NATIVE_TOKEN=token,WINEDEBUG="-all")
                # Resolve the shared file using this Wine prefix, never assume Z:.
                arena_win=subprocess.check_output([a.wine,"winepath.exe","-w",str(arena)],env=env,text=True,timeout=30).strip()
                assert arena_win
                env["WORMHOLE_NATIVE_ARENA"]=arena_win
                r=subprocess.run([a.wine,str(a.guest.resolve())],env=env,capture_output=True,text=True,timeout=a.guest_timeout,cwd=a.guest.resolve().parent)
                (a.out/"guest.log").write_text(r.stdout+r.stderr)
                print(r.stdout+r.stderr,end="")
                assert r.returncode==0 and a.marker in r.stdout
                if a.guest_marker:assert a.guest_marker in r.stdout
                assert proc.wait(timeout=15)==0
            finally:
                if proc.poll() is None:proc.kill();proc.wait()
                # Emit native diagnostics on failure as well as success.
                log.flush()
                if proc.returncode!=0 or not (a.out/"guest.log").exists() or a.marker not in (a.out/"guest.log").read_text():
                    print((a.out/"host.log").read_text(),end="")
        host=(a.out/"host.log").read_text()
        print(host,end="")
        assert "V06E HOST PASS" in host and "Vulkan validation ERROR" not in host
    if a.host_marker:
        assert a.host_marker in host
    if a.require_device:
        vendor,device=a.require_device.lower().split(":")
        assert f"selected_identity vendor={vendor} device={device} " in host
        assert "type=CPU" not in next(s for s in host.splitlines() if s.startswith("selected_identity "))

if __name__=="__main__":
    main()
