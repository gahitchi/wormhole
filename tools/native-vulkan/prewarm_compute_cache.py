#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prewarm the existing private runtime shader cache from explicit local inputs.

No title scanning, network access, shader capture or upload. Every job uses
the exact runtime compiler bridge, including its source, ISA, reflection and
SPIR-V checks. The host still independently validates warm-cache hits.
"""
import argparse
import concurrent.futures
import dataclasses
import json
import os
import pathlib
import signal
import stat
import subprocess
import sys
import time

MAX_CODE = 1024 * 1024
MAX_JOBS = 1024
MAX_TOTAL = 64 * 1024 * 1024
MAX_WORKERS = 4
BRIDGE = pathlib.Path(__file__).resolve().with_name("compile_runtime_compute.py")


@dataclasses.dataclass(frozen=True)
class Job:
    code: bytes
    user_sgprs: int
    root_kinds: str | None
    xdat: bool


def require(condition, message):
    if not condition:
        raise ValueError(message)


def bounded_read(path, limit):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and 0 < info.st_size <= limit,
            "invalid local input file or size")
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    require(0 < len(raw) <= limit and len(raw) == info.st_size,
            "local input size changed")
    return raw


def load_jobs(manifest):
    document = json.loads(bounded_read(manifest, MAX_CODE))
    require(isinstance(document, dict) and set(document) == {"schema", "jobs"}
            and type(document["schema"]) is int and document["schema"] == 1,
            "invalid prewarm manifest schema")
    entries = document["jobs"]
    require(isinstance(entries, list) and 0 < len(entries) <= MAX_JOBS,
            "invalid prewarm job count")
    root = manifest.parent.resolve()
    jobs, seen, total = [], set(), 0
    for entry in entries:
        require(isinstance(entry, dict) and "code" in entry and
                set(entry) <= {"code", "user_sgprs", "root_kinds", "xdat"},
                "invalid job fields")
        name = entry["code"]
        require(isinstance(name, str) and name and "\0" not in name,
                "invalid code path")
        relative = pathlib.Path(name)
        require(not relative.is_absolute() and ".." not in relative.parts,
                "code path must remain within manifest directory")
        path = root / relative
        require(path.resolve().is_relative_to(root), "code path escapes manifest directory")
        sgprs, kinds, xdat = entry.get("user_sgprs", 2), entry.get("root_kinds"), entry.get("xdat", False)
        require(type(sgprs) is int and 2 <= sgprs <= 31 and type(xdat) is bool,
                "invalid shader profile")
        require((kinds is None and sgprs == 2) or
                (isinstance(kinds, str) and len(kinds) == sgprs and kinds.startswith("----")
                 and all(c in "clht" for c in kinds[4:])), "invalid root reflection profile")
        require(not xdat or kinds is None, "XDAT inline profile unsupported")
        raw = bounded_read(path, MAX_CODE)
        require(xdat or len(raw) % 4 == 0, "invalid ISA extent")
        total += len(raw)
        require(total <= MAX_TOTAL, "prewarm input byte budget exceeded")
        job = Job(raw, sgprs, kinds, xdat)
        # Exact byte equality and all reflection fields, not just a hash.
        if job not in seen:
            seen.add(job)
            jobs.append(job)
    return jobs, len(entries) - len(jobs)


def compile_job(job, *, source, cache, software, helper, bridge=BRIDGE, timeout=300):
    argv = [sys.executable, "-I", "-B", str(bridge), "--source", str(source),
            "--user-sgprs", str(job.user_sgprs)]
    if software:
        argv.append("--software-integer")
    if job.root_kinds is not None:
        argv.append("--root-kinds=" + job.root_kinds)
    if job.xdat:
        require(helper is not None, "XDAT helper required")
        argv.extend(("--xdat-helper", str(helper)))
    env = dict(os.environ, WORMHOLE_NATIVE_SHADER_CACHE=str(cache))
    # Suppress per-shader output; no private shader bytes or listings in
    # aggregate logs. On timeout, stop the worker and its compiler children.
    with subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, env=env, start_new_session=True) as proc:
        try:
            module, _ = proc.communicate(job.code, timeout=timeout)
        except BaseException:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.communicate()
            raise
        require(proc.returncode == 0 and 20 <= len(module) <= MAX_CODE
                and len(module) % 4 == 0 and module[:4] == b"\x03\x02\x23\x07",
                "runtime compiler rejected job")


def run_jobs(jobs, workers, compile_one):
    require(type(workers) is int and 1 <= workers <= MAX_WORKERS,
            "worker count must be between 1 and 4")
    failures = []
    # Each worker runs an isolated bridge process. Existing per-package
    # locks and atomic publication remain the cache coordination mechanism.
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
        futures = {pool.submit(compile_one, job): i for i, job in enumerate(jobs)}
        for future in concurrent.futures.as_completed(futures):
            try:
                future.result()
            except Exception:
                failures.append(futures[future])
    return sorted(failures)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--manifest", type=pathlib.Path, required=True)
    p.add_argument("--source", type=pathlib.Path, required=True)
    p.add_argument("--cache", type=pathlib.Path, required=True)
    p.add_argument("--workers", type=int, default=2)
    p.add_argument("--software-integer", action="store_true")
    p.add_argument("--xdat-helper", type=pathlib.Path)
    a = p.parse_args()
    require(1 <= a.workers <= MAX_WORKERS, "worker count must be between 1 and 4")
    require(a.source.is_absolute() and a.source.is_dir(), "absolute compiler source required")
    require(a.cache.is_absolute(), "absolute private cache required")
    jobs, duplicates = load_jobs(a.manifest.absolute())
    require(not any(j.xdat for j in jobs) or
            (a.xdat_helper is not None and a.xdat_helper.is_absolute() and a.xdat_helper.is_file()),
            "absolute XDAT helper required")
    os.umask(0o077)
    a.cache.mkdir(mode=0o700, parents=True, exist_ok=True)
    info = a.cache.lstat()
    require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
            and not info.st_mode & 0o077, "private owned cache required")
    start = time.monotonic()
    failures = run_jobs(jobs, a.workers, lambda job: compile_job(
        job, source=a.source, cache=a.cache, software=a.software_integer, helper=a.xdat_helper))
    print(json.dumps({"scope": "local_compute_cache_prewarm",
                      "unique_jobs": len(jobs), "duplicates": duplicates,
                      "workers": a.workers, "succeeded": len(jobs)-len(failures),
                      "failed_job_indices": failures,
                      "elapsed_ms": round((time.monotonic()-start)*1000),
                      "gpu_execution_verified": False}, sort_keys=True))
    return int(bool(failures))


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, OSError) as exc:
        # Keep input file names and exception payloads out of aggregate logs.
        print("prewarm rejected: invalid configuration or local input", file=sys.stderr)
        sys.exit(1)
