"""No GUI: exercise private desktop custody using only short owned Python children."""
import json
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from audit import COMMIT, FROZEN_SHA, audit


class InputIdentityTests(unittest.TestCase):
    def test_wrong_frozen_commit_is_rejected_before_native_or_reference_reads(self):
        with tempfile.TemporaryDirectory(prefix="HarborRoiIdentity-") as tmp:
            root = Path(tmp)
            (root / "freeze.json").write_text(json.dumps({"source_commit": "0" * 40,
                "version": "HarborDesk Dock 0.6.0-preview.26", "binary_sha256": FROZEN_SHA}), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "wrong_frozen_identity"):
                audit(root, root / "absent01", root / "absent02", root)

    def test_frozen_hash_mismatch_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix="HarborRoiIdentity-") as tmp:
            root = Path(tmp)
            (root / "freeze.json").write_text(json.dumps({"source_commit": COMMIT,
                "version": "HarborDesk Dock 0.6.0-preview.26", "binary_sha256": FROZEN_SHA}), encoding="utf-8")
            (root / "HarborDock.exe").write_bytes(b"not-an-executable-or-frozen-binary")
            with self.assertRaisesRegex(ValueError, "frozen_binary_hash_mismatch"):
                audit(root, root / "absent01", root / "absent02", root)

    def test_forged_self_consistent_pair_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix="HarborRoiIdentity-") as tmp:
            root = Path(tmp)
            data = b"self-consistent-but-not-the-frozen-product"
            (root / "HarborDock.exe").write_bytes(data)
            (root / "freeze.json").write_text(json.dumps({"source_commit": COMMIT,
                "version": "HarborDesk Dock 0.6.0-preview.26", "binary_sha256": hashlib.sha256(data).hexdigest()}), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "wrong_frozen_identity"):
                audit(root, root / "absent01", root / "absent02", root)


@unittest.skipUnless(os.name == "nt", "Windows private desktop custody")
class CustodyTests(unittest.TestCase):
    def child(self, code, timeout):
        from run import invoke_fixture
        with tempfile.TemporaryDirectory(prefix="HarborRoiCustody-") as tmp:
            output = Path(tmp)
            script = output / "owned_child.py"
            script.write_text(code, encoding="utf-8")
            result = invoke_fixture(output, timeout=timeout, child_script=script)
            self.assertTrue(result["cleanup"]["passed"])
            self.assertEqual(result["cleanup"]["remaining_owned_desktop_windows"], 0)
            self.assertTrue(result["physical_context_unchanged"])
            self.assertEqual(json.loads((output / "custody.json").read_bytes()), result)
            return result

    def test_nonzero_exit_is_retained_and_desktop_closed(self):
        result = self.child("raise SystemExit(7)\n", 8)
        self.assertEqual(result["exit_code"], 7)
        self.assertEqual(result["result"], "failed")

    def test_timeout_cleans_only_owned_job_other_child_stays_alive(self):
        sentinel = subprocess.Popen([sys.executable, "-B", "-c", "import time; time.sleep(30)"],
                                    stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                    creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            result = self.child("import time\ntime.sleep(30)\n", 1)
            self.assertTrue(result["timed_out"])
            self.assertIsNone(result["exit_code"])
            self.assertIsNotNone(result["final_exit_code"])
            self.assertIsNone(sentinel.poll())
            self.assertEqual(result["result"], "failed")
        finally:
            if sentinel.poll() is None:
                sentinel.kill()  # only this exact Popen handle
            sentinel.wait(timeout=5)

    def test_existing_report_is_not_overwritten(self):
        from run import write
        with tempfile.TemporaryDirectory(prefix="HarborRoiReport-") as tmp:
            path = Path(tmp) / "existing.json"
            path.write_bytes(b"keep-original")
            with self.assertRaises(FileExistsError):
                write(path, {"result": "pass"})
            self.assertEqual(path.read_bytes(), b"keep-original")

    def test_zero_exit_bad_json_retains_failure_and_cleanup(self):
        result = self.child("import sys\nfrom pathlib import Path\nPath(sys.argv[-1]).write_text('invalid-json')\n", 8)
        self.assertEqual(result["exit_code"], 0)
        self.assertEqual(result["error_type"], "JSONDecodeError")
        self.assertEqual(result["result"], "failed")

    def test_zero_exit_without_checks_is_not_success(self):
        result = self.child("import sys\nfrom pathlib import Path\nPath(sys.argv[-1]).write_text('{}')\n", 8)
        self.assertEqual(result["exit_code"], 0)
        self.assertEqual(result["result"], "failed")


if __name__ == "__main__":
    unittest.main()
