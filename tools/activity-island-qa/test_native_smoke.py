"""Small regression tests for the QA gates; no window or media is opened."""
import importlib.util
import sys
sys.dont_write_bytecode = True
import tempfile
import unittest
from pathlib import Path


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(file))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


native = load("island_native_smoke", "native_smoke.py")
builder = load("island_build_isolated", "build_isolated.py")


class Regression(unittest.TestCase):
    def test_idle_gate_detects_each_activity_counter_and_cpu(self):
        before = [2, 2, 5, 3, 0, 0, 100]
        native.assert_no_idle_activity(before, before, 0)
        for index in (0, 1, 2, 4):
            after = list(before)
            after[index] += 1
            with self.assertRaises(AssertionError):
                native.assert_no_idle_activity(before, after, 0)
        for used in (-0.001, 0.081, 1.0):
            with self.assertRaises(AssertionError):
                native.assert_no_idle_activity(before, before, used)

    def test_idle_gate_permits_window_paint_without_hiding_polling(self):
        before = [0, 0, 0, 1, 0]
        after = [0, 0, 0, 2, 0]
        native.assert_no_idle_activity(before, after, 0.015625)

    def test_resource_gate_catches_growth_in_each_resource(self):
        good = [{"handles": 80, "gdi": 3, "user": 1},
                {"handles": 80, "gdi": 7, "user": 1},
                {"handles": 80, "gdi": 7, "user": 1}]
        native.assert_stable_resources(good)
        for metric in ("handles", "gdi", "user"):
            bad = [dict(v) for v in good]
            bad[-1][metric] += 1
            with self.assertRaises(AssertionError):
                native.assert_stable_resources(bad)
        with self.assertRaises(AssertionError):
            native.assert_stable_resources(good[:2])

    def test_builder_refuses_existing_output_without_touching_it(self):
        with tempfile.TemporaryDirectory(prefix="island-builder-") as temporary:
            root = Path(temporary)
            output = root / "existing"
            output.mkdir()
            sentinel = output / "sentinel"
            sentinel.write_bytes(b"preserve")
            with self.assertRaisesRegex(ValueError, "already exists"):
                builder.build(root, output)
            self.assertEqual(sentinel.read_bytes(), b"preserve")
            self.assertEqual(list(output.iterdir()), [sentinel])

    def test_builder_refuses_build_under_main_worktree(self):
        with tempfile.TemporaryDirectory(prefix="island-builder-") as temporary:
            root = Path(temporary)
            output = root / "nested"
            with self.assertRaisesRegex(ValueError, "outside"):
                builder.build(root, output)
            self.assertFalse(output.exists())

    def test_native_smoke_preserves_existing_receipts(self):
        with tempfile.TemporaryDirectory(prefix="island-receipt-") as temporary:
            root = Path(temporary)
            output = root / "receipt"
            output.mkdir()
            sentinel = output / "result.json"
            sentinel.write_bytes(b'{"result":"FAIL"}')
            exe = root / "placeholder.exe"
            exe.write_bytes(b"not executed")
            with self.assertRaises(FileExistsError):
                native.smoke(exe, output)
            self.assertEqual(sentinel.read_bytes(), b'{"result":"FAIL"}')


if __name__ == "__main__":
    unittest.main(verbosity=2)
