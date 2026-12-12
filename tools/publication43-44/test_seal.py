"""Regression for the real seal_command proof construction, without network or Git writes."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

W = Path(r"C:\Users\GYP\.codex\worktrees\harbor-night9\HarborDesk")
QA = Path(os.environ.get("HARBOR_SEAL_TEST_QA", str(Path(tempfile.gettempdir()) / "HarborDock-seal-cli-qa")))
MODULE = Path(os.environ.get("HARBOR_SEAL_PUBLISHER", str(Path(__file__).resolve().with_name("publication43_44.py"))))
SPEC = importlib.util.spec_from_file_location("actual_seal_cli_regression", MODULE)
P = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(P)


def fixture(directory, number):
    binding = directory / "binding.json"
    binding.write_bytes(b'{"test": "seal CLI order"}\n')
    raw = {f"docs/downloads/p{number}-{role}.zip": role.encode() for role in ("trial", "source", "tools")}
    receipt_path = f"tools/preview{number}/receipts/verified.json"
    raw[receipt_path] = b'{"passed":true}\n'
    files = [dict(path=name, sha256=P.sha256_bytes(data), bytes=len(data)) for name, data in sorted(raw.items())]
    whitelist = directory / "whitelist.json"
    whitelist.write_text(json.dumps(files), encoding="utf8")
    inventory = {"src/lib.rs": P.sha256_bytes(b"pub fn value() -> u32 { 1 }\n")}
    archives = [dict(role=role, path=str(directory / (role + ".zip")),
                    repository_path=f"docs/downloads/p{number}-{role}.zip", bytes=len(role),
                    sha256=P.sha256_bytes(role.encode()), source_prefix="HarborDesk/" if role == "source" else "")
                for role in ("trial", "source", "tools")]
    receipts = [dict(kind="product-verified", path=str(directory / "verified.json"),
                     repository_path=receipt_path, bytes=len(raw[receipt_path]),
                     sha256=P.sha256_bytes(raw[receipt_path]))]
    full = dict(release_version=f"0.6.0-preview.{number}", repository=P.REMOTE,
                branch="feature/night9-edge-search", bindings_sha256=P.sha256_file(binding),
                source=dict(root=str(directory), files=1, tree_sha256=P.tree_digest(inventory),
                            exe_sha256=P.sha256_bytes(b"current"), inventory=inventory),
                rollback=dict(version=number - 1, exe_sha256=P.sha256_bytes(b"previous")),
                receipts=receipts, archives=archives, pending_qualifications=[])
    commit = "1" * 40
    audited = dict(head=commit, parents=["2" * 40],
                   files=[dict(row, git_blob_sha1=P.sha1_git_blob(raw[row["path"]])) for row in files])
    options = argparse.Namespace(bindings=binding, version=number, whitelist=whitelist,
                                 repo=MODULE.resolve().parents[2], commit=commit, output=directory / "proof.json")
    return options, full, audited


class SealCliRegression(unittest.TestCase):
    def check_version(self, number):
        self.assertFalse(QA.resolve().is_relative_to(MODULE.resolve().parents[2]))
        QA.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix=f"seal-{number}-", dir=QA) as name:
            directory = Path(name).resolve(strict=True)
            self.assertTrue(directory.is_relative_to(QA.resolve(strict=True)))
            options, full, audited = fixture(directory, number)
            with patch.object(P, "verify_frozen_binding", return_value=full), \
                 patch.object(P, "audit_commit", return_value=audited) as audit:
                self.assertEqual(P.seal_command(options), 0)
                audit.assert_called_once()
            proof = json.loads(options.output.read_bytes())
            self.assertEqual(proof["files"], audited["files"])
            self.assertEqual(proof["commit_parent"], audited["parents"][0])
            self.assertEqual(proof["local_head"], audited["head"])
            P.validate_proof(proof, options.bindings)

    def test_43_actual_seal_command_audits_git_blobs_before_validation(self):
        self.check_version(43)

    def test_44_actual_seal_command_audits_git_blobs_before_validation(self):
        self.check_version(44)


if __name__ == "__main__":
    unittest.main()
