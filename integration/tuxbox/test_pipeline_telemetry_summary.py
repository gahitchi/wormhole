# SPDX-License-Identifier: GPL-3.0-only
import unittest
from summarize_pipeline_telemetry import summarize

def line(pid, ident, size, details):
    return f"TuxBox d3d12_xs: WORMHOLE_PSO pid={pid} id={ident} input_bytes={size} {details}\n"

class TelemetryTests(unittest.TestCase):
    def test_completed_and_denied(self):
        events = [
            line(1,1,524288,"event=admitted admission_us=2 reserved_bytes=524288 reserved_jobs=1 waiters=0"),
            line(1,1,524288,"event=begin active=1 large=1 peak=1 peak_large=1"),
            line(1,2,2,"event=denied admission_us=50 reason=Timeout"),
            line(1,1,524288,"event=end driver_us=123 status=00000000 active=0 large=0 peak=1 peak_large=1"),
        ]
        result = summarize(events)
        self.assertTrue(result["capture_clean"])
        self.assertEqual(result["complete"],2)
        self.assertEqual(result["large_callback_us"]["max"],123)
        self.assertEqual(result["admission_us"]["p95"],50)
        self.assertEqual(result["observed_peak_large"],1)
    def test_incomplete_and_duplicate(self):
        start = line(1,1,1,"event=admitted admission_us=1 reserved_bytes=1 reserved_jobs=1 waiters=0")
        result = summarize([start,start])
        self.assertFalse(result["capture_clean"])
        self.assertEqual(result["incomplete"],1)
        self.assertEqual(result["identical_debug_echoes"],1)
    def test_process_identity_and_spawn_failure(self):
        rows = [line(p,1,1,"event=admitted admission_us=1 reserved_bytes=1 reserved_jobs=1 waiters=0")
                for p in (1,2)]
        rows += [line(p,1,1,"event=spawn_failed") for p in (1,2)]
        result = summarize(rows)
        self.assertTrue(result["capture_clean"])
        self.assertEqual(result["processes"],2)
    def test_wine_escaped_newlines_and_echoes(self):
        rows = [
            line(1,1,524288,"event=admitted admission_us=2 reserved_bytes=524288 reserved_jobs=1 waiters=0"),
            line(1,1,524288,"event=begin active=1 large=1 peak=1 peak_large=1"),
            line(1,2,2,"event=denied admission_us=50 reason=Admission(JobLimit)"),
            line(1,1,524288,"event=end driver_us=123 status=80070057 active=0 large=0 peak=1 peak_large=1"),
        ]
        wine = ['0048:warn:debugstr:OutputDebugStringA "' + row.rstrip("\n") + '\\n"\n' for row in rows]
        result = summarize(wine + [wine[0]])
        self.assertTrue(result["capture_clean"])
        self.assertEqual(result["statuses"], {"80070057": 1})
        self.assertEqual(result["denial_reasons"], {"Admission(JobLimit)": 1})
        self.assertEqual(result["large_callback_us"]["max"],123)
        self.assertEqual(result["identical_debug_echoes"],1)

    def test_truncation_does_not_discard_valid_independent_fields(self):
        rows = [
            line(1,1,524288,"event=admitted admission_us=2 reserved_bytes=524288 reserved_jobs=1 waiters=0"),
            line(1,1,524288,"event=begin active=1 large=1 peak=1 peak_large=1"),
            line(1,1,524288,"event=end driver_us=123 status=80070057 active=0 large=0 peak=1 peak_large=..."),
        ]
        result = summarize(rows)
        self.assertFalse(result["capture_clean"])
        self.assertEqual(result["statuses"], {"80070057": 1})
        self.assertEqual(result["callback_us"]["max"],123)
        self.assertEqual(result["invalid_fields"], {"end.peak_large": 1})

    def test_conflicting_echo_is_not_silently_accepted(self):
        result = summarize([
            line(1,1,1,"event=denied admission_us=12 reason=Timeout"),
            line(1,1,1,"event=denied admission_us=15 reason=Timeout"),
        ])
        self.assertFalse(result["capture_clean"])
        self.assertEqual(result["anomalies"]["conflicting_duplicate_event"], 1)

    def test_ownership_samples_do_not_pollute_callback_capture(self):
        sample = "TuxBox d3d12_xs: WORMHOLE_PSO pid=1 sample=2 unix_ms=3000 acquired_bytes=312 released_bytes=0 acquisitions=1"
        callback = line(1,1,1,"event=denied admission_us=12 reason=Timeout")
        wine = '0048:warn:debugstr:OutputDebugStringA "' + sample + '\\n"\n'
        result = summarize([callback, sample, wine])
        self.assertTrue(result["capture_clean"])
        self.assertEqual(result["attempts"], 1)
        self.assertEqual(result["anomalies"], {})
        self.assertFalse(summarize([sample])["capture_clean"])
        self.assertEqual(summarize([callback, "WORMHOLE_PSO pid=1 id=?"])["anomalies"], {"malformed_prefix":1})

    def test_no_events_is_not_evidence(self):
        self.assertFalse(summarize(["other output"])["capture_clean"])

if __name__ == "__main__":
    unittest.main()
