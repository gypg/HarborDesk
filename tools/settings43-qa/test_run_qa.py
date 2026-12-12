import tempfile
import unittest
from pathlib import Path
from run_qa import source_hashes, test_totals

class ReceiptTests(unittest.TestCase):
    def test_all_target_totals_include_zero_test_binary(self):
        text = "test result: ok. 29 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out;\ntest result: ok. 0 passed; 0 failed; 0 ignored;"
        self.assertEqual(test_totals(text), dict(passed=29, failed=0, ignored=1, test_binaries=2))
    def test_no_summary_cannot_invent_passes(self):
        self.assertEqual(test_totals("compile error")["test_binaries"], 0)
    def test_hashes_cover_new_and_existing_crates_and_root(self):
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder)
            for relative in ("Cargo.toml", "Cargo.lock", "crates/app-preferences/src/lib.rs", "crates/settings-panel/src/win32.rs"):
                p=root/relative
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(relative.encode())
            before=source_hashes(root)
            self.assertEqual(len(before), 4)
            (root/"crates/settings-panel/src/win32.rs").write_bytes(b"changed")
            after=source_hashes(root)
            self.assertNotEqual(before, after)
            self.assertEqual(before["Cargo.lock"], after["Cargo.lock"])

if __name__ == "__main__":
    unittest.main()
