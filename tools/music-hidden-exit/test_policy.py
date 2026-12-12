import hashlib
from pathlib import Path
import tempfile
import unittest
import run_hidden


class ExitPolicyTests(unittest.TestCase):
    def valid(self):
        return dict(normal_exit=True, exit_code=0, timed_out=False, forced_owned_cleanup=False,
                    private_desktop_closed=True, physical_input_desktop_unchanged=True,
                    owned_physical_foreground_seen=False, native_playback_marker_reached=True)

    def test_complete_actual_exit_is_required(self):
        self.assertTrue(run_hidden.qualifies(self.valid()))
        mutations = dict(normal_exit=False, exit_code=1, timed_out=True, forced_owned_cleanup=True,
                         private_desktop_closed=False, physical_input_desktop_unchanged=False,
                         owned_physical_foreground_seen=True, native_playback_marker_reached=False,
                         failure="owned_cleanup_failed")
        for field, value in mutations.items():
            with self.subTest(field=field):
                self.assertFalse(run_hidden.qualifies(dict(self.valid(), **{field: value})))

    def test_missing_evidence_cannot_pass(self):
        self.assertFalse(run_hidden.qualifies({}))
        for field in self.valid():
            row = self.valid()
            del row[field]
            with self.subTest(field=field):
                self.assertFalse(run_hidden.qualifies(row))

    def test_external_user_focus_is_recorded_separately_from_our_activation(self):
        self.assertTrue(run_hidden.qualifies(dict(self.valid(), physical_foreground_unchanged=False)))
        self.assertFalse(run_hidden.qualifies(dict(self.valid(), owned_physical_foreground_seen=True)))

    def test_bad_hash_never_creates_output_or_launches(self):
        with tempfile.TemporaryDirectory(prefix="music-hidden-qa-") as temp:
            root = Path(temp).resolve()
            self.assertTrue(root.is_relative_to(Path(tempfile.gettempdir()).resolve()))
            self.assertTrue(root.name.startswith("music-hidden-qa-"))
            exe = root / "fixture.exe"
            exe.write_bytes(b"not executed")
            for digest in ("", "A" * 64, "0" * 64):
                with self.subTest(digest=digest), self.assertRaises(run_hidden.base.Failure):
                    run_hidden.run(exe, digest, root, root / "new-output")
                self.assertFalse((root / "new-output").exists())

    def test_existing_output_is_immutable(self):
        with tempfile.TemporaryDirectory(prefix="music-hidden-qa-") as temp:
            root = Path(temp).resolve()
            self.assertTrue(root.is_relative_to(Path(tempfile.gettempdir()).resolve()))
            self.assertTrue(root.name.startswith("music-hidden-qa-"))
            exe = root / "fixture.exe"
            exe.write_bytes(b"not executed")
            output = root / "output"
            output.mkdir()
            original = output / "result.json"
            original.write_bytes(b'{"result":"FAIL"}\n')
            with self.assertRaises(FileExistsError):
                run_hidden.run(exe, hashlib.sha256(exe.read_bytes()).hexdigest(), root, output)
            self.assertEqual(original.read_bytes(), b'{"result":"FAIL"}\n')


if __name__ == "__main__":
    unittest.main()
