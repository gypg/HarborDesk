"""Pure fixed-artifact naming contracts; no network or Rust product execution."""
import unittest
from public_readback import artifact_names


class ArtifactNames(unittest.TestCase):
    def test_existing_batch_names(self):
        names = artifact_names(38, 37)
        self.assertEqual(names["trial"], "docs/downloads/HarborDock-preview38-37-trial-1.zip")
        self.assertEqual(names["rebuild"], "tools/preview38/rebuild_source.py")

    def test_explicit_retry_names(self):
        names = artifact_names(39, 38, 2, "rebuild_source_2.py")
        self.assertEqual(names["trial"], "docs/downloads/HarborDock-preview39-38-trial-2.zip")
        self.assertEqual(names["source"], "docs/downloads/HarborDock-preview39-development-source-2.zip")
        self.assertEqual(names["rebuild"], "tools/preview39/rebuild_source_2.py")

    def test_equal_versions_rejected(self):
        with self.assertRaises(ValueError):
            artifact_names(39, 39)

    def test_invalid_version_rejected(self):
        for current, previous in ((0, 38), (39, -1), (True, 38), (39, "38")):
            with self.assertRaises(ValueError):
                artifact_names(current, previous)

    def test_invalid_revision_rejected(self):
        for value in (0, 100, "2", True):
            with self.assertRaises(ValueError):
                artifact_names(39, 38, value)

    def test_path_traversal_rejected(self):
        for value in ("../rebuild_source.py", "nested/rebuild_source.py", "C:/rebuild_source.py", "rebuild_source_0.py"):
            with self.assertRaises(ValueError):
                artifact_names(39, 38, 2, value)

    def test_unreviewed_program_rejected(self):
        with self.assertRaises(ValueError):
            artifact_names(39, 38, 2, "any.py")


if __name__ == "__main__":
    unittest.main(verbosity=2)
