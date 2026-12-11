"""Non-visible composition and release-pair tests for qualify_appearance."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import qualify_appearance as qualification
import qualify_portable
import qualify_tray_bookmarks


class AppearanceQualificationTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="qualify-appearance-")
        self.root = Path(self.temporary.name)
        self.candidate = self.root / "candidate.exe"
        self.previous = self.root / "previous.exe"
        self.candidate.write_bytes(b"preview 24 test fixture")
        self.previous.write_bytes(b"preview 23 test fixture")
        self.output = self.root / "new-output"

    def tearDown(self):
        self.temporary.cleanup()

    def test_requires_the_matching_adjacent_24_23_pair(self):
        qualification._validate_adjacent_versions(
            "HarborDesk Dock 0.6.0-preview.24",
            "HarborDesk Dock 0.6.0-preview.23",
        )
        for candidate, previous in (
            ("HarborDesk Dock 0.6.0-preview.23", "HarborDesk Dock 0.6.0-preview.22"),
            ("HarborDesk Dock 0.6.1-preview.24", "HarborDesk Dock 0.6.0-preview.23"),
            ("HarborDesk Dock 0.6.0-preview.24", "HarborDesk Dock 0.6.0-preview.22"),
        ):
            with self.subTest(candidate=candidate, previous=previous):
                with self.assertRaises(ValueError):
                    qualification._validate_adjacent_versions(candidate, previous)

    def test_bad_pair_stops_before_suite_or_output_creation(self):
        with patch.object(
            qualification,
            "_read_version",
            side_effect=[
                "HarborDesk Dock 0.6.0-preview.24",
                "HarborDesk Dock 0.6.0-preview.22",
            ],
        ), patch.object(qualification, "desktop_suite") as desktop_suite:
            with self.assertRaises(ValueError):
                qualification.suite(self.candidate, self.previous, self.output)
        desktop_suite.assert_not_called()
        self.assertFalse(self.output.exists())

    def test_inherited_regressions_and_preview23_feature_flags_are_composed(self):
        captured = {}

        def fake_run_cases(exe, previous, out, cases):
            captured.update(exe=exe, previous=previous, out=out, cases=cases)
            out.mkdir()
            rows = {name: {"passed": True} for name in cases}
            result = {
                "passed": True,
                "exe_sha256": qualification._sha256(exe),
                "previous_sha256": qualification._sha256(previous),
                "cases": rows,
            }
            (out / "summary.json").write_text(json.dumps(result), encoding="utf-8")
            return result

        with patch.object(
            qualification,
            "_read_version",
            side_effect=[
                "HarborDesk Dock 0.6.0-preview.24",
                "HarborDesk Dock 0.6.0-preview.23",
            ],
        ), patch.object(qualify_tray_bookmarks, "run_cases", side_effect=fake_run_cases):
            summary = qualification.suite(self.candidate, self.previous, self.output)

        cases = captured["cases"]
        self.assertEqual(len(cases), 27)
        self.assertEqual(set(cases), qualification.INHERITED_CASES | {"appearance"})
        self.assertIn("--previous-has-lyrics", cases["music_lyrics"])
        self.assertIn("--previous-has-history", cases["edge_history"])
        self.assertIn("--previous-has-wallpaper", cases["wallpaper_panel"])
        self.assertIn("--previous-has-queue", cases["music_import"])
        self.assertIn("--previous-has-queue", cases["music_panel"])
        self.assertEqual(cases["music_transport"], ("music_transport_smoke.py",))
        self.assertIn("--previous-reads-preference", cases["startup"])
        self.assertEqual(cases["music_lyrics"][2], self.previous.resolve())
        self.assertEqual(cases["appearance"][2], self.previous.resolve())
        self.assertEqual(summary["native_case_count"], 27)
        self.assertEqual(summary["inherited_case_count"], 26)
        self.assertEqual(summary["previous_version"], "HarborDesk Dock 0.6.0-preview.23")
        self.assertTrue(summary["previous_features"]["music_lyrics"])
        self.assertTrue(summary["previous_features"]["music_transport"])

        persisted = json.loads((self.output / "summary.json").read_text(encoding="utf-8"))
        self.assertTrue(persisted["previous_features"]["desktop"])
        self.assertEqual(persisted["native_case_count"], 27)
        self.assertIn("appearance", persisted["cases"])

    def test_suite_preflights_version_and_hashes_before_running_native_cases(self):
        with patch.object(
            qualification,
            "_read_version",
            side_effect=[
                "HarborDesk Dock 0.6.0-preview.24",
                "HarborDesk Dock 0.6.0-preview.23",
            ],
        ), patch.object(qualification, "desktop_suite") as desktop_suite:
            desktop_suite.return_value = {
                "passed": True,
                "exe_sha256": qualification._sha256(self.candidate),
                "previous_sha256": qualification._sha256(self.previous),
                "cases": {
                    name: {"passed": True}
                    for name in qualification.INHERITED_CASES | {"appearance"}
                },
            }
            self.output.mkdir()
            (self.output / "summary.json").write_text(
                json.dumps(desktop_suite.return_value), encoding="utf-8"
            )
            summary = qualification.suite(self.candidate, self.previous, self.output)

        desktop_suite.assert_called_once()
        self.assertTrue(desktop_suite.call_args.kwargs["previous_has_desktop"])
        self.assertEqual(summary["candidate_version"], "HarborDesk Dock 0.6.0-preview.24")
        self.assertEqual(summary["native_case_count"], 27)

    def test_portable_replay_entry_preserves_source_zip_extraction_route(self):
        self.assertIn("qualify_appearance.py", qualify_portable.SUITES)
        source = Path(qualify_portable.__file__).read_text(encoding="utf-8")
        self.assertIn("inspect_source_zip(source_zip", source)
        self.assertIn("_extract_source(source_zip", source)
        self.assertIn('source_root / "tools" / suite', source)

    def test_real_argparse_accepts_portable_positional_cli_in_subprocess(self):
        arguments = [self.candidate, self.previous, self.output]
        self._assert_subprocess_parses(arguments)

    def test_real_argparse_accepts_named_cli_in_subprocess(self):
        arguments = [
            self.candidate,
            "--previous",
            self.previous,
            "--out",
            self.output,
        ]
        self._assert_subprocess_parses(arguments)

    def _assert_subprocess_parses(self, arguments):
        project_root = Path(qualification.__file__).resolve().parent.parent
        code = (
            "import json,sys; from pathlib import Path; "
            "sys.path.insert(0,str(Path.cwd()/'tools')); "
            "from qualify_appearance import parse_args; "
            "a=parse_args(); print(json.dumps([str(a.exe),str(a.previous),str(a.out)]))"
        )
        child = subprocess.run(
            [sys.executable, "-B", "-X", "utf8", "-c", code, *map(str, arguments)],
            cwd=project_root,
            capture_output=True,
            check=False,
            text=True,
            encoding="utf-8",
            timeout=15,
        )
        self.assertEqual(child.returncode, 0, child.stderr)
        self.assertEqual(
            json.loads(child.stdout),
            [str(self.candidate), str(self.previous), str(self.output)],
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)
