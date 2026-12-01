#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Scoped runtime control input and environment tests."""
import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import v07_runtime_control as control

class RuntimeControl(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=Path(tmp.name)
        self.dll=self.root/control.NAME
        self.dll.write_bytes(b"synthetic PE")
        self.log=self.root/"runtime-control.log"
        self.log.write_text('015c:trace:loaddll:build_module Loaded L"Z:\\local\\xgameruntime.dll" at 00006FA881FA0000: native\n'+control.MARKER+"\n")
        for key,value in (
            ("SHA256",hashlib.sha256(self.dll.read_bytes()).hexdigest()),
            ("exports",None),("imports",None)):
            if key=="SHA256":p=patch.object(control,key,value)
            elif key=="exports":p=patch.object(control,key,return_value=control.EXPORTS)
            else:p=patch.object(control,key,return_value=[{"dll":x} for x in control.DEPENDENCIES])
            p.start();self.addCleanup(p.stop)

    def test_select_qualified_binary(self):
        r=control.select(self.root,[])
        self.assertEqual(r["name"],control.NAME)
        self.assertEqual(r["source"],str(self.dll))
        self.assertEqual(r["kind"],"provider")

    def test_wrong_hash(self):
        self.dll.write_bytes(b"changed")
        with self.assertRaisesRegex(RuntimeError,"identity mismatch"):
            control.select(self.root,[])

    def test_existing_runtime_collision(self):
        with self.assertRaisesRegex(RuntimeError,"collision"):
            control.select(self.root,[{"name":"XGameRuntime.dll"}])

    def test_missing_control_marker(self):
        self.log.write_text("unqualified\n")
        with self.assertRaisesRegex(RuntimeError,"control marker"):
            control.select(self.root,[])

    def test_missing_native_load(self):
        self.log.write_text(control.MARKER+"\n")
        with self.assertRaisesRegex(RuntimeError,"native load evidence"):
            control.select(self.root,[])

    def test_services_disabled(self):
        env={"WINEDLLOVERRIDES":"d3d12_xs=n;xmem=n;d3d12=b",
             "TUXBOX_RUNTIME_SERVICES":"XUser","TUXBOX_RUNTIME_PROBE":"1"}
        control.configure(env,True)
        self.assertEqual(env["WINEDLLOVERRIDES"],"d3d12_xs=n;xmem=n;d3d12=b;xgameruntime=n")
        self.assertEqual(env["TUXBOX_RUNTIME_SERVICES"],"0")
        self.assertEqual(env["TUXBOX_RUNTIME_PROBE"],"0")

    def test_optional_selection(self):
        env={"WINEDLLOVERRIDES":"d3d12_xs=n"}
        control.configure(env,False)
        self.assertEqual(env["WINEDLLOVERRIDES"],"d3d12_xs=n")
        self.assertEqual(env["TUXBOX_RUNTIME_SERVICES"],"0")

if __name__=="__main__":
    unittest.main()
