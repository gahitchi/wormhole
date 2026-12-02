#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Regression for Wine loader diagnostics, including run 46830201245."""
import unittest
import tempfile
from unittest.mock import patch
from pathlib import Path
import qualify_wine as qualify
from qualify_wine import verify_native_load

DLL = Path("/home/runner/work/_temp/runtime-gnu-dll/xgameruntime.dll")
ESCAPED = r'0024:trace:loaddll:build_module Loaded L"Z:\\home\\runner\\work\\_temp\\runtime-gnu-dll\\xgameruntime.dll" at 00006FFFFA970000: native'
LITERAL = ESCAPED.replace("\\\\", "\\")


class NativeLoadTests(unittest.TestCase):
    def test_observed_wine_trace(self):
        self.assertIn("runtime-gnu-dll", verify_native_load([ESCAPED], DLL))
        self.assertIn("runtime-gnu-dll", verify_native_load([LITERAL], DLL))

    def test_reject_other_path(self):
        with self.assertRaisesRegex(ValueError, "mismatch"):
            verify_native_load([ESCAPED.replace("runtime-gnu-dll", "other")], DLL)

    def test_reject_builtin(self):
        with self.assertRaisesRegex(ValueError, "mismatch"):
            verify_native_load([ESCAPED.replace(": native", ": builtin")], DLL)

    def test_reject_duplicate_and_missing_load(self):
        for lines in ([], [ESCAPED, LITERAL]):
            with self.assertRaisesRegex(ValueError, "exactly one"):
                verify_native_load(lines, DLL)


class SharedPreparationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.out = Path(self.temp.name)
        self.source = self.out / "source"
        self.source.mkdir()
        self.revision = "a" * 40
        self.patch_bytes = b"reviewed patch"
        self.control_bytes = b"reviewed control"
        self.changed = ("\0".join(qualify.prepare.FINAL) + "\0").encode()

    def test_exact_pins_and_changed_inventory(self):
        with patch.object(qualify.prepare, "git",
                          side_effect=[self.patch_bytes, self.control_bytes, b"", b"", b"", self.changed]) as git, \
             patch.object(qualify.prepare, "blob",
                          side_effect=[qualify.SHARED_PATCH, qualify.SHARED_CONTROL]), \
             patch.object(qualify.prepare, "verify_files") as verify:
            expected, control = qualify.prepare_shared(self.source, self.revision, self.out)
        self.assertEqual(expected["runtime/xgameruntime/src/queue.rs"], qualify.SHARED_QUEUE)
        self.assertEqual(control.read_bytes(), self.control_bytes)
        self.assertEqual(verify.call_count, 2)
        self.assertEqual(git.call_args_list[2].kwargs["data"], self.patch_bytes)
        self.assertEqual(git.call_args_list[3].kwargs["data"], self.patch_bytes)

    def test_mutated_patch_or_control_refused_before_apply(self):
        for pins in (["bad", qualify.SHARED_CONTROL], [qualify.SHARED_PATCH, "bad"]):
            with patch.object(qualify.prepare, "git",
                              side_effect=[self.patch_bytes, self.control_bytes]) as git, \
                 patch.object(qualify.prepare, "blob", side_effect=pins), \
                 patch.object(qualify.prepare, "verify_files") as verify:
                with self.assertRaisesRegex(ValueError, "identity mismatch"):
                    qualify.prepare_shared(self.source, self.revision, self.out)
                self.assertEqual(git.call_count, 2)
                verify.assert_not_called()
        self.assertFalse((self.out / "shared-ports-control.cpp").exists())

    def test_unexpected_changed_file_refused(self):
        with patch.object(qualify.prepare, "git",
                          side_effect=[self.patch_bytes, self.control_bytes, b"", b"", b"", self.changed + b"unexpected\0"]), \
             patch.object(qualify.prepare, "blob",
                          side_effect=[qualify.SHARED_PATCH, qualify.SHARED_CONTROL]), \
             patch.object(qualify.prepare, "verify_files"):
            with self.assertRaisesRegex(ValueError, "changed source inventory"):
                qualify.prepare_shared(self.source, self.revision, self.out)
        self.assertFalse((self.out / "shared-ports-control.cpp").exists())


if __name__ == "__main__":
    unittest.main()
