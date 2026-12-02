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


class IntegratedControl(unittest.TestCase):
    def setUp(self):
        import json
        self.json=json
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=Path(tmp.name).resolve()
        self.dll=self.root/"source/build/xgameruntime"/control.NAME
        self.dll.parent.mkdir(parents=True)
        self.dll.write_bytes(b"synthetic integrated PE")
        self.sha=hashlib.sha256(self.dll.read_bytes()).hexdigest()
        self.receipt=self.root/"qualification.json"
        expected="Z:"+str(self.dll).replace("/","\\")
        self.data={
            "scope":"independent_wine_dll_lifecycle_control",
            "source_preparation":{"wormhole_revision":control.INTEGRATED_REV,
                                  "upstream_revision":control.INTEGRATED_UPSTREAM},
            "provider_sha256":self.sha,"final_source_blobs":control.INTEGRATED_BLOBS,
            "exports":control.EXPORTS,"imported_dlls":sorted(control.DEPENDENCIES),
            "native_load_verified":True,"lifecycle_control_verified":True,
            "shared_port_control_verified":True,"error_diagnostics_control_verified":True,
            "optional_services_enabled":False,"service_interoperability_verified":False,
            "title_execution_verified":False,"gameplay_verified":False,
        }
        controls=[]
        for name,key,_,marker,pathkey in control.INTEGRATED_CONTROLS:
            log=self.root/name
            log.write_text(f'015c:trace:loaddll:build_module Loaded L"{expected}" at 00006FA881FA0000: native\n{marker}\n')
            digest=hashlib.sha256(log.read_bytes()).hexdigest()
            self.data[key]=digest
            self.data[pathkey]=expected
            controls.append((name,key,digest,marker,pathkey))
        self.write()
        for p in (patch.object(control,"INTEGRATED_SHA256",self.sha),
                  patch.object(control,"INTEGRATED_CONTROLS",tuple(controls)),
                  patch.object(control,"exports",return_value=control.EXPORTS),
                  patch.object(control,"imports",return_value=[{"dll":x} for x in control.DEPENDENCIES])):
            p.start()
            self.addCleanup(p.stop)

    def write(self):
        self.receipt.write_text(self.json.dumps(self.data))

    def test_exact_integrated_candidate(self):
        result=control.select_integrated(self.root,[])
        self.assertEqual(result["source"],str(self.dll))
        self.assertEqual(result["kind"],"provider")

    def test_tampered_dll(self):
        self.dll.write_bytes(b"changed")
        with self.assertRaisesRegex(RuntimeError,"provider identity"):
            control.select_integrated(self.root,[])

    def test_tampered_control(self):
        (self.root/"error-diagnostics-control.log").write_text("wrong")
        with self.assertRaisesRegex(RuntimeError,"control log identity"):
            control.select_integrated(self.root,[])

    def test_false_scope(self):
        self.data["optional_services_enabled"]=True
        self.write()
        with self.assertRaisesRegex(RuntimeError,"scope mismatch"):
            control.select_integrated(self.root,[])

    def test_wrong_load_path(self):
        self.data["native_load_path"]="Z:\\elsewhere\\xgameruntime.dll"
        self.write()
        with self.assertRaisesRegex(RuntimeError,"native load mismatch"):
            control.select_integrated(self.root,[])

    def test_wrong_source_identity(self):
        self.data["final_source_blobs"]={}
        self.write()
        with self.assertRaisesRegex(RuntimeError,"qualification identity"):
            control.select_integrated(self.root,[])

    def test_log_alias(self):
        log=self.root/"runtime-control.log"
        actual=self.root/"alias-target"
        log.rename(actual)
        log.symlink_to(actual)
        with self.assertRaisesRegex(RuntimeError,"symlink"):
            control.select_integrated(self.root,[])


if __name__=="__main__":
    unittest.main()
