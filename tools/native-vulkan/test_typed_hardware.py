#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import importlib.util
import pathlib
import unittest
import qualify_typed_hardware as hw

spec=importlib.util.spec_from_file_location("public_runner",pathlib.Path(__file__).resolve().parents[2]/"guest/run-typed-guest-e2e.py")
runner=importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)

class Hardware(unittest.TestCase):
    def test_selectors_are_exclusive(self):
        base={"WORMHOLE_REQUIRE_CPU":"1","WORMHOLE_REQUIRE_DEVICE_ID":"ffff:ffff",
              "WORMHOLE_NATIVE_TOKEN":"private","WINEPREFIX":"/private/test"}
        env=runner.fixture_environment(base,"10de:28e1")
        self.assertEqual(env["WORMHOLE_REQUIRE_DEVICE_ID"],"10de:28e1")
        self.assertNotIn("WORMHOLE_REQUIRE_CPU",env)
        self.assertNotIn("WORMHOLE_NATIVE_TOKEN",env)
        self.assertEqual(env["WINEPREFIX"],"/private/test")
        cpu=runner.fixture_environment(base)
        self.assertEqual(cpu["WORMHOLE_REQUIRE_CPU"],"1")
        self.assertNotIn("WORMHOLE_REQUIRE_DEVICE_ID",cpu)
        with self.assertRaises(RuntimeError): runner.fixture_environment(base,"auto")

    def test_device_receipt(self):
        actual="selected_identity vendor=10de device=28e1 type=DISCRETE_GPU driver_version_raw=42 api_version_raw=43"
        marker="V07 FIXTURE_DEVICE_PASS mode=compute selector=10de:28e1"
        text=actual+"\n"+marker+"\n"
        self.assertEqual(hw.verify_log(text,"10de:28e1","compute"),actual)
        self.assertEqual(runner.selected_device(text,"10de:28e1"),actual)
        for bad in (text.replace("28e1","9999"),text.replace("DISCRETE_GPU","CPU"),
                    text+marker+"\n",text+actual+"\n",text+"Vulkan validation ERROR\n"):
            with self.subTest(bad=bad),self.assertRaises(RuntimeError):
                hw.verify_log(bad,"10de:28e1","compute")

    def test_complete_mode_inventory(self):
        self.assertEqual(len(hw.MODES),18)
        self.assertEqual(len(set(hw.MODES)),18)
        self.assertIn("mixed-present",hw.MODES)
        bundle=pathlib.Path("/bundle")
        out=pathlib.Path("/out")
        cmd=hw.command(bundle,out,"10de:28e1","compute")
        self.assertIn(str(bundle/"typed-guest-e2e.exe"),cmd)
        self.assertEqual(cmd[-2:],["--device","10de:28e1"])
        self.assertIn(str(bundle/"typed-texture-e2e.exe"),hw.command(bundle,out,"10de:28e1","mixed-present"))
        with self.assertRaises(RuntimeError): hw.command(bundle,out,"10de:28e1","unknown")

if __name__=="__main__":
    unittest.main()
