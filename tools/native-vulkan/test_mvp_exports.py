#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import pathlib
import tempfile
from unittest.mock import patch
import struct
import unittest
from check_mvp_exports import EXPECTED, RETAIL_ABI, exports, verify

def fixture():
    b = bytearray(0x600)
    b[:2] = b"MZ"
    struct.pack_into("<I", b, 60, 0x80)
    b[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", b, 0x84, 0x8664, 1, 0, 0, 0, 240, 0x2000)
    opt = 0x98
    struct.pack_into("<H", b, opt, 0x20b)
    struct.pack_into("<III", b, opt+108, 16, 0x1000, 0x1e0)
    section = opt+240
    b[section:section+6] = b".edata"
    struct.pack_into("<IIII", b, section+8, 0x400, 0x1000, 0x400, 0x200)
    struct.pack_into("<IIHHIIIIIII", b, 0x200, 0, 0, 0, 0, 0, 2, 15, 6,
                     0x1040, 0x1080, 0x10a0)
    for i, ordinal in enumerate(EXPECTED.values()):
        struct.pack_into("<I", b, 0x240+4*(ordinal-2), 0x1200+i)
    positions = (0x2b0,0x2e0,0x310,0x340,0x370,0x3a0)
    struct.pack_into("<6I", b, 0x280, *(pos+0xe00 for pos in positions))
    struct.pack_into("<6H", b, 0x2a0, *(n-2 for n in EXPECTED.values()))
    for name, pos in zip(EXPECTED, positions):
        raw = name.encode() + b"\0"
        b[pos:pos+len(raw)] = raw
    return b

class Exports(unittest.TestCase):
    def test_versioned_bvh_contract(self):
        with tempfile.TemporaryDirectory() as tmp:
            provider = pathlib.Path(tmp) / "provider.dll"
            provider.write_bytes(fixture())
            self.assertEqual(verify(provider), EXPECTED)
            with self.assertRaises(ValueError):
                verify(provider, abi=RETAIL_ABI)
            for ordinal in (4095, 4096):
                found = {**EXPECTED, "WhNativeBvhPrebuild": ordinal}
                with patch("check_mvp_exports.exports", return_value=found):
                    with self.assertRaises(ValueError):
                        verify(provider)
                    if ordinal == 4096:
                        self.assertEqual(verify(provider, abi=RETAIL_ABI), found)
                    else:
                        with self.assertRaises(ValueError):
                            verify(provider, abi=RETAIL_ABI)

    def test_sparse_reference_control_ordinals(self):
        b = fixture()
        b.extend(bytes(0x5000-len(b)))
        section=0x98+240
        struct.pack_into("<IIII",b,section+8,0x4e00,0x1000,0x4e00,0x200)
        # EAT at RVA 0x1400; move the final named export to ordinal 4102.
        struct.pack_into("<I",b,0x200+20,4102)
        struct.pack_into("<I",b,0x200+28,0x1400)
        b[0x600:0x600+60]=b[0x240:0x240+60]
        last=list(EXPECTED)[-1]
        old=EXPECTED[last]-2
        value,=struct.unpack_from("<I",b,0x600+4*old)
        struct.pack_into("<I",b,0x600+4*old,0)
        struct.pack_into("<I",b,0x600+4*4100,value)
        struct.pack_into("<H",b,0x2a0+2*5,4100)
        self.assertEqual(exports(b,reference=True),{**EXPECTED,last:4102})
        with self.assertRaisesRegex(ValueError,"export count"):
            exports(b)
        struct.pack_into("<I",b,0x200+20,8193)
        with self.assertRaisesRegex(ValueError,"export count"):
            exports(b,reference=True)

    def test_exact(self):
        self.assertEqual(exports(fixture()), EXPECTED)

    def test_forwarder(self):
        b = fixture()
        struct.pack_into("<I", b, 0x240, 0x10b0)
        with self.assertRaisesRegex(ValueError, "forwarded"):
            exports(b)

    def test_reference_forwarder_metadata_only(self):
        b = fixture()
        struct.pack_into("<I", b, 0x240, 0x11d0)
        name = b"other.Create\\0".replace(b"\\0", b"\0")
        b[0x3d0:0x3d0+len(name)] = name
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
        struct.pack_into("<H", b, 0x2a2, 0)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            exports(b)

    def test_truncated(self):
        with self.assertRaises(ValueError):
            exports(fixture()[:0x400])

if __name__ == "__main__":
    unittest.main()
