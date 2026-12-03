# SPDX-License-Identifier: GPL-3.0-only
import pathlib
import tempfile
import unittest
import observe_v07_allocator_implemented as observer

class AllocatorObserverTests(unittest.TestCase):
    def check(self, markers):
        with tempfile.TemporaryDirectory() as temp:
            path=pathlib.Path(temp)
            guest=["V07 RETAIL_TIMESTAMP_FREQUENCY PASS queues=6 hz=1000000000"]+[
                f"V07 GUEST_CLOCK_CALIBRATION PASS queue={i}" for i in range(6)]+list(markers)
            host=["V07 QUEUE_TIMESTAMP_FREQUENCY family=0 valid_bits=64 period_ns=1 hz=1000000000"]*12
            (path/"guest.log").write_text("\n".join(guest)+"\n")
            (path/"host.log").write_text("\n".join(host)+"\n")
            return observer.verify_timestamp_results(path)
    def test_exact_allocator_controls(self):
        result=self.check(observer.ALLOCATOR_MARKERS+observer.ALLOCATOR_PROVIDER_MARKERS)
        self.assertTrue(result["native_allocator_registration_verified"])
        self.assertFalse(result["callback_invocation_verified"])
    def test_missing_provider_registration(self):
        with self.assertRaises(Exception):
            self.check(observer.ALLOCATOR_MARKERS+observer.ALLOCATOR_PROVIDER_MARKERS[:1])
    def test_repeated_control(self):
        with self.assertRaises(Exception):
            self.check(observer.ALLOCATOR_MARKERS+observer.ALLOCATOR_PROVIDER_MARKERS+observer.ALLOCATOR_MARKERS[:1])
    def test_missing_native_control(self):
        with self.assertRaises(Exception):
            self.check(observer.ALLOCATOR_MARKERS[:1]+observer.ALLOCATOR_PROVIDER_MARKERS)
