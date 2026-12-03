# SPDX-License-Identifier: GPL-3.0-only
import pathlib
import tempfile
import unittest
import observe_v07_slot71 as observer

class Slot71ObserverTests(unittest.TestCase):
    def check(self, markers, dword=None):
        if dword is None:dword=observer.DWORD_MARKERS+observer.DWORD_PROVIDER_MARKERS*2
        with tempfile.TemporaryDirectory() as temp:
            path=pathlib.Path(temp)
            guest=["V07 RETAIL_TIMESTAMP_FREQUENCY PASS queues=6 hz=1000000000"]+[
                f"V07 GUEST_CLOCK_CALIBRATION PASS queue={i}" for i in range(6)]
            guest+=list(observer.ALLOCATOR_MARKERS+observer.ALLOCATOR_PROVIDER_MARKERS)+list(markers)+list(dword)
            host=["V07 QUEUE_TIMESTAMP_FREQUENCY family=0 valid_bits=64 period_ns=1 hz=1000000000"]*12
            (path/"guest.log").write_text("\n".join(guest)+"\n")
            (path/"host.log").write_text("\n".join(host)+"\n")
            return observer.verify_timestamp_results(path)
    def test_exact_controls(self):
        result=self.check(observer.POOL_MARKERS+observer.POOL_PROVIDER_MARKERS*4)
        self.assertTrue(result["native_pool_reset_control_verified"])
        self.assertEqual(result["pool_reset_counts"],{"direct":4,"compute":4})
        self.assertFalse(result["callback_invocation_verified"])
    def test_missing_control(self):
        with self.assertRaises(Exception):
            self.check(observer.POOL_MARKERS[:1]+observer.POOL_PROVIDER_MARKERS*4)
    def test_missing_provider_reset(self):
        with self.assertRaises(Exception):
            self.check(observer.POOL_MARKERS+observer.POOL_PROVIDER_MARKERS*3)
    def test_duplicate_provider_reset(self):
        with self.assertRaises(Exception):
            self.check(observer.POOL_MARKERS+observer.POOL_PROVIDER_MARKERS*4+observer.POOL_PROVIDER_MARKERS[:1])
    def test_repeated_control(self):
        with self.assertRaises(Exception):
            self.check(observer.POOL_MARKERS*2+observer.POOL_PROVIDER_MARKERS*4)

    def test_exact_dword_controls(self):
        result=self.check(observer.POOL_MARKERS+observer.POOL_PROVIDER_MARKERS*4)
        self.assertTrue(result['native_dword_control_verified'])
        self.assertEqual(result['dword_counts'],{'direct':2,'compute':2})
    def test_missing_dword(self):
        with self.assertRaises(Exception):
            self.check(observer.POOL_MARKERS+observer.POOL_PROVIDER_MARKERS*4,observer.DWORD_MARKERS)
    def test_duplicate_dword(self):
        with self.assertRaises(Exception):
            self.check(observer.POOL_MARKERS+observer.POOL_PROVIDER_MARKERS*4,observer.DWORD_MARKERS+observer.DWORD_PROVIDER_MARKERS*3)
