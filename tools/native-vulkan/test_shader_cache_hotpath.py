#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Portable warm-cache controls; no real translator or GPU required."""
import contextlib
import hashlib
import io
import json
import pathlib
import tempfile
import unittest
from unittest.mock import patch

import compile_rdna2 as package
import compile_runtime_compute as bridge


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
        def cache(raw, software, temporary, source, sgprs):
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


if __name__ == "__main__":
    unittest.main()
