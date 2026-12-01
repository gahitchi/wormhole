#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""V07 preparation controls with synthetic layout only."""
import json
import pathlib
import tempfile
import unittest
from unittest.mock import patch
import prepare_v07 as v07
import production_launch as production

class LayoutTests(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base=pathlib.Path(tmp.name)
        self.root=base/"app";self.root.mkdir()
        self.entry=self.root/"fixture.exe";self.entry.write_bytes(b"fixture")
        (self.root/"assets").mkdir()
        (self.root/"assets"/"data").write_bytes(b"asset")
        self.providers=base/"providers";self.providers.mkdir()
        for name in ("d3d12_xs.dll","xmem.dll"):
            (self.providers/name).write_bytes(name.encode())
        self.stage=base/"stage";self.stage.mkdir()

    def layout(self):
        return v07.build_layout(self.root,self.entry,self.providers)

    def test_exact_overlay_with_original_untouched(self):
        original=self.root/"D3D12_XS.dll";original.write_bytes(b"original")
        records,replaced=self.layout()
        self.assertEqual(replaced,["D3D12_XS.dll"])
        names={r["name"]:r for r in records}
        self.assertEqual(set(names),{"assets","fixture.exe","d3d12_xs.dll","xmem.dll"})
        self.assertEqual(names["d3d12_xs.dll"]["source"],str(self.providers/"d3d12_xs.dll"))
        self.assertEqual(original.read_bytes(),b"original")
        self.assertEqual(names["assets"]["kind"],"directory")

    def test_case_collision(self):
        (self.root/"FIXTURE.EXE").touch()
        with self.assertRaisesRegex(RuntimeError,"case-insensitive"):
            self.layout()

    def test_fallback_collision(self):
        (self.root/"dxgi.dll").touch()
        with self.assertRaisesRegex(RuntimeError,"graphics provider collision"):
            self.layout()

    def test_symlink_rejected(self):
        (self.root/"alias").symlink_to(self.entry)
        with self.assertRaisesRegex(RuntimeError,"symlink"):
            self.layout()

    def test_mount_wiring(self):
        from subprocess import CompletedProcess
        records,_=self.layout()
        with patch("prepare_v07.shutil.which",return_value="/usr/bin/bwrap"),patch(
            "prepare_v07.subprocess.run",return_value=CompletedProcess([],0,
                "V07 PRIVATE MOUNT PASS entries=4 application_execution=0\n","")) as run:
            v07.verify_mount(self.stage,records,self.entry,"a"*64,{"d3d12_xs.dll":"b"*64,"xmem.dll":"c"*64})
            args=run.call_args.args[0]
            self.assertIn("--unshare-net",args)
            self.assertIn("--remount-ro",args)
            self.assertEqual(args[args.index("--")+2:args.index("--")+5],["-I","-B","-c"])
            self.assertEqual(json.loads(args[-1])["fixture.exe"]["sha256"],"a"*64)
            self.assertEqual(json.loads(args[-1])["xmem.dll"]["sha256"],"c"*64)

    def test_dependency_walk(self):
        support=self.root/"support.dll";support.write_bytes(b"support")
        records,_=self.layout()
        def parse(data,*,targets):
            self.assertIsNone(targets)
            if data[:7]==b"fixture":
                return [{"dll":"support.dll","name":"call","delay":False},
                        {"dll":"d3d12_xs.dll","ordinal":13,"delay":False},
                        {"dll":"kernel32.dll","name":"GetLastError","delay":False}]
            if data[:7]==b"support":
                return [{"dll":"xmem.dll","name":"XMemAlloc","delay":True}]
            return []
        with patch("prepare_v07.imports",side_effect=parse),patch(
                "prepare_v07.overlay.native_exports",return_value={"D3D12XboxCreateDevice":13}),patch(
                "prepare_v07.overlay.xmem_exports",return_value={"XMemAlloc":1}):
            r=v07.dependency_inventory(records,self.entry,self.providers)
        self.assertEqual(set(r["module_hashes"]),{"fixture.exe","support.dll","d3d12_xs.dll","xmem.dll"})
        self.assertEqual(r["external_unresolved_at_static_stage"],["kernel32.dll"])
        self.assertFalse(r["dynamic_lookup_verified"])

    def test_dependency_missing_provider_export(self):
        records,_=self.layout()
        with patch("prepare_v07.imports",return_value=[{"dll":"d3d12_xs.dll","ordinal":99,"delay":False}]),patch(
                "prepare_v07.overlay.native_exports",return_value={"D3D12XboxCreateDevice":13}),patch(
                "prepare_v07.overlay.xmem_exports",return_value={}):
            with self.assertRaisesRegex(RuntimeError,"missing staged provider export"):
                v07.dependency_inventory(records,self.entry,self.providers)

    def test_bad_receipt(self):
        with self.assertRaisesRegex(RuntimeError,"accepted receipt identity mismatch"):
            v07.require_hash(self.entry,"a"*64)

    def test_missing_mount_tool(self):
        with patch("prepare_v07.shutil.which",return_value=None):
            with self.assertRaisesRegex(RuntimeError,"bubblewrap required"):
                v07.verify_mount(self.stage,[],self.entry,"a"*64,{})

if __name__=="__main__":
    unittest.main()
