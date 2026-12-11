import copy
import hashlib
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import candidate_download_tree as download


class CandidateDownloadTests(unittest.TestCase):
    def setUp(self):
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        self.folder = Path(td.name)
        self.commit = "a" * 40
        self.binary = b"portable-fixture"
        self.sha = download.digest(self.binary)
        version = "0.6.0-preview.19"
        self.proof = {"version": "HarborDesk Dock " + version, "distribution": "candidate",
                      "clean_source_binary_identical": True, "product_source_commit": "b" * 40,
                      "binary_sha256": self.sha, "native_suite": {"passed": True, "exe_sha256": self.sha,
                          "previous_sha256": "c" * 64, "cases": {"startup": {"passed": True, "exit_code": 0}}}}
        self.files = {"HarborDock-" + version + "-windows-x64-candidate.zip": "docs/verification.json",
                      "HarborDock-" + version + "-source-candidate.zip": "HarborDesk-" + version + "/docs/verification.json"}
        for name, target in self.files.items():
            with zipfile.ZipFile(self.folder / name, "w") as archive:
                archive.comment = self.commit.encode()
                archive.writestr(target, json.dumps(self.proof))
                if name.endswith("windows-x64-candidate.zip"):
                    archive.writestr("HarborDock.exe", self.binary)
        self.receipt = dict(verification_commit=self.commit, product_commit="b" * 40, actual_extraction=True,
                            exe_sha256=self.sha, tested_previous_sha256="c" * 64, passed_cases=["startup"],
                            archives=self.hashes())
        self.tree = b""

        def git(*args, data=None):
            if args[0] == "show":
                return json.dumps(self.proof).encode() if args[1].endswith("verification.json") else b"license"
            if args[0] == "mktree":
                self.tree = data
            return hashlib.sha1(data or b"tree").hexdigest().encode()
        mock_git = patch.object(download, "git", git)
        mock_git.start()
        self.addCleanup(mock_git.stop)

    def hashes(self):
        return {n: download.digest((self.folder / n).read_bytes()) for n in self.files}

    def run_with(self, receipt):
        path = self.folder / "receipt.json"
        path.write_text(json.dumps(receipt), encoding="utf8")
        return download.prepare(self.folder, path)

    def test_only_verified_distributables_enter_tree(self):
        (self.folder / "private.txt").write_bytes(b"canary")
        self.assertRegex(self.run_with(self.receipt), r"^[0-9a-f]{40}$")
        names = {row.split("\t")[1] for row in self.tree.decode().splitlines()}
        self.assertEqual(names, set(self.files) | {"SHA256SUMS.txt", "LICENSE", "NOTICE.md", "README.md", "portable-receipt.json"})

    def test_rejects_unrelated_or_unfinished_run(self):
        for key, value in [("verification_commit", "HEAD"), ("product_commit", "d" * 40), ("actual_extraction", False),
                           ("exe_sha256", "d" * 64), ("tested_previous_sha256", "d" * 64), ("passed_cases", []), ("archives", {})]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.run_with(dict(self.receipt, **{key: value}))

    def test_rejects_wrong_zip_comment_even_after_hash_update(self):
        with zipfile.ZipFile(self.folder / next(iter(self.files)), "a") as archive:
            archive.comment = b"d" * 40
        with self.assertRaises(ValueError):
            self.run_with(dict(self.receipt, archives=self.hashes()))

    def test_failed_native_case_cannot_be_published(self):
        original = copy.deepcopy(self.proof)
        self.proof["native_suite"]["cases"]["startup"]["passed"] = False
        with self.assertRaises(ValueError):
            self.run_with(self.receipt)
        self.proof = original


if __name__ == "__main__":
    unittest.main()
