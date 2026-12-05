# SPDX-License-Identifier: GPL-3.0-only
"""Retained peer-evidence controls from the live descriptor branch."""
import pathlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import test_pe_rpc as rpc

class PeerEvidenceTests(unittest.TestCase):
    def test_timeout_keeps_partial_guest_stdout_and_stderr(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            log = root / "guest.log"
            timeout = subprocess.TimeoutExpired(["wine", "guest.exe"], 30,
                                                output=b"guest began\n",
                                                stderr=b"guest diagnostic\xff\n")
            with patch.object(rpc.subprocess, "run", side_effect=timeout), patch("builtins.print"):
                with self.assertRaises(subprocess.TimeoutExpired):
                    rpc.run_guest(["wine", "guest.exe"], {}, root, 30, log)
            self.assertEqual(log.read_text(), "guest began\nguest diagnostic\ufffd\n")

    def test_success_and_failure_exit_output_retained(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            log = root / "guest.log"
            for status in (0, 7):
                result = subprocess.CompletedProcess(["wine", "guest.exe"], status,
                                                     "stdout\n", "stderr\n")
                with patch.object(rpc.subprocess, "run", return_value=result), patch("builtins.print"):
                    self.assertEqual(rpc.run_guest(["wine", "guest.exe"], {}, root, 30, log),
                                     result)
                self.assertEqual(log.read_text(), "stdout\nstderr\n")

    def test_required_evidence_is_not_an_assertion(self):
        with self.assertRaisesRegex(RuntimeError, "missing"):
            rpc.require(False, "missing")


if __name__ == "__main__":
    unittest.main()
