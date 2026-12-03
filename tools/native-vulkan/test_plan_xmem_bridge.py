# SPDX-License-Identifier: GPL-3.0-only
import unittest
from plan_xmem_bridge import plan,verify_map,EXTENSIONS

class ExportPlanTests(unittest.TestCase):
    def setUp(self):
        self.mapping={"XMemVirtualAlloc":35,"XMemFree":12,"TuxBoxAcquirePhysicalAccess":37}
    def test_exact(self):
        p=plan(self.mapping)
        self.assertFalse(p["production_authorized"])
        self.assertFalse(p["mutation_coverage_verified"])
        self.assertEqual(p["original_exports"],3)
        rows={r["name"]:r for r in p["entries"]}
        self.assertEqual(rows["XMemVirtualAlloc"]["kind"],"reviewed_wrapper")
        self.assertEqual(rows["XMemFree"]["target"],"wh_actual_xmem.XMemFree")
        self.assertEqual(rows["XMemFree"]["ordinal"],12)
        verify_map(self.mapping,{**self.mapping,**EXTENSIONS})
    def test_fail_closed(self):
        for extra in ({"alias":12},{"name":4096},{"bad name":22},
                      {"WormholeAcquireVirtualDwordLeaseV1":42},{"invalid":0}):
            with self.subTest(extra=extra),self.assertRaises(ValueError):
                plan({**self.mapping,**extra})
        with self.assertRaises(ValueError):
            plan({**self.mapping,"XMemVirtualAlloc":31})
    def test_candidate_changed(self):
        for candidate in (self.mapping,{**self.mapping,**EXTENSIONS,"XMemFree":13},
                          {**self.mapping,**EXTENSIONS,"Extra":9000}):
            with self.assertRaises(ValueError):
                verify_map(self.mapping,candidate)

if __name__=="__main__":
    unittest.main()
