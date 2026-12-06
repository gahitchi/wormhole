# SPDX-License-Identifier: GPL-3.0-only
import tempfile
import subprocess
import sys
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
            (package/"fixture.rpf").write_bytes(b"fixture")
            self.assertTrue(r.matching(source,package))
            with patch.object(r,"source_revision",return_value=r.PIN):
                self.assertEqual(r.locate(root,original,source,package),[(source,package,r.PIN)])
                self.assertEqual(r.locate(root,package,source,package),[])
                (package/"d3d12_xs.dll").write_bytes(b"native")
                self.assertEqual(r.locate(root,original,source,package),[])
            args=r.command(Path("/python"),source,package,Path("/proton"),Path("/prefix"),root/"log",False,r.REQUIRED_RUN_OPTIONS|r.OPTIONAL_RUN_OPTIONS)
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
            (package/"fixture.rpf").write_bytes(b"fixture")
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
    def test_resource_preflight_rejects_placeholder_packages(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            with self.assertRaisesRegex(ValueError,"no resource archives"):
                r.resource_inventory(root)
            (root/"appdata.rpf").touch()
            (root/"pack").mkdir()
            (root/"pack/world.RPF").write_bytes(b"fixture")
            with self.assertRaisesRegex(ValueError,"empty resource archives"):
                r.resource_inventory(root)
            (root/"appdata.rpf").write_bytes(b"fixture")
            self.assertEqual(r.resource_inventory(root),dict(archive_count=2,
                archive_bytes=14,empty_archives=0,completeness_verified=False,
                archive_sizes={"appdata.rpf":7,"pack/world.RPF":7}))
            (root/"linked.rpf").symlink_to(root/"appdata.rpf")
            with self.assertRaisesRegex(ValueError,"non-regular resource archive"):
                r.resource_inventory(root)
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
    def test_original_view_allows_missing_providers_without_touching_lower(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);source=root/"source";original=root/"original";view=root/"view"
            original.mkdir();view.mkdir()
            (original/r.EXE).write_bytes(b"fixture")
            (original/"resource.rpf").write_bytes(b"data")
            (view/"resource.rpf").hardlink_to(original/"resource.rpf")
            for name,rel in r.PROVIDERS.items():
                p=source/"build"/rel
                p.parent.mkdir(parents=True,exist_ok=True)
                p.write_bytes(name.encode())
            with patch.object(r,"source_revision",return_value=r.PIN):
                self.assertEqual(r.original_view_inputs(source,original,r.PIN),
                                 (source,original,r.PIN))
                with self.assertRaisesRegex(ValueError,"separate"):
                    r.original_view_inputs(original,original,r.PIN)
            with self.assertRaisesRegex(ValueError,"missing provider"):
                r.recover_providers(source,view)
            self.assertEqual(r.recover_providers(source,view,allow_missing=True),
                             list(r.PROVIDERS))
            self.assertTrue(r.matching(source,view))
            self.assertEqual(r.resource_inventory(view),r.resource_inventory(original))
            self.assertEqual(sorted(p.name for p in original.iterdir()),
                             sorted([r.EXE,"resource.rpf"]))
            (view/"resource.rpf").unlink()
            (view/"other.rpf").write_bytes(b"data")
            self.assertNotEqual(r.resource_inventory(view),r.resource_inventory(original))
    def test_compiler_override_requires_explicit_identity(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);binary=root/"xshader"
            binary.write_bytes(b"synthetic executable");binary.chmod(0o700)
            digest=r.sha(binary)
            self.assertIsNone(r.verified_compiler(None,None))
            self.assertEqual(r.verified_compiler(binary,digest),
                dict(path=str(binary.resolve()),sha256=digest,selection="explicit",runtime_use_verified=False))
            with self.assertRaisesRegex(ValueError,"supplied together"):
                r.verified_compiler(binary,None)
            with self.assertRaisesRegex(ValueError,"invalid compiler"):
                r.verified_compiler(binary,"bad")
            with self.assertRaisesRegex(ValueError,"identity mismatch"):
                r.verified_compiler(binary,"a"*64)
            binary.chmod(0o600)
            with self.assertRaisesRegex(ValueError,"regular executable"):
                r.verified_compiler(binary,digest)
        with patch.dict("os.environ",{"TUXBOX_XSHADER":"/untrusted"},clear=True):
            self.assertNotIn("TUXBOX_XSHADER",r.environment(Path("/nonexistent")))
    def test_default_logging_is_bounded_by_channel_selection(self):
        with patch.dict("os.environ",{},clear=True):
            self.assertEqual(r.environment(Path("/nonexistent"))["WINEDEBUG"],
                             "-all,err+all,warn+debugstr")
        with patch.dict("os.environ",{"WINEDEBUG":"-all,+seh"},clear=True):
            self.assertEqual(r.environment(Path("/nonexistent"))["WINEDEBUG"],"-all,+seh")
    def test_python_selection_preserves_virtual_environment(self):
        import venv
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            virtual=root/"TuxBox/.venv"
            venv.EnvBuilder(with_pip=False,symlinks=True).create(virtual)
            interpreter=virtual/"bin/python"
            self.assertTrue(interpreter.is_symlink())
            for explicit in (interpreter,None):
                selected=r.select_python(explicit,root/"source",root)
                self.assertEqual(selected,interpreter)
                actual=subprocess.check_output([str(selected),"-c",
                    "import sys; print(sys.prefix)"],text=True).strip()
                self.assertEqual(Path(actual).resolve(),virtual.resolve())
            with self.assertRaisesRegex(ValueError,"existing TuxBox Python"):
                r.select_python(root/"missing",root/"source",root)
    def test_real_launcher_capability_negotiation(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            script=root/"tuxbox.py"
            script.write_text(
                "import argparse\n"
                "p=argparse.ArgumentParser()\n"
                "r=p.add_subparsers(dest='cmd',required=True).add_parser('run')\n"
                "r.add_argument('--backend')\n"
                "r.add_argument('--proton')\n"
                "r.add_argument('--prefix')\n"
                "r.add_argument('--offline',action='store_true',help='offline; no --overlay option')\n"
                "r.add_argument('--log-file')\n"
                "r.add_argument('exe')\n"
                "a=p.parse_args()\n"
                "assert a.offline and a.backend=='proton'\n"
            )
            python=Path(sys.executable)
            caps=r.launcher_capabilities(python,root,r.environment(root))
            self.assertEqual(caps,r.REQUIRED_RUN_OPTIONS|{"--help"})
            args=r.command(python,root,root,root,root,root/"log",False,caps)
            self.assertNotIn("--overlay",args)
            self.assertNotIn("--require-current-provider",args)
            self.assertIn("--offline",args)
            self.assertEqual(subprocess.run(args,capture_output=True).returncode,0)
            with self.assertRaisesRegex(ValueError,"missing required options: --offline"):
                r.command(python,root,root,root,root,root/"log",False,caps-{"--offline"})
            with self.assertRaisesRegex(ValueError,"no prepare-only operation"):
                r.command(python,root,root,root,root,root/"log",True,caps)
            args=r.command(python,root,root,root,root,root/"log",True,caps|r.OPTIONAL_RUN_OPTIONS)
            self.assertIn("--prepare-only",args)
            self.assertIn("--require-current-provider",args)
            self.assertNotIn("--overlay",args)
if __name__=="__main__":unittest.main()
