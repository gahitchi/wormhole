# SPDX-License-Identifier: GPL-3.0-only
import struct
import unittest
from inspect_pe_data_refs import scan_values

class DataReferences(unittest.TestCase):
    def test_va_rva_and_bounds(self):
        base=0x140000000
        target=base+0x1234
        data=bytearray(96)
        struct.pack_into("<Q",data,8,target)
        struct.pack_into("<Q",data,17,target)
        struct.pack_into("<I",data,36,0x1234)
        struct.pack_into("<I",data,76,0x1234)
        sections={b".rdata":(base+0x2000,0,32),b".data":(base+0x3000,32,32)}
        rows=scan_values(data,sections,base,[target],8)
        self.assertEqual(rows[0][3:5],(2,[(base+0x2008,True),(base+0x2011,False)]))
        self.assertEqual(rows[3][3:5],(1,[(base+0x3004,True)]))
        self.assertEqual(scan_values(data,sections,base,[target],1)[0][3],2)
        self.assertEqual(len(scan_values(data,sections,base,[target],1)[0][4]),1)
        with self.assertRaises(ValueError):
            scan_values(data,sections,base,[base-1],8)

if __name__=="__main__":
    unittest.main()
