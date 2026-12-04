# SPDX-License-Identifier: GPL-3.0-only
import hashlib
import json
from pathlib import Path
from types import SimpleNamespace
import tempfile
import unittest

from observe_v07_private_wine import replace_graphics, stage_retail_inputs, verify_retail_inputs, RETAIL_DLLS

class GraphicsReplacement(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        root=Path(self.tmp.name)
        self.bundle=root/"bundle"; self.bundle.mkdir()
        self.auto=root/"auto"; (self.auto/"guest").mkdir(parents=True)
        self.original=self.bundle/"d3d12_xs_native.dll"
        self.candidate=self.auto/"guest/d3d12_xs.dll"
        self.original.write_bytes(b"old provider")
        self.candidate.write_bytes(b"new provider")
        self.hashes={"d3d12_xs.dll":hashlib.sha256(self.original.read_bytes()).hexdigest()}
        self.expected={"guest/d3d12_xs.dll":hashlib.sha256(self.candidate.read_bytes()).hexdigest()}
        (self.bundle/"manifest.json").write_text(json.dumps({"files":{"d3d12_xs_native.dll":self.hashes["d3d12_xs.dll"]},"provider_abi":"v07-bvh"}))
        self.rows=[{"name":"d3d12_xs.dll","kind":"provider","source":str(self.original)}]
        self.calls=[]
        def check(path,*,abi):
            self.calls.append((path,abi))
            return {"example":1}
        self.overlay=SimpleNamespace(LEGACY_ABI="mvp",native_exports=check)
        self.old=SimpleNamespace(production=SimpleNamespace(overlay=self.overlay))
    def run_replace(self):
        return replace_graphics(self.rows,self.hashes,self.auto,self.expected,self.bundle,self.old)
    def test_exact_candidate_different_from_baseline(self):
        rows,hashes=self.run_replace()
        self.assertEqual(rows[0]["source"],str(self.candidate))
        self.assertEqual(hashes["d3d12_xs.dll"],self.expected["guest/d3d12_xs.dll"])
        self.assertEqual(self.rows[0]["source"],str(self.original))
        self.assertNotEqual(hashes,self.hashes)
        self.assertEqual(self.calls,[(self.original,"v07-bvh"),(self.candidate,"v07-bvh")])
    def test_tamper(self):
        self.candidate.write_bytes(b"tamper")
        with self.assertRaisesRegex(RuntimeError,"identity mismatch"):self.run_replace()
    def test_abi(self):
        self.overlay.native_exports=lambda path,abi:{"example":1 if path==self.original else 2}
        with self.assertRaisesRegex(RuntimeError,"ABI mismatch"):self.run_replace()
    def test_duplicate(self):
        self.rows.append(dict(self.rows[0]))
        with self.assertRaisesRegex(RuntimeError,"duplicate"):self.run_replace()

class RetailStaging(unittest.TestCase):
    def test_colocation_and_identity(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            stage=root/"application";stage.mkdir()
            control=root/"control";control.mkdir()
            target=root/"retail-input"
            hashes={}
            for name in RETAIL_DLLS:
                p=stage/name;p.write_bytes(name.encode())
                hashes[name]=hashlib.sha256(p.read_bytes()).hexdigest()
            exe=control/"retail-device.exe";exe.write_bytes(b"fixture")
            exe_hash=hashlib.sha256(exe.read_bytes()).hexdigest()
            stage_retail_inputs(target,stage,control,hashes,exe_hash)
            self.assertEqual({p.name for p in target.iterdir()},
                             set(RETAIL_DLLS)|{"retail-device.exe"})
            (target/"wh_actual_xmem.dll").write_bytes(b"changed")
            with self.assertRaisesRegex(RuntimeError,"identity mismatch"):
                verify_retail_inputs(target,hashes,exe_hash)

if __name__=="__main__":unittest.main()
