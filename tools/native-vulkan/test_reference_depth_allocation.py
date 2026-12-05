# SPDX-License-Identifier: GPL-3.0-only
import unittest
from qualify_reference_depth_allocation import rows_from_log

class ReferenceAllocationTests(unittest.TestCase):
    def test_exact_extent_and_rejection_are_distinct(self):
        rows=rows_from_log([
            "V07 SLOT25_REFERENCE_ROW format=19 flags=80300006 width=2560 height=1440 bytes=31457280 alignment=65536 result=extent",
            "V07 SLOT25_REFERENCE_ROW format=19 flags=00000006 width=17 height=9 bytes=18446744073709551615 alignment=0 result=rejected"])
        self.assertEqual(rows[0]["bytes"],31457280)
        self.assertEqual(rows[1]["result"],"rejected")
    def test_invalid_or_duplicate_result(self):
        row="V07 SLOT25_REFERENCE_ROW format=19 flags=80300006 width=2560 height=1440 bytes=3 alignment=65536 result=extent"
        with self.assertRaises(RuntimeError): rows_from_log([row])
        valid=row.replace("bytes=3 ","bytes=65536 ")
        with self.assertRaises(RuntimeError): rows_from_log([valid,valid])
    def test_partial_log_is_not_fabricated(self):
        self.assertEqual(rows_from_log(["V07 SLOT25_REFERENCE_BEGIN format=19 flags=80300006 width=2560 height=1440"]),[])

if __name__=="__main__": unittest.main()
