#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Portable private plan integrity controls; no real title or compiler."""
import json
import pathlib
import tempfile
import unittest
from unittest.mock import patch
import production_launch as launch
import mvp_runtime as mvp
import launch_supervisor as sup

class PlanTests(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root=pathlib.Path(tmp.name)
        self.plan=root/"plan";self.plan.mkdir()
        self.providers=self.plan/"providers";self.providers.mkdir()
        self.bundle=root/"bundle";self.bundle.mkdir()
        self.source=root/"compiler";self.source.mkdir()
        self.module=root/"synthetic.exe";self.module.write_bytes(b"synthetic module")
        (self.providers/"manifest.json").write_text("{}")
        (self.bundle/"manifest.json").write_text("{}")
        self.records=[{"module":self.module.name,"provider_imports":[]}]
        self.data={"format":launch.FORMAT,"revision":"a"*40,"backend":"native-vulkan",
                   "title_execution_authorized":False,"title_execution_verified":False,
                   "dynamic_present":True,"software":True,"device":None,
                   "bundle":str(self.bundle),"source":str(self.source),
                   "modules":[{"path":str(self.module),"sha256":sup.digest(self.module)}],
                   "capacity_profile":mvp.capacity_profile(256,192,96,None,True),
                   "bundle_manifest_sha256":mvp.sha(self.bundle/"manifest.json"),
                   "overlay_manifest_sha256":mvp.sha(self.providers/"manifest.json")}
        self.write()
        for target,value in [
            ("production_launch.mvp.check_revision",None),
            ("production_launch.mvp.compiler_identity",None),
            ("production_launch.overlay.verify_overlay",{"static_imports":self.records}),
            ("production_launch.overlay.native_exports",{}),
            ("production_launch.overlay.xmem_exports",{}),
            ("production_launch.overlay.audit_modules",self.records)
        ]:
            p=patch(target,return_value=value);p.start();self.addCleanup(p.stop)

    def write(self):
        (self.plan/"plan.json").write_text(json.dumps(self.data))

    def test_exact_plan(self):
        data,bundle,source=launch.verify_plan(self.plan)
        self.assertEqual((data,bundle,source),(self.data,self.bundle,self.source))

    def test_module_mutation(self):
        self.module.write_bytes(b"changed")
        with self.assertRaisesRegex(RuntimeError,"private module changed"):
            launch.verify_plan(self.plan)

    def test_manifest_mutation(self):
        (self.providers/"manifest.json").write_text('{"changed":true}')
        with self.assertRaisesRegex(RuntimeError,"provider manifest changed"):
            launch.verify_plan(self.plan)

    def test_title_authorization_rejected(self):
        self.data["title_execution_authorized"]=True;self.write()
        with self.assertRaisesRegex(RuntimeError,"invalid plan identity"):
            launch.verify_plan(self.plan)

    def test_capacity_tamper(self):
        self.data["capacity_profile"]["WORMHOLE_NATIVE_GPU_ARENA_MIB"]="0096";self.write()
        with self.assertRaisesRegex(RuntimeError,"invalid capacity profile"):
            launch.verify_plan(self.plan)

    def test_extra_file_rejected(self):
        (self.plan/"other.exe").touch()
        with self.assertRaisesRegex(RuntimeError,"unexpected plan contents"):
            launch.verify_plan(self.plan)

if __name__=="__main__":
    unittest.main()
