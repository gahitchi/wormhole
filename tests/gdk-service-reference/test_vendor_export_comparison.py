#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import unittest
from vendor_export_comparison import compare,REVIEWED

class Comparison(unittest.TestCase):
    def test_exact_exports_do_not_establish_abi(self):
        r=compare(dict(REVIEWED))
        self.assertTrue(r["required_names_present"])
        self.assertTrue(r["required_ordinals_match"])
        self.assertFalse(r["console_abi_verified"])
        self.assertFalse(r["title_provider_admitted"])
    def test_missing_and_changed_ordinal(self):
        found=dict(REVIEWED)
        del found["XErrorReport"]
        found["InitializeApiImpl"]=42
        r=compare(found)
        self.assertFalse(r["required_names_present"])
        self.assertFalse(r["required_ordinals_match"])
        self.assertEqual(r["missing_reviewed_names"],["XErrorReport"])
        self.assertEqual(r["ordinal_mismatches"],[{"name":"InitializeApiImpl","reviewed":1,"vendor":42}])
    def test_extra_names_do_not_fail_required_inventory(self):
        r=compare(dict(REVIEWED,Other=99))
        self.assertTrue(r["required_ordinals_match"])
        self.assertEqual(r["vendor_named_export_count"],6)
        self.assertFalse(r["title_provider_admitted"])

if __name__=="__main__":unittest.main()
