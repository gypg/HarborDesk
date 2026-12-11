import json
import unittest

from record_native_candidate import public_native_suite


class PublicNativeSuite(unittest.TestCase):
    def report(self, **case):
        return {
            "exe_sha256": "1" * 64,
            "previous_sha256": "0" * 64,
            "passed": True,
            "cases": {
                "subtask_owners": {
                    "passed": True,
                    "exit_code": 0,
                    "wall_seconds": 0.25,
                    **case,
                }
            },
        }

    def test_distributable_evidence_omits_paths_and_diagnostics(self):
        raw = self.report(
            stderr_excerpt="private local path",
            diagnostic_pid=123,
            stderr_file="somewhere",
        )
        proof = public_native_suite(raw, "1" * 64)
        self.assertEqual(
            set(proof["cases"]["subtask_owners"]),
            {"passed", "exit_code", "wall_seconds"},
        )
        self.assertNotIn("private", json.dumps(proof))
        self.assertEqual(proof, self.report())

    def test_aggregate_pass_cannot_hide_failed_timed_out_or_unstarted_cases(self):
        for bad in [
            {"passed": False},
            {"exit_code": 3},
            {"exit_code": None},
            {"timed_out": True},
            {"normal_exit": False},
            {"wall_seconds": "private"},
        ]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                public_native_suite(self.report(**bad), "1" * 64)
        with self.assertRaises(ValueError):
            public_native_suite(self.report(), "2" * 64)
