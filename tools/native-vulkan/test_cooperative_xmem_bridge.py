# SPDX-License-Identifier: GPL-3.0-only
import unittest
from build_cooperative_xmem_bridge import render,render_import_thunks,CONTROL
from plan_xmem_bridge import EXTENSIONS
class RenderTests(unittest.TestCase):
    def test_exact(self):
        d,h,m=render({"XMemVirtualAlloc":35,"WhSyntheticOther":1})
        self.assertIn("XMemVirtualAlloc @35",d)
        self.assertIn("WhSyntheticOther=wh_actual_xmem.WhSyntheticOther @1",d)
        self.assertIn('{"XMemVirtualAlloc",35}',h)
        self.assertEqual(len(m),2+len(CONTROL)+len(EXTENSIONS))
    def test_import_thunks(self):
        d,h,m,i,a=render_import_thunks({"XMemVirtualAlloc":35,"WhSyntheticOther":1})
        self.assertIn("WhSyntheticOther=wh_bridge_1 @1",d)
        self.assertIn("WhSyntheticOther @1 NONAME",i)
        self.assertNotIn("XMemVirtualAlloc",i)
        self.assertIn("jmp *__imp_WhSyntheticOther(%rip)",a)
        self.assertIn("XMemVirtualAlloc @35",d)
        self.assertEqual(len(m),2+len(CONTROL)+len(EXTENSIONS))
    def test_collision(self):
        with self.assertRaises(ValueError):
            render({"XMemVirtualAlloc":35,"Other":4100})
        with self.assertRaises(ValueError):
            render({"XMemVirtualAlloc":35,"WormholeVirtualFreeV1":17})
if __name__=="__main__":
    unittest.main()
