#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Observation wiring tests; no private application or physical GPU."""
import argparse
import pathlib
import tempfile
import unittest
from unittest.mock import patch
import observe_v07 as observation
import launch_supervisor as sup

class ObservationTests(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=pathlib.Path(tmp.name)

    def test_explicit_authorization_before_inputs(self):
        a=argparse.Namespace(revision="a"*40,authorize_initialization=False)
        with patch("observe_v07.mvp.check_revision"),patch("observe_v07.load_inputs") as load:
            with self.assertRaisesRegex(RuntimeError,"explicit authorized"):
                observation.launch(a)
            load.assert_not_called()

    def test_private_namespace_command(self):
        records=[{"name":"example.exe","source":"/local/application/example.exe"},
                 {"name":"d3d12_xs.dll","source":"/local/provider/d3d12_xs.dll"}]
        config=self.root/"private-config.json"
        with patch("observe_v07.shutil.which",return_value="/usr/bin/bwrap"):
            args=observation.mount_command(self.root,records,config,":0")
        for flag in ("--unshare-net","--unshare-pid","--die-with-parent","--remount-ro","--authorize-initialization"):
            self.assertIn(flag,args)
        self.assertIn(str(self.root/"application/example.exe"),args)
        self.assertIn(str(self.root/"application/d3d12_xs.dll"),args)
        self.assertNotIn(["--dev-bind","/dev","/dev"],[args[i:i+3] for i in range(len(args)-2)])
        self.assertEqual(args[-3:],["--worker",str(config),"--authorize-initialization"])

    def test_diagnostic_scratch_is_private(self):
        env={"TUXBOX_WINE_TITLE_TEMP":"/external","TUXBOX_WINE_PACKAGE_DRIVE":"/package"}
        observation.diagnostic_environment(self.root,env,True)
        scratch=self.root/"diagnostics"
        self.assertEqual(env["TUXBOX_WINE_TITLE_TEMP"],str(scratch))
        self.assertNotIn("TUXBOX_WINE_PACKAGE_DRIVE",env)
        self.assertTrue(scratch.is_dir())
        self.assertEqual(scratch.stat().st_mode & 0o777,0o700)
        with self.assertRaises(FileExistsError):
            observation.diagnostic_environment(self.root,env,True)

    def test_no_runtime_no_scratch(self):
        env={"TUXBOX_WINE_TITLE_TEMP":"/external","TUXBOX_WINE_PACKAGE_DRIVE":"/package"}
        observation.diagnostic_environment(self.root,env,False)
        self.assertEqual(env,{})
        self.assertFalse((self.root/"diagnostics").exists())

    def test_runtime_diagnostic_precedes_breakpoint(self):
        log=self.root/"guest.log"
        rejection="TuxBox xgameruntime: unsupported API class 00000000-0000-0000-0000-000000000001 (interface 00000000-0000-0000-0000-000000000002)"
        log.write_text("00ec:warn:seh:dispatch_exception "+rejection+"\nUnhandled exception\n")
        self.assertEqual(sup.first_diagnostic([log]),{"log":"guest.log","line":rejection})
        log.write_text("Unhandled exception\n"+rejection+"\n")
        self.assertEqual(sup.first_diagnostic([log])["line"],"Unhandled exception")

    def test_log_guard(self):
        from collections import namedtuple
        Usage=namedtuple("Usage","total used free")
        log=self.root/"guest.log"
        with log.open("wb") as f:f.truncate(128*1024**2+1)
        with patch("observe_v07.pathlib.Path.read_text",return_value="MemAvailable: 9999999 kB"),patch(
                "observe_v07.shutil.disk_usage",return_value=Usage(100,0,10*1024**3)):
            with self.assertRaisesRegex(sup.LaunchFailure,"diagnostic log limit"):
                observation.guard(self.root)

    def test_low_memory_guard(self):
        with patch("observe_v07.pathlib.Path.read_text",return_value="MemAvailable: 1234 kB"):
            with self.assertRaisesRegex(sup.LaunchFailure,"low available system RAM"):
                observation.guard(self.root)


    def test_optimized_requires_exact_runtime(self):
        import json
        import prepare_v07_integrated as integrated
        cfg=self.root/"private-config.json"
        cfg.write_text(json.dumps({"layout":[],"hashes":{},"bundle":str(self.root),
                                   "compiler":str(self.root),"bundle_revision":integrated.REVISION}))
        with patch("observe_v07.check_stage"),patch("observe_v07.sup.run_peer") as run:
            with self.assertRaisesRegex(RuntimeError,"qualified runtime"):
                observation.worker(cfg)
            run.assert_not_called()

    def test_optimized_rejects_unknown_revision(self):
        import json
        cfg=self.root/"private-config.json"
        cfg.write_text(json.dumps({"layout":[],"hashes":{},"bundle":str(self.root),
                                   "compiler":str(self.root),"bundle_revision":"f"*40}))
        with patch("observe_v07.check_stage"),patch("observe_v07.sup.run_peer") as run:
            with self.assertRaisesRegex(RuntimeError,"unqualified optimized bundle"):
                observation.worker(cfg)
            run.assert_not_called()

    def test_optimized_rejects_mismatched_mounted_graphics(self):
        import json
        import prepare_v07_integrated as integrated
        import v07_runtime_control as runtime
        cfg=self.root/"private-config.json"
        cfg.write_text(json.dumps({"layout":[],"hashes":{runtime.NAME:runtime.INTEGRATED_SHA256,
                                   "d3d12_xs.dll":"a"*64},"bundle":str(self.root),
                                   "compiler":str(self.root),"bundle_revision":integrated.REVISION,
                                   "bundle_manifest_sha256":"b"*64}))
        with patch("observe_v07.check_stage"),patch("observe_v07.v07.require_hash"),patch(
                "observe_v07.mvp.verify_bundle",return_value={"files":{"d3d12_xs_native.dll":"c"*64}}),patch(
                "observe_v07.sup.run_peer") as run:
            with self.assertRaisesRegex(RuntimeError,"mounted graphics provider differs"):
                observation.worker(cfg)
            run.assert_not_called()

if __name__=="__main__":
    unittest.main()
