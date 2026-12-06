#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import tempfile
import unittest
from pathlib import Path
import native_resource_view as r

class NativeResourceView(unittest.TestCase):
    def test_rebind_and_reject(self):
        with tempfile.TemporaryDirectory() as d:
            base=Path(d);old=base/"old";original=base/"original"
            old.mkdir();original.mkdir()
            for root in (old,original):
                (root/r.ENTRY).write_bytes(b"synthetic executable")
                (root/"pack").mkdir()
                (root/"pack"/"world.rpf").write_bytes(b"world" if root==original else b"")
                (root/"appdata.rpf").write_bytes(b"data" if root==original else b"")
            dll=old/"d3d12_xs.dll";dll.write_bytes(b"provider")
            records=[r.record(p) for p in old.iterdir()]
            next(x for x in records if x["name"]==dll.name)["kind"]="provider"
            hashes={r.ENTRY:r.sha(old/r.ENTRY),dll.name:r.sha(dll)}
            with self.assertRaisesRegex(ValueError,"empty"):
                r.validate(records)
            updated,inv=r.rebind(records,hashes,original)
            self.assertEqual(inv,r.validate(updated))
            self.assertEqual(inv["archive_count"],2)
            self.assertEqual((old/"appdata.rpf").stat().st_size,0)
            self.assertEqual(next(x for x in updated if x["name"]==dll.name),
                             next(x for x in records if x["name"]==dll.name))
            self.assertEqual(r.rebind(records,hashes,original,inv)[0],updated)
            with self.assertRaisesRegex(ValueError,"protected"):
                r.rebind(records,dict(hashes,**{"appdata.rpf":"fixture"}),original)
            (original/"pack"/"world.rpf").write_bytes(b"new")
            with self.assertRaisesRegex(ValueError,"inventory changed"):
                r.rebind(records,hashes,original,inv)
            (original/r.ENTRY).write_bytes(b"wrong")
            with self.assertRaisesRegex(ValueError,"identity differs"):
                r.rebind(records,hashes,original)

if __name__=="__main__":
    unittest.main()
