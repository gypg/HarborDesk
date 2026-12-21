import unittest

from candidate_checks import cli_receipt, test_counts as totals


class WorkspaceCounts(unittest.TestCase):
    def test_media_timing_before_final_receipt_does_not_enter_public_contract(self):
        for timing in (162, 183):
            self.assertEqual(cli_receipt('--music-check', f'sample={timing}\nPASS music controls\n', ''),
                             'PASS music controls')
        for text in ('ok', '', 'PASS ', 'not PASS music', 'PASS music\nlate diagnostic',
                     'FAIL audio\nPASS music', 'PASS first\nPASS music'):
            with self.subTest(text=text), self.assertRaises(ValueError):
                cli_receipt('--music-check', text, '')
        with self.assertRaises(ValueError):
            cli_receipt('--version', 'noise\nHarborDesk', 'HarborDesk')

    def test_sums_executables_and_doctests(self):
        self.assertEqual(totals("running 3 tests\r\ntest result: ok. 2 passed; 0 failed; 1 ignored; "
                                "0 measured; 0 filtered out;\r\n\nDoc-tests demo\n"
                                "running 7 tests\n"
                                "test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured;"),
                         {"passed": 9, "failed": 0, "ignored": 1})

    def test_counts_only_outermost_suite_when_a_test_prints_nested_harness_output(self):
        log = (
            "running 16 tests\n"
            "test tests::parent ... \n"
            "running 1 test\n"
            "test tests::child ... ok\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 15 filtered out;\n"
            "ok\n"
            "test tests::other ... ok\n"
            "test result: ok. 16 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;\n"
        )
        self.assertEqual(totals(log), {"passed": 16, "failed": 0, "ignored": 0})

    def test_rejects_empty_or_conflicting_evidence(self):
        for log in ("", "running 3 tests", "test result: ok. 0 passed; 0 failed; 0 ignored;",
                    "test result: ok. 2 passed; 0 failed; 0 ignored;\ntest result: FAILED. 0 passed; 1 failed;",
                    "running 3 tests\ntest result: ok. 3 passed; 2 failed; 0 ignored; 0 measured;",
                    "running 2 tests\ntest result: ok. 3 passed; 0 failed; 0 ignored; 0 measured;",
                    "running 2 tests\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured;\n"
                    "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;",
                    "running 2 tests\n"
                    "running 1 test\n"
                    "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured;\n"
                    "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured;"):
            with self.subTest(log=log), self.assertRaises(ValueError):
                totals(log)


if __name__ == "__main__":
    unittest.main()
