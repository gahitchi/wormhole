#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Portable warm-cache controls; no real translator or GPU required."""
import contextlib
import hashlib
import io
import json
import pathlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import compile_rdna2 as package
import compile_runtime_compute as bridge
import qualify_leonida_compiler as pinned


class ShaderCacheHotpath(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.raw = bytes.fromhex("000081bf")
        self.module = b"\x03\x02\x23\x07" + bytes(16)
        self.validator = "SPIRV-Tools test version\n"
        self.key = package.package_key(hashlib.sha256(self.raw).hexdigest(),
                                       64, [64, 1, 1], 2, "tail", False, self.validator)
        self.receipt = {
            "key": self.key,
            "identity": package.package_identity(self.key),
            "module_sha256": hashlib.sha256(self.module).hexdigest(),
            "metadata": {"wave64": True, "local_size": [64, 1, 1], "user_sgprs": 2,
                         "pc_tail": {"set": 1, "binding": 0, "bytes": 16}, "bindings": []},
        }
        (self.root / "shader.spv").write_bytes(self.module)
        (self.root / "receipt.json").write_text(json.dumps(self.receipt))

    def test_exact_package_validation(self):
        with patch.object(package, "run") as run:
            self.assertEqual(package.validate_cached_package(self.root, self.key), self.receipt)
            run.assert_called_once_with(["spirv-val", "--target-env", "vulkan1.3",
                                         self.root / "shader.spv"], self.root / "cache-validate.log")

    def test_warm_module_snapshot_and_size_limit(self):
        with patch.object(package, "run") as run, \
             patch.object(package, "read_bounded", wraps=package.read_bounded) as read:
            receipt, module = package.validate_cached_package(self.root, self.key, module_limit=1024)
            self.assertEqual(receipt, self.receipt)
            self.assertEqual(module, self.module)
            self.assertEqual(read.call_count, 2)
            self.assertEqual(read.call_args_list[1].args, (self.root / "shader.spv", 1024))
            run.assert_called_once()
        with patch.object(package, "run") as run:
            with self.assertRaisesRegex(RuntimeError, "size limit"):
                package.validate_cached_package(self.root, self.key, module_limit=19)
            run.assert_not_called()
        bad = b"bad"
        (self.root / "shader.spv").write_bytes(bad)
        self.receipt["module_sha256"] = hashlib.sha256(bad).hexdigest()
        (self.root / "receipt.json").write_text(json.dumps(self.receipt))
        with patch.object(package, "run") as run:
            with self.assertRaisesRegex(RuntimeError, "SPIR-V size"):
                package.validate_cached_package(self.root, self.key, module_limit=1024)
            run.assert_not_called()

    def test_reject_modified_module_and_key_before_validator(self):
        with patch.object(package, "run") as run:
            with self.assertRaisesRegex(RuntimeError, "identity mismatch"):
                package.validate_cached_package(self.root, dict(self.key, wave=32))
            (self.root / "shader.spv").write_bytes(b"tampered")
            with self.assertRaisesRegex(RuntimeError, "identity mismatch"):
                package.validate_cached_package(self.root, self.key)
            run.assert_not_called()

    def test_warm_bridge_does_not_spawn_nested_compiler(self):
        @contextlib.contextmanager
        def cache(raw, software, temporary, source, sgprs, *, deadline):
            self.assertGreater(deadline, package.time.monotonic())
            self.assertEqual(raw, self.raw)
            self.assertFalse(software)
            self.assertEqual(sgprs, 2)
            self.assertFalse((temporary / "code.bin").exists())
            yield self.root, True, self.validator

        stdin = io.TextIOWrapper(io.BytesIO(self.raw))
        output = io.BytesIO()
        stdout = io.TextIOWrapper(output)
        with patch.object(bridge, "cache_package", cache), \
             patch.object(bridge.sys, "argv", ["bridge", "--source", str(self.root)]), \
             patch.object(bridge.sys, "stdin", stdin), \
             patch.object(bridge.sys, "stdout", stdout), \
             patch.object(bridge.os, "umask"), \
             patch.object(package, "run") as validate, \
             patch.object(bridge.subprocess, "run", side_effect=AssertionError("unexpected child")):
            bridge.main()
            stdout.flush()
            self.assertEqual(output.getvalue(), self.module)
            validate.assert_called_once()


    def test_cold_bridge_uses_raw_bytes_without_nested_wrapper(self):
        target = self.root / "cold"
        @contextlib.contextmanager
        def cache(raw, software, temporary, source, sgprs, *, deadline):
            self.assertGreater(deadline, package.time.monotonic())
            self.assertEqual(raw, self.raw)
            self.assertFalse((temporary / "code.bin").exists())
            yield target, False, self.validator

        def build(source, raw, out, **kwargs):
            self.assertEqual(raw, self.raw)
            self.assertEqual(out, target)
            self.assertEqual(kwargs["validator"], self.validator)
            self.assertEqual(kwargs["wave"], 64)
            self.assertEqual(kwargs["abi"], "tail")
            self.assertEqual(kwargs["source_cache"], target.parent)
            self.assertGreater(kwargs["deadline"], package.time.monotonic())
            out.mkdir()
            (out / "shader.spv").write_bytes(self.module)
            return self.receipt

        stdin = io.TextIOWrapper(io.BytesIO(self.raw))
        output = io.BytesIO()
        stdout = io.TextIOWrapper(output)
        with patch.object(bridge, "cache_package", cache), \
             patch.object(bridge.sys, "argv", ["bridge", "--source", str(self.root)]), \
             patch.object(bridge.sys, "stdin", stdin), \
             patch.object(bridge.sys, "stdout", stdout), \
             patch.object(bridge.os, "umask"), \
             patch.object(package, "compile_package", side_effect=build) as compile, \
             patch.object(bridge.subprocess, "run", side_effect=AssertionError("unexpected child")):
            bridge.main()
            stdout.flush()
            self.assertEqual(output.getvalue(), self.module)
            compile.assert_called_once()

    def test_cold_package_atomic_publication_and_validation_failure(self):
        source = self.root / "source"
        source.mkdir()
        target = self.root / "compiled"
        deadline = package.time.monotonic() + 240
        calls = []

        def export(repo, target, *, deadline):
            self.assertEqual(repo, source)
            self.assertIsNotNone(deadline)
            (target / "tools").mkdir(parents=True)
            calls.append("export")

        def decode(upstream, code, wave, listing, *, timeout):
            self.assertEqual(code.read_bytes(), self.raw)
            self.assertEqual(wave, 64)
            self.assertTrue(0 < timeout <= 60)
            listing.write_text("synthetic decoded listing")
            calls.append("decode")

        def run(argv, log, *, timeout):
            self.assertTrue(0 < timeout <= 180)
            log.write_text("synthetic tool output")
            if argv[0] == "spirv-val":
                calls.append("validate")
                if reject:
                    raise RuntimeError("validator rejected")
            else:
                calls.append("translate")
                dest = pathlib.Path(argv[argv.index("--out") + 1])
                listing = pathlib.Path(argv[argv.index("--out") - 1]) / "cs_shader.s"
                dest.mkdir()
                (dest / "cs_shader.spv").write_bytes(self.module)
                meta = dict(self.receipt["metadata"], stage="cs",
                            src_sha256=package.sha(listing), push_constant_bytes=128,
                            float_controls=["shaderSignedZeroInfNanPreserveFloat32",
                                            "shaderDenormPreserveFloat16"])
                (dest / "index.json").write_text(json.dumps({"cs_shader": meta}))

        for reject in (True, False):
            calls.clear()
            with patch.object(package, "export", export), \
                 patch.object(package, "decode_binary", decode), \
                 patch.object(package, "run", run), \
                 patch.object(package.shutil, "which", return_value="/usr/bin/tool"), \
                 patch.object(package.subprocess, "check_output",
                              side_effect=AssertionError("unexpected version probe")):
                options = dict(wave=64, threads=[64, 1, 1], user_sgprs=2,
                               abi="tail", validator=self.validator, deadline=deadline)
                if reject:
                    with self.assertRaisesRegex(RuntimeError, "validator rejected"):
                        package.compile_package(source, self.raw, target, **options)
                    self.assertFalse(target.exists())
                else:
                    receipt = package.compile_package(source, self.raw, target, **options)
                    self.assertEqual(receipt["key"], self.key)
                    self.assertEqual(receipt["module_sha256"], self.receipt["module_sha256"])
                    self.assertEqual((target / "shader.spv").read_bytes(), self.module)
                    self.assertEqual(json.loads((target / "receipt.json").read_text()), receipt)
                self.assertEqual(calls, ["export", "decode", "translate", "validate"])
                self.assertEqual(list(self.root.glob(".wormhole-compile-*")), [])

    def test_deadline_is_bounded_and_expired_deadline_rejected(self):
        with patch.object(package.time, "monotonic", return_value=100):
            self.assertEqual(package.remaining(130, 60), 30)
            self.assertEqual(package.remaining(200, 60), 60)
            self.assertEqual(package.remaining(None, 60), 60)
            with self.assertRaisesRegex(RuntimeError, "deadline exceeded"):
                package.remaining(99, 60)


class ReusableCompilerSource(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = pathlib.Path(temp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.cache = self.root / "cache"
        self.cache.mkdir(mode=0o700)
        subprocess.run(["git", "init", "-q", str(self.repo)], check=True)
        (self.repo / "tools").mkdir()
        for name, data in {"LICENSE": "synthetic license",
                           "tools/rdna2spirv.py": "# synthetic translator",
                           "tools/rdna2_decode.py": "# synthetic decoder",
                           "tools/support.py": "# synthetic helper"}.items():
            (self.repo / name).write_text(data)
        (self.repo / ".gitattributes").write_text(
            "tools/marked.cmd export-subst\ntools/ignored.txt export-ignore\n")
        (self.repo / "tools/marked.cmd").write_bytes(b"commit=$Format:%H$\n")
        (self.repo / "tools/ignored.txt").write_bytes(b"exact ignored blob\n")
        (self.repo / "tools/executable.sh").write_bytes(b"#!/bin/sh\nexit 0\n")
        (self.repo / "tools/executable.sh").chmod(0o755)
        pinned.git(self.repo, "add", ".")
        pinned.git(self.repo, "-c", "user.name=Fixture", "-c",
                   "user.email=fixture@example.invalid", "commit", "-qm", "synthetic compiler")
        pin = pinned.git(self.repo, "rev-parse", "HEAD").decode().strip()
        tree = pinned.git(self.repo, "rev-parse", "HEAD^{tree}").decode().strip()
        translator = pinned.git(self.repo, "rev-parse", "HEAD:tools/rdna2spirv.py").decode().strip()
        for name, value in (("PIN", pin), ("TREE", tree), ("TRANSLATOR", translator)):
            mock = patch.object(pinned, name, value)
            mock.start()
            self.addCleanup(mock.stop)

    def test_raw_export_preserves_attribute_marked_blobs_and_modes(self):
        target, reused = pinned.reusable_export(self.repo, self.cache)
        self.assertFalse(reused)
        self.assertEqual((target / "tools/marked.cmd").read_bytes(), b"commit=$Format:%H$\n")
        self.assertEqual((target / "tools/ignored.txt").read_bytes(), b"exact ignored blob\n")
        self.assertTrue((target / "tools/executable.sh").stat().st_mode & 0o100)
        self.assertFalse((target / "tools/marked.cmd").stat().st_mode & 0o111)
        pinned.verify_source_export(target, pinned.source_inventory(self.repo, None), None)

    def test_cold_export_reuses_one_exact_inventory(self):
        with patch.object(pinned, "source_inventory", wraps=pinned.source_inventory) as inventory:
            target, reused = pinned.reusable_export(self.repo, self.cache)
            self.assertFalse(reused)
            self.assertEqual(inventory.call_count, 1)
            second, reused = pinned.reusable_export(self.repo, self.cache)
            self.assertTrue(reused)
            self.assertEqual(second, target)
            self.assertEqual(inventory.call_count, 2)

    def test_multichunk_verification_preserves_git_blob_identity(self):
        target = self.root / "large-export"
        target.mkdir()
        data = bytes(range(256)) * 8193
        file = target / "LICENSE"
        file.write_bytes(data)
        oid = hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest()
        self.assertEqual(pinned.sha(file), hashlib.sha256(data).hexdigest())
        pinned.verify_source_export(target, {"LICENSE": oid}, None)
        with file.open("r+b") as stream:
            stream.seek(1024*1024+1)
            stream.write(b"X")
        with self.assertRaisesRegex(RuntimeError, "blob mismatch"):
            pinned.verify_source_export(target, {"LICENSE": oid}, None)

    def test_exact_pinned_source_reused_without_reexport(self):
        with patch.object(pinned, "export", wraps=pinned.export) as export:
            target, reused = pinned.reusable_export(self.repo, self.cache)
            self.assertFalse(reused)
            # Working-tree changes are not part of the pinned commit.
            (self.repo / "tools/support.py").write_text("uncommitted change")
            second, reused = pinned.reusable_export(self.repo, self.cache)
            self.assertEqual(second, target)
            self.assertTrue(reused)
            self.assertEqual((target / "tools/support.py").read_text(), "# synthetic helper")
            export.assert_called_once()

    def test_concurrent_first_publication_and_shared_verification(self):
        import concurrent.futures
        import threading
        import time

        def request():
            return pinned.reusable_export(self.repo, self.cache, deadline=time.monotonic()+10)

        with patch.object(pinned, "export", wraps=pinned.export) as export:
            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
                results = list(pool.map(lambda _: request(), range(2)))
            self.assertEqual(results[0][0], results[1][0])
            self.assertEqual(sorted(hit for _, hit in results), [False, True])
            export.assert_called_once()

        # Both callers must enter actual integrity verification together.
        # An exclusive warm lock would prevent the second from reaching
        # the rendezvous and fail the bounded test.
        barrier = threading.Barrier(2, timeout=5)
        verify = pinned.verify_source_export

        def parallel_verify(*args):
            barrier.wait()
            verify(*args)

        with patch.object(pinned, "verify_source_export", side_effect=parallel_verify) as checked:
            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
                results = list(pool.map(lambda _: request(), range(2)))
            self.assertTrue(all(hit for _, hit in results))
            self.assertEqual(checked.call_count, 2)

    def test_contended_package_lock_deadline(self):
        import fcntl
        import time
        lock = self.cache / "contention.lock"
        with lock.open("w+b") as owner, lock.open("r+b") as contender:
            fcntl.flock(owner.fileno(), fcntl.LOCK_EX)
            start = time.monotonic()
            with self.assertRaisesRegex(RuntimeError, "cache lock deadline exceeded"):
                pinned.acquire_cache_lock(contender, fcntl.LOCK_EX, start+0.05)
            self.assertLess(time.monotonic()-start, 2)
            fcntl.flock(owner.fileno(), fcntl.LOCK_UN)
            pinned.acquire_cache_lock(contender, fcntl.LOCK_EX, time.monotonic()+2)

    def test_tampering_missing_extra_and_linked_files_fail_closed(self):
        target, _ = pinned.reusable_export(self.repo, self.cache)
        helper = target / "tools/support.py"
        original = helper.read_bytes()
        helper.write_bytes(b"modified")
        with self.assertRaisesRegex(RuntimeError, "blob mismatch"):
            pinned.reusable_export(self.repo, self.cache)
        helper.unlink()
        with self.assertRaisesRegex(RuntimeError, "inventory mismatch"):
            pinned.reusable_export(self.repo, self.cache)
        helper.write_bytes(original)
        extra = target / "tools/extra.py"
        extra.write_text("extra")
        with self.assertRaisesRegex(RuntimeError, "unexpected compiler file"):
            pinned.reusable_export(self.repo, self.cache)
        extra.unlink()
        helper.unlink()
        helper.symlink_to(self.repo / "tools/support.py")
        with self.assertRaisesRegex(RuntimeError, "unexpected compiler file"):
            pinned.reusable_export(self.repo, self.cache)

    def test_unexpected_tree_and_expired_deadline_rejected(self):
        with patch.object(pinned, "TREE", "0" * 40):
            with self.assertRaisesRegex(RuntimeError, "tree mismatch"):
                pinned.reusable_export(self.repo, self.cache)
        with self.assertRaisesRegex(RuntimeError, "deadline exceeded"):
            pinned.reusable_export(self.repo, self.cache,
                                   deadline=package.time.monotonic() - 1)
        self.assertFalse(any(p.is_dir() for p in self.cache.iterdir()))


if __name__ == "__main__":
    unittest.main()
