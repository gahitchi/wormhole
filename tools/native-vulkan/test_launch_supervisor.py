#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Portable supervisor controls using local synthetic processes, no Wine/GPU."""
import json
import os
import pathlib
import tempfile
import textwrap
import unittest
import launch_supervisor as sup

class Supervisor(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=pathlib.Path(tmp.name)
        self.out=self.root/"run"
        self.host=self.script("host",'''
            import os,pathlib,sys,time
            ready=pathlib.Path(sys.argv[1])
            assert "WORMHOLE_NATIVE_TOKEN" not in os.environ
            assert "WORMHOLE_NATIVE_PORT" not in os.environ
            mode=os.environ["TEST_MODE"]
            if mode=="host_fail":
                print("V06E HOST FAIL: synthetic startup",flush=True)
                sys.exit(7)
            arena=ready.with_suffix(".arena")
            with arena.open("wb") as f:f.truncate(16*1024*1024)
            arena.chmod(0o600)
            ready.touch(mode=0o600)
            if mode=="public":ready.chmod(0o644)
            ready.write_text("12345 "+"a"*64+chr(10))
            for _ in range(500):
                if (pathlib.Path(os.environ["WINEPREFIX"]).parent/"done").exists():
                    print("V06E HOST PASS requests=1",flush=True)
                    if mode=="validation_error":
                        print("Vulkan validation ERROR synthetic",flush=True)
                    sys.exit(0)
                time.sleep(.02)
            sys.exit(9)
        ''')
        self.wine=self.script("wine",'''
            import os,pathlib,sys,time
            root=pathlib.Path(os.environ["WINEPREFIX"]).parent
            mode=os.environ["TEST_MODE"]
            if mode=="offline":
                assert os.environ["WINEDLLOVERRIDES"]=="d3d12_xs=n;xmem=n;d3d12=b;mscoree=d;mshtml=d"
                if sys.argv[1]=="wineboot.exe":
                    assert os.environ["WINEDEBUG"]=="-all,err+all"
            if sys.argv[1]=="wineboot.exe":
                pathlib.Path(os.environ["WINEPREFIX"]).mkdir()
            elif sys.argv[1]=="winepath.exe":
                print("unrelated Wine diagnostic",file=sys.stderr)
                print(r"Z:\\private\\arena")
            else:
                assert os.environ["WORMHOLE_NATIVE_TOKEN"]=="a"*64
                assert os.environ["WORMHOLE_NATIVE_PORT"]=="12345"
                assert os.environ["WORMHOLE_NATIVE_ARENA"]==r"Z:\\private\\arena"
                if mode=="guest_fail":
                    print("WORMHOLE_NATIVE_UNSUPPORTED synthetic_slot=9",flush=True)
                    sys.exit(3)
                if mode=="timeout":
                    time.sleep(20)
                print("GUEST PASS" if mode!="missing_marker" else "unexpected",flush=True)
                if mode=="duplicate_marker":
                    print("GUEST PASS",flush=True)
                (root/"done").touch()
        ''')
        self.server=self.script("wineserver",'''
            import os,pathlib,sys
            p=pathlib.Path(os.environ["WINEPREFIX"])
            assert p.name=="wine-prefix"
            if sys.argv[1]=="-k":(p.parent/"server-stopped").touch()
        ''')
        self.guest=self.root/"fixture.exe"
        self.guest.touch()
        self.shaders=self.root/"shaders";self.shaders.mkdir()

    def script(self,name,code):
        p=self.root/name
        p.write_text("#!/usr/bin/env python3\n"+textwrap.dedent(code))
        p.chmod(0o700)
        return p

    def execute(self,mode,timeout=3,**options):
        env=dict(os.environ,TEST_MODE=mode,WINEPREFIX="/not-the-test-prefix",
                 WORMHOLE_NATIVE_TOKEN="inherited-secret",WORMHOLE_NATIVE_PORT="999",
                 WINEDLLOVERRIDES="d3d12_xs=n;xmem=n;d3d12=b")
        return sup.run_peer(self.host,self.guest,self.shaders,self.out,env,self.wine,self.server,
                            timeout=timeout,**({"marker":"GUEST PASS"}|options))

    def receipt(self):
        return json.loads((self.out/"supervision.json").read_text())

    def test_complete(self):
        r=self.execute("ok")
        self.assertTrue(r["passed"])
        self.assertEqual(r["phase"],"complete")
        self.assertEqual(r["host_exit"],0)
        self.assertEqual(r["guest_exit"],0)
        self.assertNotIn("inherited-secret",json.dumps(r))
        self.assertFalse(any(self.out.glob("rpc-*")))
        self.assertFalse((self.out/"server-stopped").exists())
        self.assertEqual(r["logs"]["host.log"],sup.digest(self.out/"host.log"))

    def test_host_startup_failure(self):
        with self.assertRaisesRegex(sup.LaunchFailure,"before readiness"):
            self.execute("host_fail")
        r=self.receipt()
        self.assertFalse(r["passed"])
        self.assertEqual(r["phase"],"host_ready")
        self.assertEqual(r["diagnostic"]["line"],"V06E HOST FAIL: synthetic startup")
        self.assertTrue((self.out/"server-stopped").is_file())

    def test_public_credentials_rejected(self):
        with self.assertRaisesRegex(sup.LaunchFailure,"not private"):
            self.execute("public")
        self.assertFalse(self.receipt()["passed"])
        self.assertIsNone(self.receipt()["guest_exit"])

    def test_guest_failure(self):
        with self.assertRaisesRegex(sup.LaunchFailure,"guest returned"):
            self.execute("guest_fail")
        r=self.receipt()
        self.assertEqual(r["guest_exit"],3)
        self.assertIn("synthetic_slot=9",r["diagnostic"]["line"])
        self.assertTrue((self.out/"server-stopped").is_file())

    def test_missing_marker(self):
        with self.assertRaisesRegex(sup.LaunchFailure,"missing guest"):
            self.execute("missing_marker")
        self.assertEqual(self.receipt()["phase"],"receipt_validation")

    def test_observation_is_not_qualification(self):
        r=self.execute("missing_marker",marker=None,observe=True)
        self.assertTrue(r["guest_started"])
        self.assertTrue(r["observation_complete"])
        self.assertFalse(r["passed"])
        self.assertFalse(r["title_execution_verified"])

    def test_offline_optional_components(self):
        r=self.execute("offline",marker=None,observe=True)
        self.assertTrue(r["observation_complete"])
        self.assertEqual(r["optional_wine_components"],"disabled_for_offline_observation")
        self.assertFalse(r["passed"])

    def test_observation_requires_no_marker(self):
        with self.assertRaisesRegex(sup.LaunchFailure,"observation mode"):
            self.execute("ok",observe=True)
        self.assertFalse(self.out.exists())

    def test_observation_guard(self):
        def guard(out):
            raise sup.LaunchFailure("test resource limit")
        with self.assertRaisesRegex(sup.LaunchFailure,"test resource limit"):
            self.execute("timeout",observe=True,marker=None,guard=guard)
        self.assertTrue(self.receipt()["guest_started"])
        self.assertFalse(self.receipt()["passed"])
        self.assertTrue((self.out/"server-stopped").is_file())

    def test_duplicate_guest_marker(self):
        with self.assertRaisesRegex(sup.LaunchFailure,"repeated marker"):
            self.execute("duplicate_marker")
        self.assertFalse(self.receipt()["passed"])

    def test_host_validation_error(self):
        with self.assertRaisesRegex(sup.LaunchFailure,"Vulkan validation failure"):
            self.execute("validation_error")
        self.assertFalse(self.receipt()["passed"])

    def test_streaming_counts_and_identity(self):
        path=self.root/"large.log"
        with path.open("wb") as f:
            f.write(b"selected_identity vendor=10de device=28e1 type=DISCRETE_GPU\r\n")
            for _ in range(4096):
                f.write(b"x"*2048+b"\n")
            f.write(b"GUEST PASS\r\nGUEST PASS extra\nNATIVE NATIVE\nGUEST PASS")
        exact,fragments,prefix=sup.scan_log(
            path,exact=("GUEST PASS",),fragments=("NATIVE","absent"),
            prefixes=("selected_identity ","missing"))
        self.assertEqual(exact,{"GUEST PASS":2})
        self.assertEqual(fragments,{"NATIVE":2,"absent":0})
        self.assertIn("device=28e1",prefix["selected_identity "])
        self.assertIsNone(prefix["missing"])

    def test_oversized_record_rejected(self):
        path=self.root/"oversized.log"
        path.write_text("x"*(sup.MAX_LOG_LINE+1))
        with self.assertRaisesRegex(sup.LaunchFailure,"oversized"):
            sup.scan_log(path,fragments=("PASS",))
        self.assertIn("oversized",sup.first_diagnostic([path])["line"])

    def test_timeout(self):
        with self.assertRaisesRegex(sup.LaunchFailure,"guest execution timeout"):
            self.execute("timeout",timeout=1)
        self.assertFalse(self.receipt()["passed"])
        self.assertIsNotNone(self.receipt()["guest_exit"])
        self.assertTrue((self.out/"server-stopped").is_file())

if __name__=="__main__":
    unittest.main()
