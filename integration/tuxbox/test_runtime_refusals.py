# SPDX-License-Identifier: GPL-3.0-only
import tempfile
import unittest
from pathlib import Path
from rank_runtime_refusals import rank

class LedgerTests(unittest.TestCase):
    def test_definite_missing_only_and_oom_exclusion(self):
        with tempfile.TemporaryDirectory() as t:
            root=Path(t)
            cache=root/"cache"; cache.mkdir()
            archive=root/"archive"; archive.mkdir()
            a,b,c="a"*64,"b"*64,"c"*64
            for key in (a,b,c):
                (cache/(key+".unsupported")).write_text(key)
                (cache/(key+".reason")).write_text("unsupported vector op")
                (archive/(key+".dxbc")).write_bytes(b"synthetic")
            header="count\toutcome\tpath\tstages\n"
            lines=[header,
                f"10\t0x80004001\tcompute\tCS.missing={a}\n",
                f"20\t0x80070057\tgraphics\tVS.missing={b} VS.used={c} PS.missing={a}\n",
                f"100\t0x8007000e\tcompute\tCS.missing={c}\n",
                "4\tnot listed\t-\t-\n"]
            report,selection=rank(lines,cache,archive,[("vector_op","unsupported vector op")],16)
            self.assertEqual(report["total_recorded_events"],134)
            self.assertEqual(report["excluded_non_shader_outcome_events"],104)
            self.assertEqual(report["refusal_bucket_event_exposures_nonexclusive"],{"vector_op":30})
            self.assertEqual(selection["requests"],[a+".dxbc"])

    def test_bad_rows_do_not_produce_worklist(self):
        with tempfile.TemporaryDirectory() as t:
            root=Path(t)
            with self.assertRaises(ValueError):
                rank(["count\toutcome\tpath\tstages\n","bad\n"],root,root,[],16)

if __name__ == "__main__":
    unittest.main()
