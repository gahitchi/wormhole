#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Integration wiring tests; mock GPU execution, not acceptance receipts."""
import argparse
import json
import pathlib
import tempfile
import unittest
from unittest.mock import patch
import mvp_runtime as mvp
import launch_supervisor as supervisor

class ConsolidatedLaunch(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=pathlib.Path(tmp.name)
        self.bundle=self.root/"bundle";self.bundle.mkdir()
        self.source=self.root/"compiler";self.source.mkdir()
        self.out=self.root/"execution"
        for name in mvp.FILES:
            p=self.bundle/name;p.parent.mkdir(parents=True,exist_ok=True)
            p.write_bytes(name.encode())
        (self.bundle/"manifest.json").write_text("{}")
        self.wine=self.root/"wine";self.wine.touch()
        self.server=self.root/"wineserver";self.server.touch();self.server.chmod(0o700)
        self.a=argparse.Namespace(bundle=self.bundle,out=self.out,source=self.source,
                revision="a"*40,software=True,device=None,wine=str(self.wine),
                logical_mib=256,physical_mib=192,arena_mib=96,reserve_mib=None,
                dynamic_present=True,xmem_fixture=True)
        for target,value in [
            ("mvp_runtime.check_revision",None),("mvp_runtime.compiler_identity",None),
            ("mvp_runtime.verify_bundle",{}),("mvp_runtime.shutil.which",str(self.wine)),
        ]:
            p=patch(target,return_value=value);p.start();self.addCleanup(p.stop)

    def fake_build(self,args,**kw):
        self.assertIn("xmem-backing-fake.c",str(args[-3]))
        pathlib.Path(args[-1]).write_bytes(b"synthetic backing fixture")

    def fake_peer(self,host,guest,shaders,out,env,wine,server,**kw):
        self.assertEqual(host,self.bundle/"native-host")
        self.assertEqual(guest,self.out/"synthetic-xmem-stage/xbox-compute-guest.exe")
        self.assertEqual(shaders,self.bundle)
        self.assertEqual(env["WORMHOLE_NATIVE_MVP_XMEM"],"1")
        self.assertEqual(env["WORMHOLE_NATIVE_DYNAMIC_PRESENT"],"1")
        self.assertEqual(env["WORMHOLE_NATIVE_GPU_ARENA_MIB"],"96")
        self.assertEqual(env["WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"],"1")
        self.assertEqual(kw["marker"],mvp.GUEST_MARKER)
        self.assertEqual(len(kw["guest_markers"]),1)
        out.mkdir()
        markers=[s if not s.startswith("V06 GPU_ARENA_CREATE bytes=") else
                 "V06 GPU_ARENA_CREATE bytes=100663296" for s in mvp.HOST_MARKERS]
        markers+=["MVP WSI GENERATION id=1 extent=8x8",
                  "V06 RUNTIME_BUDGET bytes=201326592 logical=268435456",
                  "MVP XMEM PROFILE accepted staged_copy_only=1"]
        if self.omit_marker:markers.remove("V06 COMPUTE_JIT_COMPILE packages=1")
        (out/"host.log").write_text("\n".join(markers)+"\n")
        (out/"guest.log").write_text(mvp.GUEST_MARKER+"\n")
        (out/"wineboot.log").write_text("boot")
        supervisor.atomic_json(out/"supervision.json",{"passed":True,"phase":"complete"})
        return {"passed":True,"phase":"complete"}

    def launch(self,omit=False):
        self.omit_marker=omit
        with patch("mvp_runtime.run",side_effect=self.fake_build),patch(
                "mvp_runtime.supervisor.run_peer",side_effect=self.fake_peer):
            mvp.launch(self.a)

    def test_composed_mode(self):
        self.launch()
        r=json.loads((self.out/"receipt.json").read_text())
        self.assertTrue(r["passed"])
        self.assertTrue(r["dynamic_present"])
        self.assertFalse(r["title_execution_authorized"])
        self.assertEqual(r["capacity_profile"],mvp.capacity_profile(256,192,96,None,True))
        self.assertEqual(r["supervision_sha256"],mvp.sha(self.out/"execution/supervision.json"))
        self.assertEqual(r["synthetic_xmem_sha256"],mvp.sha(self.out/"synthetic-xmem-stage/xmem.dll"))
        self.assertFalse((self.bundle/"xmem.dll").exists())

    def test_required_native_marker_missing(self):
        with self.assertRaisesRegex(RuntimeError,"missing or repeated native marker"):
            self.launch(omit=True)
        self.assertFalse((self.out/"receipt.json").exists())
        self.assertTrue((self.out/"execution/supervision.json").exists())

if __name__=="__main__":
    unittest.main()
