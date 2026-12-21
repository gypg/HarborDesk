import contextlib
import io
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest

import theme_smoke as q


class Contract(unittest.TestCase):
    def proof(self):
        return {"version": q.PREVIOUS, "proof_kind": "development-freeze", "frozen": True,
                "released": False, "binary_sha256": "b" * 64, "source_manifest_sha256": "a" * 64}

    def test_exact_adjacent_development_proof(self):
        q.proof_matches(self.proof(), q.PREVIOUS, "b" * 64)

    def test_wrong_versions_and_unbound_proofs_rejected(self):
        for key, value in (("version", q.CURRENT), ("proof_kind", "release"), ("frozen", False),
                           ("released", True), ("binary_sha256", "c" * 64),
                           ("source_manifest_sha256", "z" * 64)):
            with self.subTest(key=key), self.assertRaises(q.Failure):
                q.proof_matches(dict(self.proof(), **{key: value}), q.PREVIOUS, "b" * 64)

    def test_real_argparse_contract(self):
        args = q.parser().parse_args(["new.exe", "old.exe", "out.json", "--previous-proof", "old.json",
                                     "--candidate-proof", "new.json", "--snapshots", "images"])
        self.assertEqual((args.exe, args.previous, args.report), tuple(map(Path, ("new.exe", "old.exe", "out.json"))))
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            q.parser().parse_args(["new.exe", "old.exe", "out.json"])

    def test_real_subprocess_help_and_missing_proof(self):
        command = [sys.executable, "-B", "-X", "utf8", q.__file__]
        result = subprocess.run([*command, "--help"], capture_output=True, text=True, encoding="utf-8", timeout=15)
        self.assertEqual(result.returncode, 0)
        self.assertIn("--candidate-proof", result.stdout)
        result = subprocess.run([*command, "new.exe", "old.exe", "out.json"], capture_output=True,
                                text=True, encoding="utf-8", timeout=15)
        self.assertEqual(result.returncode, 2)
        self.assertIn("--previous-proof", result.stderr)

    def test_partial_and_failed_reports_rejected(self):
        for checks in ({}, {key: True for key in q.CHECKS if key != "original_matches28_gpu_pixels"},
                       dict.fromkeys(q.CHECKS, False)):
            with self.assertRaises(q.Failure): q.complete({"checks": checks})
        good = q.complete({"checks": dict.fromkeys(q.CHECKS, True)})
        self.assertEqual(good["status"], "DEVELOPMENT_PASS")
        self.assertIs(good["release_qualification"], False)

    def test_exact_pixels_and_alpha_only_difference(self):
        x = q.Pixels(860, 330, b"\x11\x22\x33\xff" * (860 * 330))
        self.assertEqual(len(x.canvas()), 860 * 260 * 4)
        self.assertEqual(x.dip((10, 20, 15, 24)), b"\x11\x22\x33\xff" * 20)
        self.assertEqual(q.changed_pixels(b"abc\x00", b"abc\xff"), 0)
        self.assertEqual(q.changed_pixels(b"abc\xff", b"abd\xff"), 1)
        with self.assertRaises(q.Failure): x.crop((0, 0, 861, 1))
        with self.assertRaises(q.Failure): q.changed_pixels(b"a", b"b")

    def test_pixel_file_is_create_new_and_exact(self):
        with tempfile.TemporaryDirectory(prefix="harbor-theme-pixels-") as temp:
            path = Path(temp) / "frame.bmp"
            q.Pixels(2, 2, b"\x01\x02\x03\xff" * 4).save(path)
            self.assertEqual(path.read_bytes()[:2], b"BM")
            self.assertEqual(path.stat().st_size, 70)
            with self.assertRaises(FileExistsError): q.Pixels(2, 2, b"1234" * 4).save(path)

    def test_gpu_inventory_requires_all_existing_frames(self):
        with tempfile.TemporaryDirectory(prefix="harbor-theme-inventory-") as temp:
            with self.assertRaises(q.Failure): q.validate_bmps(Path(temp))


if __name__ == "__main__":
    unittest.main()
