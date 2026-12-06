# SPDX-License-Identifier: GPL-3.0-only
import tempfile
import subprocess
from pathlib import Path
import unittest
from unittest.mock import patch
import reference_play as r

class ReferencePlay(unittest.TestCase):
    def test_exact_provider_matching_and_native_isolation(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);source=root/"source";package=root/"stage";original=root/"original"
            for name,rel in r.PROVIDERS.items():
                p=source/"build"/rel;p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(name.encode())
                package.mkdir(exist_ok=True);(package/name).write_bytes(name.encode())
            (source/"tuxbox.py").touch();(package/r.EXE).touch()
            self.assertTrue(r.matching(source,package))
            with patch.object(r,"source_revision",return_value=r.PIN):
                self.assertEqual(r.locate(root,original,source,package),[(source,package,r.PIN)])
                self.assertEqual(r.locate(root,package,source,package),[])
                (package/"d3d12_xs.dll").write_bytes(b"native")
                self.assertEqual(r.locate(root,original,source,package),[])
            args=r.command(Path("/python"),source,package,Path("/proton"),Path("/prefix"),root/"log",False)
            self.assertIn("--offline",args);self.assertIn("--require-current-provider",args)
            self.assertEqual(args[-1],str(package/r.EXE))
            self.assertNotIn("--prepare-only",args)
            with patch.dict("os.environ",{"WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT":"bad","TUXBOX_XSHADER":"wrong"}):
                env=r.environment(root)
                self.assertNotIn("WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT",env)
                self.assertNotIn("TUXBOX_XSHADER",env)
                self.assertEqual(env["TUXBOX_LARGE_COMPILES"],"1")
    def test_nested_discovery_and_real_git_rejection(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            source=root/"integration"/"run"/"nested"/"source"
            package=root/"integration"/"run"/"title"/"staged"/"application"
            original=root/"original"
            invalid=root/"exported-source"
            invalid.mkdir()
            (invalid/"tuxbox.py").touch()
            for name,rel in r.PROVIDERS.items():
                p=source/"build"/rel
                p.parent.mkdir(parents=True,exist_ok=True)
                p.write_bytes(name.encode())
                package.mkdir(parents=True,exist_ok=True)
                (package/name).write_bytes(name.encode())
            (source/"tuxbox.py").touch()
            (package/r.EXE).touch()
            original.mkdir()
            (original/r.EXE).touch()
            def git(*args):
                return subprocess.check_output(["git","-C",str(source),*args],stderr=subprocess.PIPE,text=True).strip()
            git("init","-q")
            git("add","tuxbox.py")
            git("-c","user.name=Fixture","-c","user.email=fixture@example.invalid","commit","-qm","fixture")
            revision=git("rev-parse","HEAD")
            diagnostics={}
            self.assertEqual(r.locate(root,original,diagnostics=diagnostics),
                             [(source,package,revision)])
            self.assertEqual(diagnostics["counts"]["source_rejected"],1)
            self.assertEqual(diagnostics["counts"]["matched_pairs"],1)
            self.assertEqual(diagnostics["counts"]["package_candidates"],1)
            self.assertIn("not a git repository",diagnostics["details"][0][2])
            (package/"d3d12_xs.dll").write_bytes(b"changed")
            diagnostics={}
            self.assertEqual(r.locate(root,original,diagnostics=diagnostics),[])
            self.assertEqual(diagnostics["counts"]["provider_mismatch_pairs"],1)
            self.assertEqual(diagnostics["provider_mismatches"],[dict(source=str(source),
                package=str(package),revision=revision,differing_providers=["d3d12_xs.dll"])])
            self.assertEqual(r.locate(root,original,source,original),[])
    def test_bounded_discovery(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            (root/"a"/"b").mkdir(parents=True)
            with self.assertRaisesRegex(ValueError,"directory limit"):
                list(r.directories(root,root/"original",max_dirs=1))
            self.assertEqual(set(r.directories(root,root/"original",max_depth=1)),
                             {root,root/"a"})
    def test_recovery_replaces_only_mismatched_entries(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);source=root/"source";lower=root/"lower";view=root/"view"
            lower.mkdir();view.mkdir()
            for name,rel in r.PROVIDERS.items():
                p=source/"build"/rel;p.parent.mkdir(parents=True,exist_ok=True)
                p.write_bytes(name.encode())
                (lower/name).write_bytes(b"old" if name=="d3d12_xs.dll" else name.encode())
                # A hardlink fixture demonstrates replacement, not in-place writes.
                (view/name).hardlink_to(lower/name)
            before=r.inventory(lower,{n:n for n in r.PROVIDERS})
            self.assertEqual(r.recover_providers(source,view),["d3d12_xs.dll"])
            self.assertTrue(r.matching(source,view))
            self.assertEqual(r.inventory(lower,{n:n for n in r.PROVIDERS}),before)
            self.assertEqual(r.recover_providers(source,view),[])
            self.assertEqual(list(view.glob(".wormhole-provider-*")),[])
            with self.assertRaisesRegex(ValueError,"separate staged package"):
                r.recovery_inputs(source,lower,lower,None)
            with self.assertRaisesRegex(ValueError,"explicit"):
                r.recovery_inputs(None,lower,root/"original",None)
if __name__=="__main__":unittest.main()
