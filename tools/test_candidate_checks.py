import unittest

from candidate_checks import test_counts as totals


class WorkspaceCounts(unittest.TestCase):
    def test_sums_executables_and_doctests(self):
        self.assertEqual(totals("running 3 tests\r\ntest result: ok. 2 passed; 0 failed; 1 ignored; "
                                "0 measured; 0 filtered out;\r\n\nDoc-tests demo\n"
                                "test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured;"),
                         {"passed": 9, "failed": 0, "ignored": 1})

    def test_rejects_empty_or_conflicting_evidence(self):
        for log in ("", "running 3 tests", "test result: ok. 0 passed; 0 failed; 0 ignored;",
                    "test result: ok. 2 passed; 0 failed; 0 ignored;\ntest result: FAILED. 0 passed; 1 failed;",
                    "test result: ok. 3 passed; 2 failed; 0 ignored;"):
            with self.subTest(log=log), self.assertRaises(ValueError):
                totals(log)


if __name__ == "__main__":
    unittest.main()
