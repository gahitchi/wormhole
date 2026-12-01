# SPDX-License-Identifier: GPL-3.0-only
import tempfile
from pathlib import Path
import unittest
from run import parse_foundation, parse_title_events

GOOD = ("selected=fixture queue_family=0\n"
        "FOUNDATION PASS scope=synthetic readback_bytes=768 commands=6 logical_bytes=768 "
        "physical_allocation_bytes=2048 pipeline_builds=3 elapsed_ns=100 validation_errors=0\n")

class ReceiptTests(unittest.TestCase):
    def read(self, text, parser):
        with tempfile.TemporaryDirectory() as directory:
            p = Path(directory) / "run.log"
            p.write_text(text, encoding="utf-8")
            return parser(p)

    def test_synthetic(self):
        self.assertEqual(self.read(GOOD, parse_foundation)["pipeline_builds"], 3)
        for bad in (GOOD + GOOD, GOOD.replace("validation_errors=0", "validation_errors=1"),
                    GOOD.replace("scope=synthetic", "scope=title"),
                    GOOD.replace("elapsed_ns=100", "elapsed_ns=0")):
            with self.assertRaises(ValueError):
                self.read(bad, parse_foundation)

    def test_title_scope(self):
        self.assertEqual(self.read(GOOD, parse_title_events), [])
        a = "WORMHOLE_NATIVE_EVENT backend=vulkan stage=adapter_attached\n"
        b = "WORMHOLE_NATIVE_EVENT backend=vulkan stage=device_ready\n"
        self.assertEqual(self.read(a + b, parse_title_events), ["adapter_attached", "device_ready"])
        with self.assertRaises(ValueError):
            self.read(b + a, parse_title_events)

if __name__ == "__main__":
    unittest.main()
