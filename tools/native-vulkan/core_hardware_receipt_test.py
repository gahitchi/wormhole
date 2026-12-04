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

if __name__=="__main__":unittest.main()
