#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import json
import pathlib
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch
import typed_launch_plan as plan
import mvp_runtime as mvp

class LaunchPlan(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=pathlib.Path(tmp.name)
        self.cap=mvp.capacity_profile(4096,3072,2048,512,False)
        self.paths=[self.root/name for name in ("compute.pkg","bindings.json","raster.whpso","compiler","cache")]

    def env(self,cap=None,device="10de:28e1"):
        return plan.planned_environment(self.cap if cap is None else cap,device,*self.paths)

    def test_explicit_hardware_profile(self):
        env=self.env()
        self.assertEqual(env["WORMHOLE_REQUIRE_DEVICE_ID"],"10de:28e1")
        self.assertNotIn("WORMHOLE_REQUIRE_CPU",env)
        self.assertNotIn("WORMHOLE_NATIVE_TOKEN",env)
        self.assertNotIn("WORMHOLE_NATIVE_PORT",env)
        self.assertNotIn("WORMHOLE_NATIVE_ASYNC_COMPUTE",env)
        self.assertEqual(env["WORMHOLE_NATIVE_RETAIL_TYPED_MIXED"],"1")
        self.assertEqual(env["WORMHOLE_NATIVE_MVP_XMEM"],"1")
        self.assertEqual(env["WORMHOLE_NATIVE_RETAIL_COMPUTE"],str(self.paths[0]))
        self.assertEqual(env["WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB"],"3072")

    def test_capacity_changes_rejected(self):
        for cap in (dict(self.cap,WORMHOLE_NATIVE_ASYNC_COPY="1"),
                    dict(self.cap,WORMHOLE_NATIVE_GPU_ARENA_MIB="0300"),
                    dict(self.cap,WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB="100")):
            with self.subTest(cap=cap),self.assertRaises(RuntimeError):
                self.env(cap)
        with self.assertRaises(RuntimeError):
            self.env(device="auto")

    def test_relative_package_rejected(self):
        self.paths[0]=pathlib.Path("relative.pkg")
        with self.assertRaisesRegex(RuntimeError,"absolute"):
            self.env()

    def test_private_input_extent(self):
        self.paths[0].write_bytes(b"fixture")
        self.assertEqual(plan.private_input(self.paths[0],8)["bytes"],7)
        with self.assertRaises(RuntimeError):
            plan.private_input(self.paths[0],6)
        link=self.root/"link"
        link.symlink_to(self.paths[0])
        with self.assertRaises(RuntimeError):
            plan.private_input(link,8)

    def audit(self,report):
        with patch("typed_launch_plan.subprocess.run",return_value=SimpleNamespace(stdout=json.dumps(report).encode())) as runner:
            result=plan.inventory_audit(self.root,*self.paths[:2])
            self.assertEqual(runner.call_args.kwargs["env"],{"PATH":plan.os.defpath,"LC_ALL":"C"})
            return result

    def report(self):
        return {"schema":1,"scope":"static_admission_only","identities":2,"physical_plans":1,
                "static_profile_candidates":1,"gpu_execution_verified":False,
                "entries":[{"index":0,"physical_plan":True,"static_profile_candidate":True,"blockers":[]},
                           {"index":1,"physical_plan":False,"static_profile_candidate":False,"blockers":["no_physical_plan"]}]}

    def test_incomplete_inventory_is_evidence_not_hardware_acceptance(self):
        r=self.report()
        self.assertEqual(self.audit(r),r)

    def test_invalid_inventory_rejected(self):
        for key,value in (("gpu_execution_verified",True),("static_profile_candidates",2),("identities",3)):
            with self.subTest(key=key),self.assertRaises(RuntimeError):
                self.audit(dict(self.report(),**{key:value}))

if __name__=="__main__":
    unittest.main()
