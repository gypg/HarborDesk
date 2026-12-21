"""Pure harness contracts; native evidence comes from run.py's actual EXE run."""

import importlib.util
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
SPEC = importlib.util.spec_from_file_location("update_failure34_run", Path(__file__).with_name("run.py"))
qa = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(qa)


class Contracts(unittest.TestCase):
    def test_exact_version_never_normalizes_development_metadata(self):
        got = dict(exit_code=0, stdout=qa.PREFIX + "0.6.0-preview.34+taskbar-entry.2", stderr="")
        with self.assertRaises(qa.Failure):
            qa.validate_identity(got, qa.PREFIX + "0.6.0-preview.34")
        self.assertEqual(qa.validate_identity(got, got["stdout"]), "0.6.0-preview.34+taskbar-entry.2")

    def test_version_rejects_error_output_or_failed_process(self):
        for changes in ({"exit_code": 1}, {"stderr": "failed"}, {"stdout": "0.6.0-preview.34"}):
            got = dict(exit_code=0, stdout=qa.PREFIX + "0.6.0-preview.34", stderr="")
            got.update(changes)
            with self.assertRaises(qa.Failure):
                qa.validate_identity(got, qa.PREFIX + "0.6.0-preview.34")

    def test_hidden_receipt_is_strict_and_retains_its_evidence_level(self):
        got = dict(exit_code=0, stdout=qa.SELF_CHECK, stderr="")
        coverage = qa.validate_self_check(got)
        self.assertFalse(coverage["real_http_failure"])
        self.assertFalse(coverage["real_package_failure"])
        self.assertFalse(coverage["production_current_version_injected"])
        for changes in ({"exit_code": 1}, {"stderr": "warning"}, {"stdout": "PASS"}):
            with self.assertRaises(qa.Failure):
                qa.validate_self_check(dict(got, **changes))

    def test_aggregate_pass_is_partial_and_cannot_claim_install_rollback(self):
        cases = {key: {"status": "passed"} for key in qa.REQUIRED}
        got = qa.evidence_summary(cases)
        self.assertTrue(got["passed"])
        self.assertEqual(got["overall_status"], "partial")
        self.assertFalse(got["release_qualification"])
        self.assertTrue(got["evidence_layers"]["download_install_failure_and_automatic_rollback"].startswith("not_run"))

    def test_failed_or_blocked_cases_never_become_a_pass(self):
        for state in ("failed", "blocked"):
            cases = {key: {"status": "passed"} for key in qa.REQUIRED}
            cases["candidate_dock_after_failure"]["status"] = state
            self.assertFalse(qa.evidence_summary(cases)["passed"])

    def test_missing_or_extra_cases_are_rejected(self):
        cases = {key: {"status": "passed"} for key in qa.REQUIRED}
        with self.assertRaises(qa.Failure):
            qa.evidence_summary(dict(cases, imaginary={"status": "passed"}))
        del cases["previous_identity"]
        with self.assertRaises(qa.Failure):
            qa.evidence_summary(cases)

    def test_cleanup_error_preserves_the_original_failure(self):
        primary = qa.Failure("menu_165_no_update_panel", owned_windows=[{"class": "#32770"}])
        got = qa.combined_failure(primary, RuntimeError("job_retained_processes"))
        self.assertEqual(str(got), "menu_165_no_update_panel")
        self.assertEqual(got.details["primary_details"], primary.details)
        self.assertEqual(got.details["cleanup_reason"], "job_retained_processes")

    def idle(self):
        rows = {ident: dict(text="", visible=True, inside_client=True,
                            enabled=ident not in qa.LINKS,
                            **{"class": "edit" if ident == qa.DETAILS else "button" if ident == qa.CHECK or ident in qa.LINKS else "static"})
                for ident in qa.IDS}
        rows[qa.CURRENT]["text"] = "当前版本：0.6.0-preview.34"
        rows[qa.STATUS]["text"] = qa.IDLE
        rows[qa.LAST]["text"] = qa.LAST_IDLE
        return rows

    def test_idle_requires_exact_labels_and_disabled_network_links(self):
        qa.validate_idle(self.idle(), "0.6.0-preview.34")
        for ident, key, value in ((qa.PORTABLE, "enabled", True), (qa.CHECK, "enabled", False),
                                  (qa.STATUS, "text", "正在检查"), (qa.CURRENT, "text", "当前版本：0.6.0-preview.33"),
                                  (qa.DETAILS, "visible", False), (qa.DETAILS, "inside_client", False),
                                  (qa.DETAILS, "class", "STATIC")):
            rows = self.idle()
            rows[ident][key] = value
            with self.subTest(ident=ident, key=key), self.assertRaises(qa.Failure):
                qa.validate_idle(rows, "0.6.0-preview.34")

    def test_profile_preservation_detects_same_size_byte_changes_and_replacement(self):
        # Every test scratch directory is supplied by this run's allowed output.
        root = os.environ["UPDATE_FAILURE34_TEST_ROOT"]
        with tempfile.TemporaryDirectory(dir=root) as folder:
            path = Path(folder) / "sentinel.json"
            path.write_bytes(b"alpha")
            before = qa.fingerprint(path)
            path.write_bytes(b"bravo")
            os.utime(path, ns=(path.stat().st_atime_ns, before["mtime_ns"]))
            self.assertNotEqual(qa.fingerprint(path), before)
            replacement = path.with_suffix(".new")
            replacement.write_bytes(b"alpha")
            os.utime(replacement, ns=(replacement.stat().st_atime_ns, before["mtime_ns"]))
            replacement.replace(path)
            self.assertNotEqual(qa.fingerprint(path), before)

    def test_old_output_cannot_be_overwritten(self):
        root = Path(os.environ["UPDATE_FAILURE34_TEST_ROOT"])
        with tempfile.TemporaryDirectory(dir=root) as folder:
            out = Path(folder) / "update-failure34-retain"
            qa.reserve_output(out)
            (out / "failure.json").write_text('{"passed":false}', encoding="utf8")
            with self.assertRaises(FileExistsError):
                qa.reserve_output(out)
            self.assertFalse(json.loads((out / "failure.json").read_bytes())["passed"])
            with self.assertRaises(qa.Failure):
                qa.reserve_output(Path(folder) / "unrelated-directory")


if __name__ == "__main__":
    unittest.main()
