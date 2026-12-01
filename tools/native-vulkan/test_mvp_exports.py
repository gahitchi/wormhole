#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import struct
import unittest
from check_mvp_exports import EXPECTED, exports

def fixture():
    b = bytearray(0x600)
    b[:2] = b"MZ"
    struct.pack_into("<I", b, 60, 0x80)
    b[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", b, 0x84, 0x8664, 1, 0, 0, 0, 240, 0x2000)
    opt = 0x98
    struct.pack_into("<H", b, opt, 0x20b)
    struct.pack_into("<III", b, opt+108, 16, 0x1000, 0x100)
    section = opt+240
    b[section:section+6] = b".edata"
    struct.pack_into("<IIII", b, section+8, 0x400, 0x1000, 0x400, 0x200)
    struct.pack_into("<IIHHIIIIIII", b, 0x200, 0, 0, 0, 0, 0, 13, 4, 3,
                     0x1040, 0x1050, 0x1060)
    struct.pack_into("<4I", b, 0x240, 0x1200, 0, 0x1201, 0x1202)
    struct.pack_into("<3I", b, 0x250, 0x1070, 0x10a0, 0x10d0)
    struct.pack_into("<3H", b, 0x260, 0, 2, 3)
    for name, pos in zip(EXPECTED, (0x270, 0x2a0, 0x2d0)):
        raw = name.encode() + b"\0"
        b[pos:pos+len(raw)] = raw
    return b

class Exports(unittest.TestCase):
    def test_exact(self):
        self.assertEqual(exports(fixture()), EXPECTED)

    def test_forwarder(self):
        b = fixture()
        struct.pack_into("<I", b, 0x240, 0x1070)
        with self.assertRaisesRegex(ValueError, "forwarded"):
            exports(b)

    def test_reference_forwarder_metadata_only(self):
        b = fixture()
        struct.pack_into("<I", b, 0x240, 0x10f0)
        name = b"other.Create\\0".replace(b"\\0", b"\0")
        b[0x2f0:0x2f0+len(name)] = name
        self.assertEqual(exports(b, reference=True), EXPECTED)
        with self.assertRaisesRegex(ValueError, "forwarded"):
            exports(b)

    def test_ordinal_only(self):
        b = fixture()
        struct.pack_into("<I", b, 0x244, 0x1203)
        with self.assertRaisesRegex(ValueError, "ordinal-only"):
            exports(b)

    def test_duplicate(self):
        b = fixture()
        struct.pack_into("<H", b, 0x262, 0)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            exports(b)

    def test_truncated(self):
        with self.assertRaises(ValueError):
            exports(fixture()[:0x400])

if __name__ == "__main__":
    unittest.main()
