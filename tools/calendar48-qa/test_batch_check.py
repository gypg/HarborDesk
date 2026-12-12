"""Reject malformed/flat optics and verify exact solid/color-key readbacks."""
from pathlib import Path
import argparse
import contextlib
import hashlib
import importlib.util
import io
import json
import os
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("calendar48_material_carrier", Path(__file__).with_name("batch_check.py"))
carrier = importlib.util.module_from_spec(spec)
spec.loader.exec_module(carrier)


def write_ppm(path, rgb=None, width=192, height=128, offset=0):
    if rgb is None:
        pixels = bytes(value for i in range(width * height)
                       for value in ((i + offset) % 256, (i // width) % 256, (i // 7 + offset) % 256))
    else:
        pixels = bytes(rgb) * (width * height)
    path.write_bytes(f"P6\n{width} {height}\n255\n".encode() + pixels)
    return path


class MaterialContracts(unittest.TestCase):
    root = None

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir=self.root)
        self.assertTrue(Path(self.tmp.name).resolve().is_relative_to(self.root))
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)

    def matrix(self):
        for theme in range(8):
            for material in range(4):
                rgb = None
                if material == 2:
                    rgb = [0, 0, 0] if theme == 2 else [44, 44, 46]
                elif material == 3:
                    rgb = [1, 2, 3]
                write_ppm(self.dir / f"calendar-{theme}-material-{material}.ppm", rgb, offset=material)

    def test_axis_gradient_passes(self):
        self.assertGreater(carrier.ppm(write_ppm(self.dir / "axis.ppm"))["distinct_colors"], 8)

    def test_axis_flat_rejected(self):
        with self.assertRaisesRegex(ValueError, "timeline/glass"):
            carrier.ppm(write_ppm(self.dir / "axis.ppm", [44, 44, 46]))

    def test_solid_exact_color_passes(self):
        row = carrier.ppm(write_ppm(self.dir / "solid.ppm", [44, 44, 46]), [44, 44, 46])
        self.assertEqual(row["distinct_colors"], 1)

    def test_wrong_solid_color_rejected(self):
        with self.assertRaisesRegex(ValueError, "RGB mismatch"):
            carrier.ppm(write_ppm(self.dir / "solid.ppm", [44, 44, 47]), [44, 44, 46])

    def test_nonuniform_solid_rejected(self):
        with self.assertRaisesRegex(ValueError, "RGB mismatch"):
            carrier.ppm(write_ppm(self.dir / "solid.ppm"), [44, 44, 46])

    def test_color_key_passes(self):
        row = carrier.ppm(write_ppm(self.dir / "transparent.ppm", [1, 2, 3]), [1, 2, 3])
        self.assertEqual(row["expected_flat_rgb"], [1, 2, 3])

    def test_wrong_color_key_rejected(self):
        with self.assertRaisesRegex(ValueError, "RGB mismatch"):
            carrier.ppm(write_ppm(self.dir / "transparent.ppm", [0, 0, 0]), [1, 2, 3])

    def test_full_material_matrix_passes(self):
        self.matrix()
        self.assertEqual(len(carrier.readbacks(self.dir, axis=False)), 32)

    def test_flat_liquid_rejected(self):
        self.matrix()
        write_ppm(self.dir / "calendar-0-material-0.ppm", [44, 44, 46])
        with self.assertRaisesRegex(ValueError, "timeline/glass"):
            carrier.readbacks(self.dir, axis=False)

    def test_flat_frost_rejected(self):
        self.matrix()
        write_ppm(self.dir / "calendar-0-material-1.ppm", [44, 44, 46])
        with self.assertRaisesRegex(ValueError, "timeline/glass"):
            carrier.readbacks(self.dir, axis=False)

    def test_duplicate_optics_rejected(self):
        self.matrix()
        (self.dir / "calendar-0-material-1.ppm").write_bytes((self.dir / "calendar-0-material-0.ppm").read_bytes())
        with self.assertRaisesRegex(ValueError, "pixel arrays must differ"):
            carrier.readbacks(self.dir, axis=False)

    def test_wrong_theme_group_rejected(self):
        self.matrix()
        for material in range(4):
            (self.dir / f"calendar-7-material-{material}.ppm").rename(self.dir / f"calendar-8-material-{material}.ppm")
        with self.assertRaisesRegex(ValueError, "known calendar"):
            carrier.readbacks(self.dir, axis=False)

    def test_material_dimensions_rejected(self):
        self.matrix()
        write_ppm(self.dir / "calendar-0-material-0.ppm", width=64, height=64)
        with self.assertRaisesRegex(ValueError, "dimensions"):
            carrier.readbacks(self.dir, axis=False)

    def test_missing_material_rejected(self):
        self.matrix()
        (self.dir / "calendar-0-material-0.ppm").unlink()
        with self.assertRaisesRegex(ValueError, "thirty-two"):
            carrier.readbacks(self.dir, axis=False)

    def test_axis_membership_rejected(self):
        write_ppm(self.dir / "theme-0-1.ppm")
        with self.assertRaisesRegex(ValueError, "sixteen"):
            carrier.readbacks(self.dir, axis=True)

    def test_invalid_ppm_header_rejected(self):
        path = self.dir / "invalid.ppm"
        path.write_bytes(b"P3\n192 128\n255\n")
        with self.assertRaisesRegex(ValueError, "header"):
            carrier.ppm(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path)
    options = parser.parse_args()
    out = (options.out if options.out is not None
           else Path(os.environ["HARBOR_BATCH_STAGE_DIRECTORY"]) / "contracts").resolve()
    source = Path(__file__).resolve().parent
    if out in (source, source.parent):
        raise ValueError("A fresh external QA directory is required")
    out.mkdir(exist_ok=False)
    MaterialContracts.root = out
    stream = io.StringIO()
    with contextlib.redirect_stdout(stream), contextlib.redirect_stderr(stream):
        result = unittest.TextTestRunner(stream=stream, verbosity=2).run(
            unittest.defaultTestLoader.loadTestsFromTestCase(MaterialContracts))
    log = stream.getvalue().encode("utf8")
    (out / "unittest.log").write_bytes(log)
    proof = dict(schema=1, passed=result.wasSuccessful(), tests=result.testsRun,
                 failures=len(result.failures), errors=len(result.errors),
                 log_sha256=hashlib.sha256(log).hexdigest(), source_modified=False,
                 parser_sha256=hashlib.sha256(Path(__file__).with_name("batch_check.py").read_bytes()).hexdigest())
    (out / "verified.json").write_text(json.dumps(proof, indent=2) + "\n", encoding="utf8")
    if not result.wasSuccessful():
        print(stream.getvalue())
        raise SystemExit(1)
    print(f"PASS calendar48 material semantics: {result.testsRun} contracts")


if __name__ == "__main__":
    main()
