#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import struct
import unittest
from audit_mvp_imports import imports
from test_mvp_exports import fixture

def module():
    b=fixture()
    opt=0x98
    struct.pack_into("<II",b,opt+112+8,0x1000,40)
    struct.pack_into("<II",b,opt+112+13*8,0x1040,64)
    b[0x200:0x280]=bytes(128)
    struct.pack_into("<5I",b,0x200,0x1100,0,0,0x10a0,0x1100)
    struct.pack_into("<8I",b,0x240,1,0x10c0,0,0x1140,0x1140,0,0,0)
    b[0x2a0:0x2a0+13]=b"d3d12_xs.dll\0"
    b[0x2c0:0x2c0+9]=b"xmem.dll\0"
    struct.pack_into("<3Q",b,0x300,0x1180,(1<<63)|13,0)
    struct.pack_into("<2Q",b,0x340,0x11c0,0)
    b[0x380:0x3a0]=bytes(32)
    b[0x382:0x382+22]=b"D3D12XboxCreateDevice\0"
    b[0x3c0:0x3e0]=bytes(32)
    b[0x3c2:0x3c2+17]=b"AcquirePhysical\0\0"
    return b

class Imports(unittest.TestCase):
    def test_normal_and_delay(self):
        self.assertEqual(imports(module()),[
            {"dll":"d3d12_xs.dll","delay":False,"name":"D3D12XboxCreateDevice"},
            {"dll":"d3d12_xs.dll","delay":False,"ordinal":13},
            {"dll":"xmem.dll","delay":True,"name":"AcquirePhysical"}])
    def test_bad_ordinal(self):
        b=module()
        struct.pack_into("<Q",b,0x308,(1<<63)|(1<<32)|13)
        with self.assertRaisesRegex(ValueError,"invalid ordinal"):
            imports(b)
    def test_bad_delay_attributes(self):
        b=module()
        struct.pack_into("<I",b,0x240,0)
        with self.assertRaisesRegex(ValueError,"non-RVA"):
            imports(b)
    def test_bad_directory(self):
        b=module()
        struct.pack_into("<I",b,0x98+112+8+4,20)
        with self.assertRaisesRegex(ValueError,"unterminated import descriptor"):
            imports(b)

if __name__=="__main__":
    unittest.main()
