# SPDX-License-Identifier: GPL-3.0-only
import hashlib
import pathlib
import tempfile
import unittest
from verify_full_xmem_receipt import FILES,verify_hashes

class ReceiptHashTests(unittest.TestCase):
    def test_hash_inventory(self):
        with tempfile.TemporaryDirectory() as d:
            root=pathlib.Path(d)
            hashes={}
            for name in FILES:
                p=root/name
                p.parent.mkdir(parents=True,exist_ok=True)
                p.write_bytes(name.encode())
                hashes[name]=hashlib.sha256(name.encode()).hexdigest()
            verify_hashes(root,hashes)
            with self.assertRaisesRegex(ValueError,"inventory"):
                verify_hashes(root,{**hashes,"extra":"x"})
            p=root/"forwarder/xmem.dll"
            p.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError,"artifact changed"):
                verify_hashes(root,hashes)
            p.unlink()
            p.symlink_to(root/"forwarder/wh_actual_xmem.dll")
            with self.assertRaisesRegex(ValueError,"invalid receipt artifact"):
                verify_hashes(root,hashes)
if __name__=="__main__":
    unittest.main()
