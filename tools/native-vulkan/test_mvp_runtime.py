#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Portable tests for consolidated runtime identity and environment policy."""
import json
import pathlib
import tempfile
import subprocess
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import mvp_runtime as mvp
import test_pe_rpc as rpc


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


class EvidenceTests(unittest.TestCase):
    def setUp(self):
        self.host = "\n".join((*mvp.HOST_MARKERS,
                               "validation_layer spec=1.4.309 implementation=1",
                               "selected_identity vendor=10de device=28e1 type=DISCRETE_GPU driver_version_raw=42 api_version_raw=43")) + "\n"

    def test_exact_hardware_and_validation_identity(self):
        evidence = mvp.host_evidence(self.host, False, "10DE:28E1", "1.4.309")
        self.assertEqual(evidence["selected_device"]["id"], "10de:28e1")
        self.assertEqual(evidence["selected_device"]["driver_version_raw"], 42)
        self.assertEqual(evidence["validation_layer"]["spec"], "1.4.309")

    def test_wrong_version_and_device_rejected(self):
        for software, device, spec in ((False, "10de:9999", None),
                                       (True, None, None),
                                       (False, "10de:28e1", "1.4.308")):
            with self.subTest(software=software, device=device, spec=spec):
                with self.assertRaises(RuntimeError):
                    mvp.host_evidence(self.host, software, device, spec)
        cpu = self.host.replace("DISCRETE_GPU", "CPU")
        self.assertEqual(mvp.host_evidence(cpu, True, None)["selected_device"]["type"], "CPU")
        with self.assertRaises(RuntimeError):
            mvp.host_evidence(cpu, False, "10de:28e1")

    def test_missing_duplicate_and_error_markers_rejected(self):
        for host in (self.host.replace("validation_layer", "missing_layer"),
                     self.host + "validation_layer spec=1.4.309 implementation=1\n",
                     self.host.replace(mvp.HOST_MARKERS[0], ""),
                     self.host + mvp.HOST_MARKERS[0],
                     self.host + "Vulkan validation ERROR\n"):
            with self.subTest(host=host):
                with self.assertRaises(RuntimeError):
                    mvp.host_evidence(host, False, "10de:28e1")

    def test_failure_receipt_preserves_partial_logs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            bundle, out = root / "bundle", root / "run"
            bundle.mkdir()
            (bundle / "manifest.json").write_text("{}")
            args = SimpleNamespace(bundle=bundle, out=out, source=root / "source",
                                   software=False, device="10de:28e1", validation_spec=None,
                                   revision="a" * 40, wine="wine")
            with patch.object(mvp, "verify_bundle"), patch.object(mvp, "compiler_identity"), \
                 patch.object(mvp, "run", side_effect=RuntimeError("wineboot failure")):
                with self.assertRaisesRegex(RuntimeError, "wineboot failure"):
                    mvp.launch(args)
            receipt = json.loads((out / "receipt.json").read_text())
            self.assertFalse(receipt["passed"])
            self.assertFalse(receipt["title_execution_verified"])
            self.assertEqual(receipt["failure"]["stage"], "wineboot")
            self.assertEqual(receipt["wineboot_sha256"], mvp.sha(out / "wineboot.log"))
            self.assertEqual(receipt["logs"], {})
            self.assertEqual(list(out.glob(".receipt-*")), [])

    def test_preflight_refusal_creates_no_run_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            args = SimpleNamespace(bundle=root / "bundle", out=root / "run",
                                   source=root / "source", software=True, device=None,
                                   validation_spec=None, revision="a" * 40, wine="wine")
            with patch.object(mvp, "verify_bundle", side_effect=RuntimeError("bad bundle")), \
                 patch.object(mvp, "run") as run:
                with self.assertRaisesRegex(RuntimeError, "bad bundle"):
                    mvp.launch(args)
                run.assert_not_called()
            self.assertFalse(args.out.exists())


class PeerEvidenceTests(unittest.TestCase):
    def test_timeout_keeps_partial_guest_stdout_and_stderr(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            log = root / "guest.log"
            timeout = subprocess.TimeoutExpired(["wine", "guest.exe"], 30,
                                                output=b"guest began\n",
                                                stderr=b"guest diagnostic\xff\n")
            with patch.object(rpc.subprocess, "run", side_effect=timeout), patch("builtins.print"):
                with self.assertRaises(subprocess.TimeoutExpired):
                    rpc.run_guest(["wine", "guest.exe"], {}, root, 30, log)
            self.assertEqual(log.read_text(), "guest began\nguest diagnostic\ufffd\n")

    def test_success_and_failure_exit_output_retained(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            log = root / "guest.log"
            for status in (0, 7):
                result = subprocess.CompletedProcess(["wine", "guest.exe"], status,
                                                     "stdout\n", "stderr\n")
                with patch.object(rpc.subprocess, "run", return_value=result), patch("builtins.print"):
                    self.assertEqual(rpc.run_guest(["wine", "guest.exe"], {}, root, 30, log),
                                     result)
                self.assertEqual(log.read_text(), "stdout\nstderr\n")

    def test_required_evidence_is_not_an_assertion(self):
        with self.assertRaisesRegex(RuntimeError, "missing"):
            rpc.require(False, "missing")


if __name__ == "__main__":
    unittest.main()
