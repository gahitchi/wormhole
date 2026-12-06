#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import unittest
from types import SimpleNamespace
import native_memory_profile as m

class MemoryProfileTests(unittest.TestCase):
    def test_exact_environment_rewrite(self):
        source='old.sup.run_peer(1,2,3,4,env,6,7, marker="test")'
        for profile in ("deferred","split"):
            calls=[]
            namespace=dict(old=SimpleNamespace(sup=SimpleNamespace(run_peer=lambda *a,**k:calls.append((a,k)))),
                           env={"other":"retained","WORMHOLE_NATIVE_SPLIT_IMAGE_HEAPS":"invalid"})
            exec(m.wrap_environment(source,profile),namespace)
            self.assertEqual(len(calls),1)
            args,kwargs=calls[0]
            self.assertEqual(args[:4],(1,2,3,4))
            self.assertEqual(args[5:],(6,7))
            self.assertEqual(kwargs,{"marker":"test"})
            self.assertEqual(args[4],{"other":"retained",**m.flags(profile)})
            self.assertEqual(namespace["env"]["WORMHOLE_NATIVE_SPLIT_IMAGE_HEAPS"],"invalid")
        self.assertEqual(m.wrap_environment(source,"baseline"),source)
        with self.assertRaisesRegex(RuntimeError,"ambiguous"):
            m.wrap_environment(source+"\n"+source,"split")
        with self.assertRaisesRegex(RuntimeError,"unknown"):
            m.flags("other")
    def test_control_requires_actual_success(self):
        name=next(iter(m.CASES))
        valid=m.CASES[name]+"\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n"
        seen=[]
        m.validate_control(name,valid,lambda d,n:seen.append(n))
        self.assertEqual(seen,[name])
        with self.assertRaisesRegex(RuntimeError,"marker"):
            m.validate_control(name,valid+valid,lambda *_:None)
        with self.assertRaisesRegex(RuntimeError,"complete"):
            m.validate_control(name,m.CASES[name],lambda *_:None)

if __name__=="__main__":
    unittest.main()
