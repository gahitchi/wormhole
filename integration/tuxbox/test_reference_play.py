# SPDX-License-Identifier: GPL-3.0-only
import tempfile
from pathlib import Path
import unittest
from unittest.mock import patch
import reference_play as r

class ReferencePlay(unittest.TestCase):
    def test_exact_provider_matching_and_native_isolation(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);source=root/"source";package=root/"stage";original=root/"original"
            for name,rel in r.PROVIDERS.items():
                p=source/"build"/rel;p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(name.encode())
                package.mkdir(exist_ok=True);(package/name).write_bytes(name.encode())
            (source/"tuxbox.py").touch();(package/r.EXE).touch()
            self.assertTrue(r.matching(source,package))
            with patch.object(r,"source_revision",return_value=r.PIN):
                self.assertEqual(r.locate(root,original,source,package),[(source,package,r.PIN)])
                self.assertEqual(r.locate(root,package,source,package),[])
                (package/"d3d12_xs.dll").write_bytes(b"native")
                self.assertEqual(r.locate(root,original,source,package),[])
            args=r.command(Path("/python"),source,package,Path("/proton"),Path("/prefix"),root/"log",False)
            self.assertIn("--offline",args);self.assertIn("--require-current-provider",args)
            self.assertEqual(args[-1],str(package/r.EXE))
            self.assertNotIn("--prepare-only",args)
            with patch.dict("os.environ",{"WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT":"bad","TUXBOX_XSHADER":"wrong"}):
                env=r.environment(root)
                self.assertNotIn("WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT",env)
                self.assertNotIn("TUXBOX_XSHADER",env)
                self.assertEqual(env["TUXBOX_LARGE_COMPILES"],"1")
if __name__=="__main__":unittest.main()
