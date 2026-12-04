# SPDX-License-Identifier: GPL-3.0-only
import unittest
import core_hardware_receipt as receipt

class ReceiptChecks(unittest.TestCase):
    def test_exact_matrix(self):
        rows=["test\tstatus\texit"]+[name+"\tPASS\t0" for name in receipt.CASES]
        receipt.validate_results("\n".join(rows))
        for bad in (rows[:-1],rows+rows[-1:],rows[:1]+rows[2:]+rows[1:2],
                    rows[:-1]+["raster\tFAIL\t1"],rows[:-1]+["raster\tSKIP\t0"]):
            with self.assertRaises(RuntimeError):receipt.validate_results("\n".join(bad))
    def test_raster_split_stream(self):
        data="V07 GENERAL_RASTER MATRIX PASS coordinates=3 families_per_coordinate=2 draws=21 pixels=1344 negatives=2\n"
        full=data+"CORE RASTER_RECEIPT PASS\nHARDWARE_CASE name=raster status=PASS exit=0\n"
        receipt.validate_case_marker("raster",data,full)
        for bad_data,bad_full in (("",full),(data,full.replace("CORE RASTER_RECEIPT PASS\n","")),
            (data,full.replace("status=PASS","status=FAIL")),(data,full+"CORE RASTER_RECEIPT PASS\n")):
            with self.assertRaises(RuntimeError):receipt.validate_case_marker("raster",bad_data,bad_full)
    def test_gpu_identity(self):
        good="selected_identity vendor=10de device=28e1 type=DISCRETE_GPU"
        receipt.validate_gpu_log(good,"ok")
        for bad in ("",good.replace("28e1","a7a8"),good.replace("DISCRETE_GPU","CPU"),
                    good+"\nVulkan validation ERROR",good+"\n"+good.replace("10de","8086")):
            with self.assertRaises(RuntimeError):receipt.validate_gpu_log(bad,"bad")
    def test_raster(self):
        r=dict(receipt.EXPECTED_RASTER,scope="synthetic_vulkan_raster_matrix",
            coordinates=[dict(space=s,register=t,draws=7,pixels=448,validation_errors=0) for s,t in ((3,0),(1,7),(0,19))])
        receipt.validate_raster(r)
        for bad in (dict(r,jit_translation_verified=True),dict(r,validation_errors=1),dict(r,pixels=0)):
            with self.assertRaises(RuntimeError):receipt.validate_raster(bad)

class ObserverInstanceChecks(unittest.TestCase):
    def test_repeated_generation_preserves_previous_observers(self):
        import tempfile
        from pathlib import Path
        from observe_v07_general_engine import write_observer_instance
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            prior=root/"observe_prior.py"
            prior.write_text("x=0\n")
            existing=root/"observe_v07_general_engine_integration.py"
            existing.write_text("x=42\n")
            a=write_observer_instance(prior,"x=1\n")
            b=write_observer_instance(prior,"x=2\n")
            self.assertNotEqual(a,b)
            self.assertEqual(a.parent,root)
            self.assertEqual(b.parent,root)
            self.assertEqual(a.read_text(),"x=1\n")
            self.assertEqual(b.read_text(),"x=2\n")
            self.assertEqual(prior.read_text(),"x=0\n")
            self.assertEqual(existing.read_text(),"x=42\n")
            before=set(root.iterdir())
            with self.assertRaises(SyntaxError):
                write_observer_instance(prior,"if")
            self.assertEqual(set(root.iterdir()),before)

if __name__=="__main__":unittest.main()
