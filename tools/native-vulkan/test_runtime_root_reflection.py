#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Unit controls for the pinned compiler's legacy root metadata."""
import hashlib
import unittest
from compile_runtime_compute import validate_root_reads

class Reflection(unittest.TestCase):
    def setUp(self):
        self.raw = bytes([1, 2, 3, 4])
        self.listing = b"\tv_mov_b32 v2, s4 ; encoding: [0x01,0x02,0x03,0x04]\n"
        self.meta = {"src_sha256": hashlib.sha256(self.listing).hexdigest(),
                     "user_sgpr_reads": [{"sgpr":4,"kind":"const32"}]}
        self.kinds = "----clh"

    def check(self):
        validate_root_reads(self.meta, self.kinds, self.listing, self.raw)

    def test_legacy_and_explicit(self):
        self.check()
        self.meta["uses_code_base"] = False
        self.check()

    def test_decoder_encoding_suffixes(self):
        for suffix in (b"_e32", b"_e64"):
            self.listing = b"\tv_mov_b32" + suffix + b" v2, s4 ; encoding: [0x01,0x02,0x03,0x04]\n"
            self.meta["src_sha256"] = hashlib.sha256(self.listing).hexdigest()
            self.check()
        for opcode in (b"s_getpc_b64_e32", b"v_mov_b32_dpp", b"v_mov_b32_e32_e64"):
            self.listing = b"\t" + opcode + b" v2, s4 ; encoding: [0x01,0x02,0x03,0x04]\n"
            self.meta["src_sha256"] = hashlib.sha256(self.listing).hexdigest()
            with self.assertRaises(RuntimeError): self.check()

    def test_explicit_codebase(self):
        self.meta["uses_code_base"] = True
        with self.assertRaises(RuntimeError): self.check()

    def test_unknown_opcode(self):
        self.listing = self.listing.replace(b"v_mov_b32", b"s_getpc_b64")
        self.meta["src_sha256"] = hashlib.sha256(self.listing).hexdigest()
        with self.assertRaises(RuntimeError): self.check()

    def test_extent_and_identity(self):
        self.raw += b"xxxx"
        with self.assertRaises(RuntimeError): self.check()
        self.raw = self.raw[:4]
        self.meta["src_sha256"] = "0"*64
        with self.assertRaises(RuntimeError): self.check()

    def test_root_prefix_and_pair(self):
        self.meta["user_sgpr_reads"] = [{"sgpr":0,"kind":"const32"}]
        with self.assertRaises(RuntimeError): self.check()
        self.meta["user_sgpr_reads"] = [{"sgpr":5,"kind":"ptr64_lo","pair":[5,6]}]
        self.check()
        self.meta["user_sgpr_reads"][0]["pair"] = [5,7]
        with self.assertRaises(RuntimeError): self.check()
        del self.meta["user_sgpr_reads"][0]["pair"]
        with self.assertRaises(RuntimeError): self.check()

if __name__ == "__main__":
    unittest.main()
