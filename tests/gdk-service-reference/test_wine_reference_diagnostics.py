# SPDX-License-Identifier: GPL-3.0-only
import unittest
from wine_reference import classify_diagnostics

class ReferenceDiagnosticsTests(unittest.TestCase):
    def test_debug_notifications_not_loader_failures(self):
        rows=["trace:seh:dispatch_exception code=40010006",
              "trace:seh:dispatch_exception code=4001000a",
              "application result status=80004005"]
        self.assertEqual(classify_diagnostics(rows),([],2))
    def test_real_diagnostics_and_deduplication(self):
        rows=["err:module:import_dll Library Missing.dll (needed by app) not found",
              "err:module:load status=c0000135",
              "trace:seh:dispatch_exception code=c0000005",
              "trace:seh:dispatch_exception code=c0000005"]
        diagnostics,debug=classify_diagnostics(rows)
        self.assertEqual(debug,0)
        self.assertEqual([d["kind"] for d in diagnostics],
                         ["missing_import","loader_error","exception_trace"])
    def test_bounded_unique_records(self):
        rows=[f"trace:seh:dispatch_exception code={n:08x}" for n in range(40)]
        self.assertEqual(len(classify_diagnostics(rows)[0]),24)

if __name__=="__main__":
    unittest.main()
