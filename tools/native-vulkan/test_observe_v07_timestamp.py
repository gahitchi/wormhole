# SPDX-License-Identifier: GPL-3.0-only
import pathlib
import tempfile
import unittest
import observe_v07_timestamp as observer

class TimestampResultTests(unittest.TestCase):
    def check(self, guest=None, host=None):
        with tempfile.TemporaryDirectory() as temp:
            path=pathlib.Path(temp)
            if guest is None:
                guest=["V07 RETAIL_TIMESTAMP_FREQUENCY PASS queues=6 hz=1000000000"]+[
                    f"V07 GUEST_CLOCK_CALIBRATION PASS queue={i}" for i in range(6)]
            if host is None:
                host=["V07 QUEUE_TIMESTAMP_FREQUENCY family=0 valid_bits=64 period_ns=1 hz=1000000000"]*12
            (path/"guest.log").write_text("\n".join(guest)+"\n")
            (path/"host.log").write_text("\n".join(host)+"\n")
            return observer.verify_timestamp_results(path)
    def test_exact_native_guest_frequency(self):
        self.assertEqual(self.check(), {"frequency_hz":1000000000,"valid_bits":64,"calibration":"PASS","queues":6})
    def test_wrong_frequency(self):
        with self.assertRaises(Exception):
            self.check(host=["V07 QUEUE_TIMESTAMP_FREQUENCY family=0 valid_bits=64 period_ns=2 hz=500000000"]*12)
    def test_duplicate_queue(self):
        with self.assertRaises(Exception):
            self.check(guest=["V07 RETAIL_TIMESTAMP_FREQUENCY PASS queues=6 hz=1000000000"]+
                       ["V07 GUEST_CLOCK_CALIBRATION PASS queue=0"]*6)
    def test_unsupported_is_explicit(self):
        result=self.check(guest=["V07 RETAIL_TIMESTAMP_FREQUENCY PASS queues=6 hz=1000000000"]+
                           [f"V07 GUEST_CLOCK_CALIBRATION UNSUPPORTED queue={i}" for i in range(6)])
        self.assertEqual(result["calibration"],"UNSUPPORTED")
    def test_invalid_width(self):
        with self.assertRaises(Exception):
            self.check(host=["V07 QUEUE_TIMESTAMP_FREQUENCY family=0 valid_bits=0 period_ns=1 hz=1000000000"]*12)
