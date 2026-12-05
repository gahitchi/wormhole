# SPDX-License-Identifier: GPL-3.0-only
import struct
import unittest
from unittest.mock import patch
from prepare_captured_graphics_library import choose,pack

class LibraryTests(unittest.TestCase):
    def test_exact_package_bytes(self):
        parts=[b"root",b"vs",b"ps",b"module1",b"module2"]
        self.assertEqual(pack(parts),b"WHPSO1\0\0"+struct.pack("<5I",*map(len,parts))+b"".join(parts))
    def test_unknown_wave_does_not_choose_distinct_modules(self):
        rows=[dict(wave=32,module_sha256="a"),dict(wave=64,module_sha256="b")]
        with patch("prepare_captured_graphics_library.chunks"),patch("prepare_captured_graphics_library.explicit_wave",return_value=None):
            self.assertEqual(choose(b"x",rows),(None,"ambiguous_distinct_modules"))
            rows[1]["module_sha256"]="a"
            self.assertEqual(choose(b"x",rows)[1],"unique_candidate")
    def test_explicit_wave_filters(self):
        rows=[dict(wave=32,module_sha256="a"),dict(wave=64,module_sha256="b")]
        with patch("prepare_captured_graphics_library.chunks"),patch("prepare_captured_graphics_library.explicit_wave",return_value=32):
            self.assertEqual(choose(b"x",rows),(rows[0],"unique_candidate"))
            self.assertEqual(choose(b"x",rows[1:]),(None,"missing_matching_candidate"))

if __name__=="__main__":unittest.main()
