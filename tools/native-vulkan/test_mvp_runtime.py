#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Portable tests for consolidated runtime identity and environment policy."""
import json
import pathlib
import tempfile
import unittest

import mvp_runtime as mvp


class ProfileTests(unittest.TestCase):
    def test_isolated_environment(self):
        base = {"PATH": "/bin", "DISPLAY": ":1", "VK_DRIVER_FILES": "/icd.json",
                "WORMHOLE_NATIVE_XBOX_SPARSE": "1", "WORMHOLE_NATIVE_COMPUTE": "0",
                "WORMHOLE_NATIVE_TOKEN": "private", "WORMHOLE_REQUIRE_CPU": "1",
                "WINEPREFIX": "/old", "WINEDLLOVERRIDES": "d3d12=n",
                "PYTHONPATH": "/untrusted"}
        env = mvp.environment(base, pathlib.Path("/receipt"), pathlib.Path("/bundle"),
                              pathlib.Path("/compiler"), False, "10DE:28E1")
        self.assertEqual(env["WORMHOLE_REQUIRE_DEVICE_ID"], "10de:28e1")
        self.assertEqual(env["WINEPREFIX"], "/receipt/wine-prefix")
        self.assertEqual(env["WORMHOLE_NATIVE_SHADER_CACHE"], "/receipt/shader-cache")
        self.assertEqual(env["VK_DRIVER_FILES"], "/icd.json")
        self.assertEqual(env["DISPLAY"], ":1")
        for key, value in mvp.PROFILE.items():
            self.assertEqual(env[key], value)
        for key in ("WORMHOLE_NATIVE_XBOX_SPARSE", "WORMHOLE_NATIVE_TOKEN",
                    "WORMHOLE_REQUIRE_CPU", "WINEDLLOVERRIDES", "PYTHONPATH"):
            self.assertNotIn(key, env)
        software = mvp.environment(env, pathlib.Path("/new"), pathlib.Path("/bundle"),
                                   pathlib.Path("/compiler"), True, None)
        self.assertEqual(software["WORMHOLE_REQUIRE_CPU"], "1")
        self.assertNotIn("WORMHOLE_REQUIRE_DEVICE_ID", software)
        for device in (None, "nvidia", "10de", "10de:28e10"):
            with self.assertRaises(RuntimeError):
                mvp.environment(base, pathlib.Path("/receipt"), pathlib.Path("/bundle"),
                                pathlib.Path("/compiler"), False, device)


class CapacityTests(unittest.TestCase):
    def test_explicit_software_capacity(self):
        p=mvp.capacity_profile(256,192,96,None,True)
        self.assertEqual(p["WORMHOLE_NATIVE_MVP_CAPACITY"],"1")
        self.assertEqual(p["WORMHOLE_NATIVE_GPU_ARENA_MIB"],"96")
        self.assertNotIn("WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB",p)

    def test_explicit_hardware_capacity(self):
        p=mvp.capacity_profile(4096,3072,2048,512,False)
        self.assertEqual(p["WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB"],"512")
        self.assertEqual(p["WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB"],"3072")

    def test_invalid_budget_relationships_and_reserve(self):
        for args in [(None,192,96,None,True),(256,257,96,None,True),
                     (256,159,96,None,True),(8193,4096,2048,None,True),
                     (8192,5000,4096,None,True),(256,192,96,64,True),
                     (4096,3072,2048,None,False),(4096,3072,2048,63,False),
                     (4096,3072,2048,1025,False),(256.0,192,96,None,True)]:
            with self.subTest(args=args), self.assertRaises(RuntimeError):
                mvp.capacity_profile(*args)

class BundleTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.bundle = pathlib.Path(self.temp.name)
        self.revision = "a" * 40
        for name in mvp.FILES:
            p = self.bundle / name
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(name.encode())
        (self.bundle / "native-host").chmod(0o700)
        self.manifest = {"format": mvp.FORMAT, "backend": "native-vulkan",
                         "revision": self.revision, "software": True,
                         "title_execution_authorized": False, "profile": dict(mvp.PROFILE),
                         "compiler": {"commit": mvp.PIN, "tree": mvp.TREE, "translator": mvp.TRANSLATOR},
                         "files": {n: mvp.sha(self.bundle / n) for n in mvp.FILES}}
        self.write_manifest()

    def write_manifest(self):
        (self.bundle / "manifest.json").write_text(json.dumps(self.manifest))

    def verify(self):
        return mvp.verify_bundle(self.bundle, self.revision, True)

    def test_exact_identity(self):
        self.assertEqual(self.verify(), self.manifest)
        with self.assertRaises(RuntimeError):
            mvp.verify_bundle(self.bundle, "b" * 40, True)
        with self.assertRaises(RuntimeError):
            mvp.verify_bundle(self.bundle, self.revision, False)

    def test_mutation(self):
        (self.bundle / "d3d12_xs_native.dll").write_bytes(b"modified")
        with self.assertRaisesRegex(RuntimeError, "hash mismatch"):
            self.verify()

    def test_unexpected_reference_provider(self):
        (self.bundle / "d3d12_xs.dll").write_bytes(b"unexpected")
        with self.assertRaisesRegex(RuntimeError, "file inventory"):
            self.verify()

    def test_symlink_rejected_even_with_matching_hash(self):
        p = self.bundle / "cs.guest"
        saved = self.bundle / "ps.guest"
        p.unlink()
        p.symlink_to(saved)
        self.manifest["files"]["cs.guest"] = mvp.sha(saved)
        self.write_manifest()
        with self.assertRaisesRegex(RuntimeError, "symlink"):
            self.verify()

    def test_profile_mutation(self):
        self.manifest["profile"]["WORMHOLE_NATIVE_COMPUTE"] = "0"
        self.write_manifest()
        with self.assertRaisesRegex(RuntimeError, "profile mismatch"):
            self.verify()

    def test_title_authorization_rejected(self):
        self.manifest["title_execution_authorized"] = True
        self.write_manifest()
        with self.assertRaisesRegex(RuntimeError, "profile mismatch"):
            self.verify()


if __name__ == "__main__":
    unittest.main()
