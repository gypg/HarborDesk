import hashlib
import json
from pathlib import Path
import tempfile
import unittest
import zipfile
import replay


class ReplayTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="island31-replay-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.archive = self.root / "source.zip"
        self.manifest = self.root / "manifest.json"
        self.patch = self.root / "integration.patch"
        self.patch.write_text("--- a/中文.txt\n+++ b/中文.txt\n@@ -1 +1 @@\n-old\n+new\n", "utf-8", newline="\n")
        with zipfile.ZipFile(self.archive, "w") as z:
            z.writestr("HarborDesk/中文.txt", b"old\n")
        self.manifest.write_text(json.dumps({"files": [{"path": "中文.txt", "sha256": hashlib.sha256(b"old\n").hexdigest()}]}), "utf-8")

    def run_prepare(self):
        return replay.prepare(self.archive, replay.sha(self.archive), self.manifest, replay.sha(self.manifest),
                              self.patch, replay.sha(self.patch), self.root / "output")

    def test_real_apply_and_utf8_member(self):
        self.assertEqual(self.run_prepare()["result"], "PASS")
        self.assertEqual((self.root / "output/中文.txt").read_bytes(), b"new\n")

    def test_refuse_overwrite(self):
        (self.root / "output").mkdir()
        with self.assertRaisesRegex(ValueError, "already exists"):
            self.run_prepare()

    def test_hash_is_mandatory_and_exact(self):
        for value in ("", "a" * 64, "F" * 64):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, "SHA256"):
                replay.check_hash(self.archive, value)

    def test_traversal_and_windows_names(self):
        for value in ("../escape", "a/../b", "C:/evil", "a\\evil", "/a", "a//b", "a/./b", "a\0b",
                      "NUL.txt", "a/COM1", "a/trailing.", "a/trailing ", 'a/quo"te', "a/que?stion"):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, "unsafe"):
                replay.member_name(value)

    def test_missing_member(self):
        with zipfile.ZipFile(self.archive, "w") as z:
            z.writestr("HarborDesk/other.txt", b"old\n")
        with self.assertRaisesRegex(ValueError, "membership"):
            self.run_prepare()
        self.assertFalse((self.root / "output").exists())

    def test_tampered_member(self):
        with zipfile.ZipFile(self.archive, "w") as z:
            z.writestr("HarborDesk/中文.txt", b"tampered\n")
        with self.assertRaisesRegex(ValueError, "member hash"):
            self.run_prepare()
        self.assertFalse((self.root / "output").exists())

    def test_duplicate_member(self):
        with zipfile.ZipFile(self.archive, "a") as z:
            z.writestr("HarborDesk/中文.TXT", b"old\n")
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.run_prepare()

    def test_symlink_member_is_rejected_before_extracting(self):
        entry = zipfile.ZipInfo("HarborDesk/中文.txt")
        entry.create_system = 3
        entry.external_attr = 0o120777 << 16
        with zipfile.ZipFile(self.archive, "w") as z:
            z.writestr(entry, b"old\n")
        with self.assertRaisesRegex(ValueError, "symlink"):
            self.run_prepare()
        self.assertFalse((self.root / "output").exists())

    def test_bad_directory_member_is_rejected_too(self):
        with zipfile.ZipFile(self.archive, "a") as z:
            z.writestr("../escape/", b"")
        with self.assertRaisesRegex(ValueError, "unsafe"):
            self.run_prepare()
        self.assertFalse((self.root / "output").exists())


if __name__ == "__main__":
    unittest.main()
