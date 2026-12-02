#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent integrated preflight boundary tests."""
import json
from pathlib import Path
import tempfile
import unittest
import prepare_v07_integrated as integrated

class IntegratedPreflight(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.providers = self.root/"providers"
        self.providers.mkdir()
        for name in ("d3d12_xs.dll","xmem.dll"):
            (self.providers/name).write_bytes(b"synthetic")
        self.records = [{"name":name,"kind":"provider","source":"/prior/"+name}
                        for name in ("d3d12_xs.dll","xmem.dll")]
        self.records.append({"name":"example.exe","kind":"file","source":"/prior/example.exe"})

    def test_only_core_providers_change(self):
        result = integrated.replace_providers(self.records,self.providers)
        self.assertEqual(result[-1],self.records[-1])
        for record in result[:2]:
            self.assertEqual(record["source"],str(self.providers/record["name"]))
        self.assertEqual(self.records[0]["source"],"/prior/d3d12_xs.dll")

    def test_missing_provider(self):
        with self.assertRaisesRegex(RuntimeError,"incomplete core"):
            integrated.replace_providers(self.records[1:],self.providers)

    def test_wrong_kind(self):
        self.records[0]["kind"]="file"
        with self.assertRaisesRegex(RuntimeError,"unexpected core"):
            integrated.replace_providers(self.records,self.providers)

    def test_unqualified_bundle(self):
        (self.root/"summary.json").write_text(json.dumps({"passed":True}))
        with self.assertRaisesRegex(RuntimeError,"acceptance summary"):
            integrated.verify_optimized(self.root)

if __name__ == "__main__":
    unittest.main()
