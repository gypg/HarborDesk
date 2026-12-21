import hashlib
from pathlib import Path
import tempfile
import unittest

import verify_delivery


class DeliveryTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="music-hidden-delivery-")
        self.root = Path(self.temp.name).resolve()
        self.assertTrue(self.root.is_relative_to(Path(tempfile.gettempdir()).resolve()))
        self.assertTrue(self.root.name.startswith("music-hidden-delivery-"))
        self.addCleanup(self.temp.cleanup)
        (self.root / "回执.json").write_text('{"result":"FAIL"}\n', "utf-8")
        names = ["SHA256SUMS", "SUBMIT-WHITELIST.txt", "回执.json"]
        (self.root / "SUBMIT-WHITELIST.txt").write_text("".join(verify_delivery.PREFIX + n + "\n" for n in names), "utf-8")
        self.sums()

    def sums(self):
        (self.root / "SHA256SUMS").write_text("".join(
            hashlib.sha256(p.read_bytes()).hexdigest() + "  " + p.name + "\n"
            for p in sorted(self.root.iterdir()) if p.name != "SHA256SUMS"), "utf-8")

    def test_utf8_whitelist_and_fail_receipt_readback(self):
        self.assertEqual(verify_delivery.verify(self.root)["hashes_verified"], 2)
        self.assertEqual((self.root / "回执.json").read_text("utf-8"), '{"result":"FAIL"}\n')

    def test_tamper_missing_and_unlisted_files_are_rejected(self):
        evidence = self.root / "回执.json"
        evidence.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "SHA256 mismatch"):
            verify_delivery.verify(self.root)
        evidence.unlink()
        with self.assertRaisesRegex(ValueError, "membership"):
            verify_delivery.verify(self.root)
        evidence.write_text('{"result":"FAIL"}\n', "utf-8")
        (self.root / "extra").write_bytes(b"extra")
        with self.assertRaisesRegex(ValueError, "membership"):
            verify_delivery.verify(self.root)

    def test_escaping_and_duplicate_whitelist_members_are_rejected(self):
        path = self.root / "SUBMIT-WHITELIST.txt"
        path.write_text(verify_delivery.PREFIX + "../outside\n", "utf-8")
        with self.assertRaisesRegex(ValueError, "unsafe"):
            verify_delivery.verify(self.root)
        path.write_text((verify_delivery.PREFIX + "回执.json\n") * 2, "utf-8")
        with self.assertRaisesRegex(ValueError, "duplicate"):
            verify_delivery.verify(self.root)


if __name__ == "__main__":
    unittest.main()
