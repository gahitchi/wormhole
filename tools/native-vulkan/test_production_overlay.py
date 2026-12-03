#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Portable overlay composition tests; no proprietary binaries or title."""
import pathlib
import tempfile
import unittest
from unittest.mock import patch
import production_overlay as overlay
import mvp_runtime as mvp
from check_mvp_exports import EXPECTED

class Overlay(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=pathlib.Path(tmp.name)
        self.bundle=self.root/"bundle"
        self.bundle.mkdir()
        (self.bundle/"manifest.json").write_text("{}")
        (self.bundle/"d3d12_xs_native.dll").write_bytes(b"synthetic native")
        self.memory=self.root/"memory.dll"
        self.memory.write_bytes(b"synthetic xmem")
        self.module=self.root/"module.exe"
        self.module.write_bytes(b"synthetic module")
        self.out=self.root/"overlay"
        self.rev="a"*40
        self.native=dict(EXPECTED)
        self.xmap={n:i+1 for i,n in enumerate(sorted(overlay.XMEM))}
        self.xmap.update(overlay.EXTENSIONS)
        self.entries=[{"dll":"d3d12_xs.dll","name":n,"delay":False}
                      for n in sorted(overlay.D3D12)]
        self.entries += [{"dll":"xmem.dll","name":n,"delay":False}
                         for n in sorted(overlay.XMEM)]
        self.manifest={"files":{"d3d12_xs_native.dll":mvp.sha(self.bundle/"d3d12_xs_native.dll")}}
        for target,value in [
            ("production_overlay.mvp.verify_bundle",self.manifest),
            ("production_overlay.native_exports",self.native),
            ("production_overlay.xmem_exports",self.xmap),
            ("production_overlay.imports",self.entries),
        ]:
            p=patch(target,return_value=value);p.start();self.addCleanup(p.stop)
        p=patch("production_overlay.ACCEPTED_XMEM",mvp.sha(self.memory))
        p.start();self.addCleanup(p.stop)

    def prepare(self):
        return overlay.prepare(self.bundle,self.rev,True,self.memory,[self.module],self.out)

    def verify(self):
        return overlay.verify_overlay(self.out,self.bundle,self.rev,True)

    def test_composition_and_mutation(self):
        receipt=self.prepare()
        self.assertEqual(self.verify(),receipt)
        self.assertFalse(receipt["title_execution_authorized"])
        self.assertEqual((self.out/"d3d12_xs.dll").read_bytes(),b"synthetic native")
        self.assertFalse((self.bundle/"d3d12_xs.dll").exists())
        self.assertFalse((self.out/self.module.name).exists())
        (self.out/"xmem.dll").write_bytes(b"changed")
        with self.assertRaisesRegex(RuntimeError,"hash mismatch"):
            self.verify()

    def test_extra_file_rejected(self):
        self.prepare()
        (self.out/"dxgi.dll").write_bytes(b"unexpected")
        with self.assertRaisesRegex(RuntimeError,"inventory mismatch"):
            self.verify()

    def test_missing_export_fails_before_staging(self):
        self.entries.append({"dll":"d3d12_xs.dll","name":"MissingExport","delay":True})
        with self.assertRaisesRegex(RuntimeError,"missing provider export"):
            self.prepare()
        self.assertFalse(self.out.exists())

    def test_unknown_provider_rejected(self):
        self.entries.append({"dll":"xhttp.dll","name":"Unknown","delay":False})
        with self.assertRaisesRegex(RuntimeError,"unqualified provider"):
            self.prepare()
        self.assertFalse(self.out.exists())

    def test_wrong_memory_hash_rejected(self):
        # Exercise the actual hash gate, not the mocked export parser.
        with patch("production_overlay.xmem_exports",wraps=REAL_XMEM_EXPORTS):
            self.memory.write_bytes(b"not the accepted binary")
            with self.assertRaisesRegex(RuntimeError,"not the previously accepted binary"):
                self.prepare()

    def test_typed_candidate_overlay_preserves_provenance(self):
        provider=self.bundle/"d3d12_xs.dll"
        provider.write_bytes(b"typed provider")
        typed={"files":{"d3d12_xs.dll":mvp.sha(provider)},"checksums_sha256":"b"*64}
        with patch("production_overlay.typed_candidate.verify_bundle",return_value=typed) as checked:
            receipt=overlay.prepare(self.bundle,self.rev,True,self.memory,[self.module],self.out,typed_run="123")
            self.assertEqual(receipt["typed_candidate_run_id"],"123")
            self.assertEqual(receipt["typed_candidate_checksums_sha256"],"b"*64)
            self.assertFalse(receipt["title_execution_verified"])
            self.assertEqual((self.out/"d3d12_xs.dll").read_bytes(),b"typed provider")
            self.assertEqual(overlay.verify_overlay(self.out,self.bundle,self.rev,True,typed_run="123"),receipt)
            checked.assert_called_with(self.bundle,self.rev,"123")
            with self.assertRaisesRegex(RuntimeError,"software-only"):
                overlay.verify_overlay(self.out,self.bundle,self.rev,False,typed_run="123")
            with self.assertRaisesRegex(RuntimeError,"identity mismatch"):
                overlay.verify_overlay(self.out,self.bundle,self.rev,True,typed_run="124")

    def test_existing_destination_rejected(self):
        self.out.mkdir()
        with self.assertRaisesRegex(RuntimeError,"new independent directory"):
            self.prepare()

REAL_XMEM_EXPORTS = overlay.xmem_exports
if __name__=="__main__":
    unittest.main()
