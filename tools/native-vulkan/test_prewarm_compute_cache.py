#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Portable orchestration tests; fake bridge does not validate real shaders."""
import json
import pathlib
import subprocess
import tempfile
import threading
import unittest

import prewarm_compute_cache as warm


class PrewarmTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = pathlib.Path(temp.name)
        self.manifest = self.root / "manifest.json"
        (self.root / "a.bin").write_bytes(b"abcd")
        (self.root / "b.bin").write_bytes(b"abcd")
        (self.root / "c.bin").write_bytes(b"efgh")

    def jobs(self, entries):
        self.manifest.write_text(json.dumps({"schema": 1, "jobs": entries}))
        return warm.load_jobs(self.manifest)

    def test_exact_deduplication_preserves_profiles(self):
        jobs, duplicates = self.jobs([
            {"code": "a.bin"}, {"code": "b.bin"},
            {"code": "a.bin", "user_sgprs": 5, "root_kinds": "----c"},
            {"code": "a.bin", "user_sgprs": 5, "root_kinds": "----t"},
            {"code": "c.bin"}])
        self.assertEqual(duplicates, 1)
        self.assertEqual([(j.code, j.user_sgprs, j.root_kinds) for j in jobs],
                         [(b"abcd", 2, None), (b"abcd", 5, "----c"),
                          (b"abcd", 5, "----t"), (b"efgh", 2, None)])

    def test_bad_inputs_rejected_before_jobs_run(self):
        (self.root / "link.bin").symlink_to(self.root / "a.bin")
        (self.root / "short.bin").write_bytes(b"xyz")
        for entry in [
            {"code": "../outside.bin"}, {"code": str(self.root / "a.bin")},
            {"code": "link.bin"}, {"code": "short.bin"},
            {"code": "a.bin", "user_sgprs": True},
            {"code": "a.bin", "user_sgprs": 3},
            {"code": "a.bin", "user_sgprs": 5, "root_kinds": "----x"},
            {"code": "a.bin", "xdat": True, "user_sgprs": 5, "root_kinds": "----c"},
            {"code": "a.bin", "unknown": 1},
        ]:
            with self.subTest(entry=entry), self.assertRaises((ValueError, OSError)):
                self.jobs([entry])

    def test_bounded_parallel_execution_and_failure_indices(self):
        jobs = [warm.Job(i.to_bytes(4, "little"), 2, None, False) for i in range(8)]
        barrier = threading.Barrier(2, timeout=5)
        lock = threading.Lock()
        active = peak = 0
        completed = []
        def compile_one(job):
            nonlocal active, peak
            index = int.from_bytes(job.code, "little")
            with lock:
                active += 1
                peak = max(peak, active)
            try:
                barrier.wait()
                with lock:
                    completed.append(index)
                if index in (2, 5):
                    raise ValueError("synthetic rejection")
            finally:
                with lock:
                    active -= 1
        self.assertEqual(warm.run_jobs(jobs, 2, compile_one), [2, 5])
        self.assertEqual(peak, 2)
        self.assertEqual(sorted(completed), list(range(8)))
        self.assertEqual(active, 0)
        for workers in (0, 5):
            with self.assertRaises(ValueError):
                warm.run_jobs(jobs, workers, compile_one)

    def test_worker_passes_exact_profile_and_rejects_bad_output(self):
        bridge = self.root / "fake_bridge.py"
        bridge.write_text("""import os,sys
assert sys.argv[1:] == ["--source", os.environ["TEST_SOURCE"], "--user-sgprs", "5", "--software-integer", "--root-kinds=----c"]
assert os.environ["WORMHOLE_NATIVE_SHADER_CACHE"] == os.environ["TEST_CACHE"]
assert sys.stdin.buffer.read() == b"abcd"
sys.stdout.buffer.write(bytes.fromhex("03022307") + bytes(16))
""")
        from unittest.mock import patch
        options = dict(source=self.root, cache=self.root / "cache",
                       software=True, helper=None, bridge=bridge, timeout=5)
        job = warm.Job(b"abcd", 5, "----c", False)
        with patch.dict(warm.os.environ, TEST_SOURCE=str(self.root),
                        TEST_CACHE=str(self.root / "cache")):
            warm.compile_job(job, **options)
        for source in ('import sys; sys.exit(1)', 'print("not a module")'):
            bridge.write_text(source)
            with self.assertRaises(ValueError):
                warm.compile_job(job, **options)
        bridge.write_text("import time; time.sleep(30)")
        options["timeout"] = 0.1
        with self.assertRaises(subprocess.TimeoutExpired):
            warm.compile_job(job, **options)


if __name__ == "__main__":
    unittest.main()
