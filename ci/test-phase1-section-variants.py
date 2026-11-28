#!/usr/bin/env python3
"""Exercise both exact public source variants, reject a changed function."""
import hashlib
from pathlib import Path
import subprocess
import sys
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"integration/tuxbox"))
import prepare_phase1_memory as m

UPSTREAM = Path(sys.argv.pop(1))

class SectionPort(unittest.TestCase):
    def source(self, pin):
        return subprocess.check_output(["git","-C",str(UPSTREAM),"show",f"{pin}:{m.X}"]).decode()

    def test_exact_variants(self):
        for pin, expected in (
            ("4907e11072230a2b6256c969dbd00b6180289df6", m.OLD_HANDLE),
            (m.XMEM_PIN, m.LOCAL_HANDLE),
        ):
            with self.subTest(pin=pin):
                old = self.source(pin)
                self.assertIn(expected,old)
                new = m.prepare_xmem(old)
                self.assertEqual(new.count(m.NEW_HANDLE),1)
                self.assertEqual(new.count("init: std::sync::Mutex<()>,"),1)
                self.assertEqual(new.count("init: std::sync::Mutex::new(()),"),1)
                restored = new.replace(m.NEW_HANDLE,expected).replace(
                    "\n    init: std::sync::Mutex<()>,","").replace(
                    "\n            init: std::sync::Mutex::new(()),","")
                self.assertEqual(restored,old)
                with self.assertRaises(ValueError):
                    m.prepare_xmem(old.replace(expected,expected.replace("ptr::null(),","ptr::null_mut(),",1)))
                with self.assertRaises(ValueError):
                    m.prepare_xmem(new)

if __name__=="__main__":
    unittest.main()
