#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Regression for Wine loader diagnostics, including run 46830201245."""
import unittest
from pathlib import Path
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


if __name__ == "__main__":
    unittest.main()
