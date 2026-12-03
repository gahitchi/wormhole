#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Launch one isolated native host and actual PE peer; no title inputs."""
import argparse
import os
import pathlib
import subprocess
import tempfile
import time


def require(condition, message):
    # Qualification must remain fail-closed under python -O/PYTHONOPTIMIZE.
    if not condition:
        raise RuntimeError(message)


def output_text(value):
    if isinstance(value, bytes):
        return value.decode("utf-8", errors="replace")
    return value or ""


def run_guest(command, env, cwd, timeout, log):
    """Retain stdout and stderr even if the PE process exceeds its deadline."""
    try:
        result = subprocess.run(command, env=env, capture_output=True, text=True,
                                errors="replace", timeout=timeout, cwd=cwd)
    except subprocess.TimeoutExpired as exc:
        output = output_text(exc.stdout) + output_text(exc.stderr)
        log.write_text(output)
        print(output, end="")
        raise
    output = result.stdout + result.stderr
    log.write_text(output)
    print(output, end="")
    return result


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--host", type=pathlib.Path, required=True)
    p.add_argument("--guest", type=pathlib.Path, required=True)
    p.add_argument("--shaders", type=pathlib.Path, required=True)
    p.add_argument("--out", type=pathlib.Path, required=True)
    p.add_argument("--marker", default="V06E PE RPC PASS bytes=64 batch_bytes=272 timeline=4 stale_rejected=1")
    p.add_argument("--wine", default="wine")
    p.add_argument("--guest-timeout", type=int, default=90)
    p.add_argument("--host-marker", help="Additional required native host log marker")
    p.add_argument("--guest-marker", help="Additional required PE guest log marker")
    p.add_argument("--require-device", help="Require exact Vulkan vendor:device in host log")
    a = p.parse_args()
    require(a.guest_timeout > 0, "guest timeout must be positive")
    a.out.mkdir(parents=True, exist_ok=False)
    host_log = a.out / "host.log"
    with tempfile.TemporaryDirectory(prefix="wormhole-rpc-") as tmp:
        ready = pathlib.Path(tmp) / "ready"
        try:
            with host_log.open("w") as log:
                proc = subprocess.Popen([str(a.host.resolve()), str(ready), str(a.shaders.resolve())],
                                        stdout=log, stderr=subprocess.STDOUT)
                try:
                    deadline = time.monotonic() + 15
                    while not ready.exists() or not ready.read_text().endswith("\n"):
                        require(proc.poll() is None and time.monotonic() <= deadline,
                                "native host did not become ready")
                        time.sleep(.025)
                    port, token = ready.read_text().split()
                    require(ready.stat().st_mode & 0o077 == 0, "unsafe RPC readiness permissions")
                    arena = ready.with_suffix(".arena")
                    require(arena.stat().st_mode & 0o077 == 0 and
                            arena.stat().st_size == 16 * 1024 * 1024, "invalid shared arena")
                    env = dict(os.environ, WORMHOLE_NATIVE_PORT=port,
                               WORMHOLE_NATIVE_TOKEN=token, WINEDEBUG="-all")
                    # Resolve the shared file using this Wine prefix, never assume Z:.
                    arena_win = subprocess.check_output([a.wine, "winepath.exe", "-w", str(arena)],
                                                        env=env, text=True, timeout=30).strip()
                    require(bool(arena_win), "Wine shared arena mapping missing")
                    env["WORMHOLE_NATIVE_ARENA"] = arena_win
                    r = run_guest([a.wine, str(a.guest.resolve())], env, a.guest.resolve().parent,
                                  a.guest_timeout, a.out / "guest.log")
                    require(r.returncode == 0, "PE guest exited with status " + str(r.returncode))
                    require(a.marker in r.stdout, "required PE success marker missing")
                    if a.guest_marker:
                        require(a.guest_marker in r.stdout, "additional PE success marker missing")
                    require(proc.wait(timeout=15) == 0, "native host returned failure")
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.wait()
        except BaseException:
            if host_log.is_file():
                print(host_log.read_text(errors="replace"), end="")
            raise
        host = host_log.read_text(errors="replace")
        print(host, end="")
        require("V06E HOST PASS" in host and "Vulkan validation ERROR" not in host,
                "native host success/validation gate failed")
    if a.host_marker:
        require(a.host_marker in host, "additional native host marker missing")
    if a.require_device:
        vendor, device = a.require_device.lower().split(":")
        identities = [s for s in host.splitlines() if s.startswith("selected_identity ")]
        require(len(identities) == 1 and
                f"selected_identity vendor={vendor} device={device} " in identities[0] and
                "type=CPU" not in identities[0], "unexpected Vulkan physical device")


if __name__ == "__main__":
    main()
