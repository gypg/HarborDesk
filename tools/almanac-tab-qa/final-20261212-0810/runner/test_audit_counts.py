from pathlib import Path
import tempfile
import unittest

from audit_counts import summarize


class CargoCounts(unittest.TestCase):
    def run_log(self, stdout):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / "stdout.log").write_text(stdout, encoding="utf-8")
            (root / "stderr.log").write_text(
                "     Running unittests src\\lib.rs (C:\\qa\\target\\suite.exe)\n", encoding="utf-8")
            return summarize(root)

    def test_inherited_child_stdout_does_not_increase_top_level_count(self):
        report = self.run_log("\n".join([
            "running 15 tests",
            "test tests::revision_allocator_child_worker ... ok",
            "running 1 test",
            "test tests::revision_allocator_child_worker ... ok",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.01s",
            "test tests::recreated_rule_after_a_new_process_never_reuses_a_stale_revision ... ok",
            "test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.19s",
        ]))
        self.assertEqual(report["raw_summary"]["passed"], 16)
        self.assertEqual(report["top_level_summary"]["passed"], 15)
        self.assertEqual(report["top_level_summary"]["filtered_out"], 0)
        self.assertEqual(report["nested_summary"]["passed"], 1)
        self.assertTrue(report["all_reported_targets_completed"])

    def test_timeout_keeps_unfinished_parent_separate_from_completed_child(self):
        report = self.run_log("\n".join([
            "running 15 tests",
            "running 1 test",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.01s",
            "test tests::parent has been running for over 60 seconds",
        ]))
        self.assertEqual(report["top_level_summary"]["passed"], 0)
        self.assertEqual(report["nested_summary"]["passed"], 1)
        self.assertEqual(len(report["pending_suites"]), 1)
        self.assertFalse(report["all_reported_targets_completed"])


if __name__ == "__main__":
    unittest.main()
