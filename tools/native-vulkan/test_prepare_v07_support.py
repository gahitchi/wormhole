#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Support composition controls without real provider binaries."""
import hashlib
import pathlib
import tempfile
import unittest
from unittest.mock import patch
import prepare_v07_support as support

class SupportTests(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=pathlib.Path(tmp.name)
        self.dll=self.root/"sub"/"Example.dll"
        self.dll.parent.mkdir()
        self.dll.write_bytes(b"synthetic provider")
        self.expected=hashlib.sha256(self.dll.read_bytes()).hexdigest()
        p=patch.object(support,"SUPPORT",{"example.dll":("sub/Example.dll",self.expected)})
        p.start();self.addCleanup(p.stop)

    def test_exact_support(self):
        with patch.object(support,"exports",return_value={"Function":1}):
            records,maps,hashes=support.select_support(self.root,[])
        self.assertEqual(records[0]["name"],"example.dll")
        self.assertEqual(records[0]["source"],str(self.dll))
        self.assertEqual(records[0]["kind"],"provider")
        self.assertEqual(maps,{"example.dll":{"Function":1}})
        self.assertEqual(hashes,{"example.dll":self.expected})

    def test_changed_binary(self):
        self.dll.write_bytes(b"changed")
        with self.assertRaisesRegex(RuntimeError,"receipt identity mismatch"):
            support.select_support(self.root,[])

    def test_case_collision(self):
        with self.assertRaisesRegex(RuntimeError,"collides"):
            support.select_support(self.root,[{"name":"EXAMPLE.DLL"}])

    def test_symlink_rejected(self):
        p=self.dll.with_name("Original.dll");self.dll.rename(p);self.dll.symlink_to(p)
        with self.assertRaisesRegex(RuntimeError,"symlinked"):
            support.select_support(self.root,[])

if __name__=="__main__":
    unittest.main()
