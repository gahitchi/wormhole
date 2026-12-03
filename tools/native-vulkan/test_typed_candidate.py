#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import pathlib
import tempfile
import unittest
from unittest.mock import patch
import typed_candidate as tc

class Candidate(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=pathlib.Path(tmp.name)
        self.bundle=self.root/"bundle"
        self.bundle.mkdir()
        self.rev="a"*40
        self.run_id="12345"
        for name in tc.FILES:
            (self.bundle/name).write_bytes(b"synthetic fixture")
        (self.bundle/"REVISION").write_text(self.rev+"\n")
        (self.bundle/"BUILD-INFO").write_text("run_id="+self.run_id+"\nrun_attempt=1\nqualification=software-vulkan-only\nrustc 1.85.1 test\nMinGW test\nglslc test\n")
        self.seal()
        p=patch("typed_candidate.native_exports",return_value={})
        self.exports=p.start()
        self.addCleanup(p.stop)

    def seal(self):
        (self.bundle/"SHA256SUMS").write_text("".join(
            tc.sha(self.bundle/n)+"  "+n+"\n" for n in sorted(tc.FILES)))

    def verify(self):
        return tc.verify_bundle(self.bundle,self.rev,self.run_id)

    def test_exact_inventory(self):
        result=self.verify()
        self.assertEqual(set(result["files"]),tc.FILES)
        self.assertEqual(result["qualification"],"software-vulkan-only")
        self.assertFalse(result["hardware_verified"])
        self.assertFalse(result["title_execution_verified"])
        self.exports.assert_called_once_with(self.bundle/"d3d12_xs.dll",bvh_extension=True)

    def test_mutated_binary(self):
        (self.bundle/"native-host").write_bytes(b"modified")
        with self.assertRaisesRegex(RuntimeError,"hash mismatch"):
            self.verify()

    def test_resealed_wrong_revision(self):
        (self.bundle/"REVISION").write_text("b"*40+"\n")
        self.seal()
        with self.assertRaisesRegex(RuntimeError,"revision mismatch"):
            self.verify()

    def test_resealed_wrong_run(self):
        p=self.bundle/"BUILD-INFO"
        p.write_text(p.read_text().replace(self.run_id,"999"))
        self.seal()
        with self.assertRaisesRegex(RuntimeError,"build identity mismatch"):
            self.verify()

    def test_duplicate_checksum(self):
        p=self.bundle/"SHA256SUMS"
        p.write_text(p.read_text()+p.read_text().splitlines()[0]+"\n")
        with self.assertRaisesRegex(RuntimeError,"duplicate"):
            self.verify()

    def test_extra_file(self):
        (self.bundle/"xmem.dll").write_bytes(b"not part of bundle")
        with self.assertRaisesRegex(RuntimeError,"inventory mismatch"):
            self.verify()

    def test_symlink(self):
        p=self.bundle/"native-host"
        content=p.read_bytes()
        p.unlink()
        target=self.root/"external"
        target.write_bytes(content)
        p.symlink_to(target)
        with self.assertRaisesRegex(RuntimeError,"invalid candidate file"):
            self.verify()

    def test_legacy_candidate_missing_loader_rejected(self):
        (self.bundle/"typed-loader-control.exe").unlink()
        with self.assertRaisesRegex(RuntimeError,"inventory mismatch"):
            self.verify()

    def test_checksum_path_escape(self):
        p=self.bundle/"SHA256SUMS"
        p.write_text(p.read_text()+"0"*64+"  ../untrusted\n")
        with self.assertRaisesRegex(RuntimeError,"invalid candidate checksum"):
            self.verify()

if __name__=="__main__":
    unittest.main()
