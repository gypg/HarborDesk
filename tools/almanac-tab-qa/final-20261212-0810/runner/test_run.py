import unittest

from run import counts


class Counters(unittest.TestCase):
    def test_completed_suites_include_failures_and_existing_ignored_counts(self):
        text = "\n".join([
            "test result: ok. 13 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.2s",
            "test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 2 filtered out; finished in 1.2s",
        ])
        self.assertEqual(counts(text), dict(passed=17, failed=1, ignored=2, measured=0, filtered_out=2))

    def test_running_or_timed_out_tests_do_not_count_as_completed(self):
        self.assertEqual(counts("running 1 test\ntest sample has been running for over 60 seconds"),
                         dict(passed=0, failed=0, ignored=0, measured=0, filtered_out=0))


if __name__ == "__main__":
    unittest.main()
