#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Synthetic test of private host/guest capture directory wiring."""
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from observe_v07_general_engine import capture_environment

class CaptureEnvironmentTest(unittest.TestCase):
    def test_guest_and_host_are_separate(self):
        with tempfile.TemporaryDirectory() as root:
            title=Path(root)/"title"
            title.mkdir()
            execution=title/"execution"
            captured=[]
            old=SimpleNamespace(sup=SimpleNamespace(run_peer=lambda *a:captured.append(a[4])))
            source="old.sup.run_peer(None,None,None,execution,{'KEEP':'1'})"
            exec(capture_environment(source),{"old":old,"execution":execution,"Path":Path})
            self.assertEqual(len(captured),1)
            env=captured[0]
            host=title/"private-pipeline-captures"
            guest=title/"private-guest-pipeline-captures"
            self.assertEqual(env["WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR"],str(host))
            expected="Z:"+str(guest).replace("/",chr(92))
            self.assertEqual(env["WORMHOLE_NATIVE_RASTER_CAPTURE_DIR"],expected)
            self.assertEqual(env["WORMHOLE_NATIVE_COMPUTE_CAPTURE_DIR"],expected)
            self.assertTrue(host.is_dir() and guest.is_dir())
            self.assertEqual(host.stat().st_mode & 0o777,0o700)
            self.assertEqual(guest.stat().st_mode & 0o777,0o700)
            self.assertEqual(env["KEEP"],"1")

if __name__=="__main__":
    unittest.main()
