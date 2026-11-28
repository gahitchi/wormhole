# SPDX-License-Identifier: GPL-3.0-only
import tempfile
import unittest
from pathlib import Path
from preflight_runtime import request_kind, archive_inventory, LINK_INPUTS

class ArchiveTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def linked(self):
        link = self.root / ("_".join(["a"*64,"b"*64,"c"*64]) + ".link")
        link.mkdir()
        for name in LINK_INPUTS:
            (link / name).write_bytes(b"synthetic")
        return link

    def test_pinned_link_representation(self):
        link = self.linked()
        self.assertEqual(request_kind(link), "linked_directory")
        (link / "pixel.cso").unlink()
        self.assertEqual(request_kind(link), "invalid_link_members")

    def test_ordinary_file_and_link_file(self):
        path = self.root / ("d"*64 + ".dxbc")
        path.write_bytes(b"x")
        self.assertEqual(request_kind(path), "ordinary_file")
        fake = path.with_suffix(".link")
        fake.write_bytes(b"x")
        self.assertEqual(request_kind(fake), "invalid_link_not_directory")

    def test_symlinks_and_empty_members_refused(self):
        link = self.linked()
        member = link / "pixel.cso"
        member.unlink()
        member.symlink_to(link / "pixel.dxbc")
        self.assertEqual(request_kind(link), "invalid_link_input")
        member.unlink()
        member.touch()
        self.assertEqual(request_kind(link), "invalid_link_input")
        alias = self.root / "alias.link"
        alias.symlink_to(link, target_is_directory=True)
        self.assertEqual(request_kind(alias), "invalid_symlink")

    def test_inventory_preserves_keys_and_counts(self):
        link = self.linked()
        raw = self.root / ("d"*64 + ".dxbc")
        raw.write_bytes(b"x")
        (self.root / "ignore.txt").touch()
        keys, kinds = archive_inventory(self.root, {".dxbc": "[a-f0-9]{64}", ".link": "[a-f0-9]{64}_[a-f0-9]{64}_[a-f0-9]{64}"})
        self.assertEqual(set(keys), {link.stem, raw.stem})
        self.assertEqual(kinds, {"ordinary_file": 1, "linked_directory": 1})

if __name__ == "__main__":
    unittest.main()
