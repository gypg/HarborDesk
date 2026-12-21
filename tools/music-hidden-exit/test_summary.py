import json
from pathlib import Path
import tempfile
import unittest

import summarize


class SummaryReadbackTests(unittest.TestCase):
    def test_auxiliary_version_readback_is_not_counted_as_gui_attempt(self):
        with tempfile.TemporaryDirectory(prefix="music-hidden-summary-") as temp:
            root = Path(temp).resolve()
            for name, value in (("version-readback", {"result": "PASS", "checks": []}),
                                ("visible", {"result": "FAIL", "surface": "visible_windows_on_private_desktop_never_activated"})):
                directory = root / name
                directory.mkdir()
                (directory / "result.json").write_text(json.dumps(value), "utf-8")
            self.assertEqual(list(summarize.attempt_rows(root)), ["visible"])

    def test_linked_evidence_detects_changed_bytes(self):
        with tempfile.TemporaryDirectory(prefix="music-hidden-summary-") as temp:
            root = Path(temp).resolve()
            evidence = root / "stack-1.json"
            evidence.write_bytes(b'{"threads":[]}\n')
            link = {"path": evidence.name, "sha256": summarize.sha(evidence)}
            self.assertEqual(summarize.linked_file(root, link), evidence)
            evidence.write_bytes(b'{"threads":[1]}\n')
            with self.assertRaisesRegex(ValueError, "hash mismatch"):
                summarize.linked_file(root, link)

    def test_evidence_links_cannot_escape_case_directory(self):
        with tempfile.TemporaryDirectory(prefix="music-hidden-summary-") as temp:
            root = Path(temp).resolve()
            for name in ("../outside", "/outside", "C:/outside", "..\\outside"):
                with self.subTest(name=name), self.assertRaisesRegex(ValueError, "unsafe evidence"):
                    summarize.linked_file(root, {"path": name, "sha256": "0" * 64})

    def test_native_test_count_requires_unfiltered_hidden_self_check(self):
        native = "test tests::public_window_contract_and_isolated_queue_self_check ... ok\n"
        result = "test result: ok. 19 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 12s"
        self.assertEqual(summarize.native_test_count(native + result), 19)
        for text in (result, native + result.replace("0 filtered out", "1 filtered out"),
                     native + result.replace("0 ignored", "1 ignored"),
                     native + result.replace("0 failed", "1 failed")):
            with self.subTest(text=text), self.assertRaises(ValueError):
                summarize.native_test_count(text)

    def test_missing_other_thread_stack_stays_visible(self):
        with tempfile.TemporaryDirectory(prefix="music-hidden-summary-") as temp:
            root = Path(temp).resolve()
            case = root / "original"
            case.mkdir()
            sample = case / "stack-1.json"
            sample.write_text(json.dumps({"elapsed_seconds": 10, "processes": [{"pid": 1, "threads": [
                {"tid": 2, "stack": {"error": 87}},
                {"tid": 3, "stack": [{"symbol": "CtfImmLastEnabledWndDestroy"}],
                 "wait_chain": [{"kind": 8, "pid": 1, "tid": 4}], "cycle": False},
            ]}]}), "utf-8")
            evidence = summarize.stack_evidence(root, {"case": "original", "stack_samples": [
                {"path": sample.name, "sha256": summarize.sha(sample)}]})
            self.assertEqual(len(evidence), 1)
            self.assertEqual(evidence[0]["other_threads_without_readable_stack"], 1)
            self.assertTrue(evidence[0]["same_process_wait_peer"])

    def test_visible_close_and_ime_evidence_are_required(self):
        row = {"result": "PASS", "exe_sha256": "a" * 64,
               "normal_visible_exit_codes": [0], "forced_owned_cleanup": False,
               "private_desktop_closed": True, "physical_foreground_unchanged": True,
               "wav_exclusive_read_after_close": True,
               "interactive_default_ime_window_present": True,
               "interactive_default_ime_window_still_present": True,
               "checks": [{"action": "natural_end_advances_queue", "result": "PASS"}]}
        self.assertTrue(summarize.visible_pass(row, "a" * 64))
        for field in row:
            changed = dict(row)
            del changed[field]
            with self.subTest(field=field):
                self.assertFalse(summarize.visible_pass(changed, "a" * 64))


if __name__ == "__main__":
    unittest.main()
