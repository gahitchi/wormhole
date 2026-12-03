#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import unittest
from audit_runtime_import_binding import classify,NAME

class BindingTests(unittest.TestCase):
    def test_named_and_ordinal_are_distinct(self):
        c=classify([{"dll":NAME,"name":"QueryApiImpl","delay":False},
                    {"dll":NAME,"ordinal":3,"delay":True}])
        self.assertEqual(c["named_inventory_matches"],1)
        self.assertEqual(c["ordinal_semantic_mismatches"],1)
        self.assertEqual(c["delay_imports"],1)
        self.assertEqual(c["normal_imports"],1)

    def test_all_reviewed_ordinals_differ(self):
        c=classify([{"dll":NAME,"ordinal":i,"delay":False} for i in range(1,6)])
        self.assertEqual(c["ordinal_semantic_mismatches"],5)
        self.assertEqual(c["ordinal_inventory_matches"],0)

    def test_unknown_is_not_compatible(self):
        c=classify([{"dll":NAME,"ordinal":99,"delay":False},
                    {"dll":NAME,"name":"Unknown","delay":False},
                    {"dll":"other.dll","ordinal":3,"delay":False}])
        self.assertEqual(c["unreviewed_ordinal_imports"],1)
        self.assertEqual(c["unreviewed_named_imports"],1)
        self.assertEqual(c["normal_imports"],2)
        self.assertEqual(c["named_inventory_matches"],0)

    def test_no_static_import_is_not_proof_of_dynamic_compatibility(self):
        self.assertFalse(classify([]))

if __name__=="__main__": unittest.main()
