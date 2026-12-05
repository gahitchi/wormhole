# SPDX-License-Identifier: GPL-3.0-only
import struct
import unittest
from unittest.mock import patch
from prepare_captured_graphics_library import choose,pack,combined_graphics_records,sha
from replay_title_pipelines import MAGIC
from captured_graphics_abi import unpack_package,stage_info,pack_semantic,semantic_map

class LibraryTests(unittest.TestCase):
    def test_exact_package_bytes(self):
        parts=[b"root",b"vs",b"ps",b"module1",b"module2"]
        self.assertEqual(pack(parts),b"WHPSO1\0\0"+struct.pack("<5I",*map(len,parts))+b"".join(parts))
    def test_exact_package_roundtrip_and_bad_extent(self):
        parts=[b"r",b"v",b"p",b"vs",b"ps"]
        self.assertEqual(unpack_package(pack(parts)),parts)
        wire=struct.pack("<I",0)
        self.assertEqual(unpack_package(pack_semantic(parts,wire)),parts+[wire])
        with self.assertRaises(RuntimeError):unpack_package(pack(parts)+b"x")
    def test_semantics_are_explicit_not_ordinal(self):
        # Original semantic POSITION index 2, original register 7.
        # Translator explicitly maps it to location 4 (not register 7).
        name=b"POSITION\0"
        raw=struct.pack("<2I",1,8)+struct.pack("<5I",32,2,0,3,7)+b"\x0f\x0f\0\0"+name
        w=[0x07230203,0x00010300,0,8,0,(6<<16)|15,0,1,0x6e69616d,0,3,
           (4<<16)|59,2,3,1,(4<<16)|71,3,30,4]
        semantic=b"POSITION2\0";semantic+=b"\0"*((-len(semantic))%4)
        words=list(struct.unpack("<"+"I"*(len(semantic)//4),semantic))
        with patch("captured_graphics_abi.chunks",return_value={b"ISGN":raw}):
            with self.assertRaises(RuntimeError):semantic_map(b"x",struct.pack("<"+"I"*len(w),*w))
            w.extend([((3+len(words))<<16)|5632,3,5635,*words])
            m=semantic_map(b"x",struct.pack("<"+"I"*len(w),*w))
            self.assertEqual(struct.unpack_from("<4I",m),(1,4,2,8))
            self.assertEqual(m[16:24],b"POSITION")
    def test_guest_profiles_are_replayed_and_deduplicated(self):
        pair=("r","v","p")
        def rec(body,mask=50):
            return (sha(MAGIC+struct.pack("<3I",mask,112,len(body))+body),mask,112,body)
        host=rec(b"ordinary")
        guest=[(sha(b"ordinary"),b"ordinary",pair),(sha(b"guest-only"),b"guest-only",pair)]
        merged,added=combined_graphics_records([(host,pair)],guest)
        self.assertEqual((len(merged),added),(2,1))
        self.assertEqual(merged[1],(rec(b"guest-only"),pair))
        with self.assertRaises(RuntimeError):
            combined_graphics_records([(host,pair),(rec(b"other",18),pair)],guest)
        with self.assertRaises(RuntimeError):
            combined_graphics_records([(host,pair)],[("invalid",b"guest-only",pair)])
    def test_explicit_zero_input_map(self):
        w=[0x07230203,0x00010300,0,8,0,(5<<16)|15,0,1,0x6e69616d,0]
        with patch("captured_graphics_abi.signature",side_effect=RuntimeError("no named signature")):
            self.assertEqual(semantic_map(b"x",struct.pack("<"+"I"*len(w),*w)),b"\x00"*4)
        w[5]=(6<<16)|15
        w.extend([3,(4<<16)|59,2,3,1])
        with self.assertRaises(RuntimeError):
            semantic_map(b"x",struct.pack("<"+"I"*len(w),*w))
    def test_push_constants_classification(self):
        # Structural parser fixture, not executable SPIR-V.
        w=[0x07230203,0x00010300,0,8,0,(5<<16)|15,0,1,0x6e69616d,0,(4<<16)|59,2,3,9]
        self.assertTrue(stage_info(struct.pack("<"+"I"*len(w),*w))["push"])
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
