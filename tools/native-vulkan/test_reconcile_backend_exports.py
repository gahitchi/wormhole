#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import pathlib
import tempfile
import unittest
from reconcile_backend_exports import compare, inventory
from test_mvp_exports import fixture
from check_mvp_exports import EXPECTED

class BackendExportReconciliation(unittest.TestCase):
    def test_exact_is_not_execution(self):
        r = compare({"A": 1}, {"A": 1})
        self.assertTrue(r["identical_named_export_map"])
        self.assertTrue(r["reference_names_and_ordinals_covered"])
        self.assertFalse(r["signature_verified"])
        self.assertFalse(r["backend_equivalence_verified"])
        self.assertFalse(r["title_execution_authorized"])

    def test_missing_extra_moved_and_collision(self):
        r = compare({"A": 1, "B": 2, "C": 3},
                    {"A": 1, "B": 4, "D": 3})
        self.assertEqual(r["matching_name_and_ordinal"], ["A"])
        self.assertEqual(r["reference_only"], {"C": 3})
        self.assertEqual(r["native_only"], {"D": 3})
        self.assertEqual(r["ordinal_mismatches"], {"B": {"reference": 2, "native": 4}})
        self.assertEqual(r["ordinal_alias_conflicts"],
                         [{"ordinal": 3, "reference": ["C"], "native": ["D"]}])
        self.assertFalse(r["reference_names_and_ordinals_covered"])

    def test_native_extension_and_forwarder(self):
        r = compare({"A": 1}, {"A": 1, "X": 4096}, {"A": "other.A"})
        self.assertTrue(r["reference_names_and_ordinals_covered"])
        self.assertFalse(r["identical_named_export_map"])
        self.assertEqual(r["forwarded_names"], ["A"])
        self.assertEqual(r["native_only"], {"X": 4096})

    def test_real_parser_on_synthetic_pe(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = pathlib.Path(tmp) / "provider.dll"
            p.write_bytes(fixture())
            names, forwarders, digest = inventory(p)
            self.assertEqual(names, EXPECTED)
            self.assertEqual(forwarders, {})
            self.assertEqual(len(digest), 64)
            link = p.with_name("link.dll")
            link.symlink_to(p)
            with self.assertRaises(ValueError):
                inventory(link)
            p.write_bytes(b"MZ")
            with self.assertRaises(ValueError):
                inventory(p)

if __name__ == "__main__":
    unittest.main()
