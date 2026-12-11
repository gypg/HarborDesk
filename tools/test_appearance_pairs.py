"""材质相邻版本契约与失效注入；产品实测由 dock_appearance_smoke.py 单独执行。"""

from __future__ import annotations

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import dock_appearance_smoke as appearance


class AppearancePairTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="AppearancePairs-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)

    def scenario(self, ui=None, *, capable=True, directory="scenario"):
        proof = {"checks": {}}
        ui = ui if ui is not None else appearance.FakeDock(previous_has_appearance=capable)
        scenario = appearance.Scenario(
            ui, Path("candidate.exe"), Path("previous.exe"), self.root / directory, proof,
            previous_has_appearance=capable,
        )
        return scenario, proof

    def test_exact_adjacent_pair_and_capability_flag_are_required(self):
        def version(revision, base="0.6.0"):
            return f"HarborDesk Dock {base}-preview.{revision}"

        appearance.validate_versions(version(24), version(23))
        appearance.validate_versions(version(25), version(24), previous_has_appearance=True)
        for candidate, previous, flag in (
            (version(25), version(24), False),
            (version(24), version(23), True),
            (version(25), version(23), True),
            (version(25), version(25), True),
            (version(26), version(24), True),
            (version(24), version(22), False),
            (version(25, "0.6.1"), version(24), True),
            (version(24, "0.6.1"), version(23), False),
            (version(25) + " extra", version(24), True),
            (version(25), "not a version", True),
        ):
            with self.subTest(candidate=candidate, previous=previous, flag=flag):
                with self.assertRaises(AssertionError):
                    appearance.validate_versions(candidate, previous, previous_has_appearance=flag)

    def test_cli_keeps_24_23_default_and_exposes_25_24_flag(self):
        command = ["candidate.exe", "--previous", "previous.exe"]
        self.assertFalse(appearance.parse_args(command).previous_has_appearance)
        self.assertTrue(appearance.parse_args(command + ["--previous-has-appearance"]).previous_has_appearance)
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
            appearance.parse_args(["--self-test", "--previous-has-appearance"])
        self.assertEqual(error.exception.code, 2)

    def test_cli_passes_the_explicit_contract_to_check(self):
        args = appearance.parse_args(["candidate.exe", "--previous", "previous.exe", "--previous-has-appearance"])
        with patch.object(appearance, "parse_args", return_value=args), patch.object(
            appearance, "check", return_value={"status": "PASS"}
        ) as check, contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(appearance.main(), 0)
        check.assert_called_once_with(Path("candidate.exe"), Path("previous.exe"), None,
                                      previous_has_appearance=True)

    def test_new_contract_retains_all_24_scenarios_and_adds_previous_save(self):
        legacy, old_proof = self.scenario(capable=False, directory="legacy")
        legacy.run()
        current, new_proof = self.scenario(directory="current")
        current.run()
        self.assertEqual(len(old_proof["checks"]), 24)
        self.assertEqual(len(new_proof["checks"]), 25)
        self.assertEqual(set(new_proof["checks"]) - set(old_proof["checks"]),
                         {"previous_save_shared_preference"})
        self.assertTrue(set(old_proof["checks"]) <= set(new_proof["checks"]))
        self.assertTrue(all(row["status"] == "PASS" for row in new_proof["checks"].values()))

    def test_previous_reads_nondefault_candidate_preference_and_has_both_commands(self):
        scenario, proof = self.scenario()
        scenario.run()
        observations = proof["checks"]["actual_previous_rollback"]["observations"]
        self.assertEqual(observations[0]["material"], "frosted")
        self.assertTrue(any(row["edge"] for row in observations))
        for row in observations:
            self.assertEqual({item["id"] for item in row["preference_menu"]}, {166, 167})

    def test_previous_save_is_read_back_as_a_different_nondefault_material(self):
        scenario, proof = self.scenario()
        scenario.run()
        old_save = proof["checks"]["previous_save_shared_preference"]
        self.assertEqual([row["preset"] for row in old_save["saved_files"]], ["liquid", "transparent"])
        saves = [row for row in old_save["selections"] if row["command_id"] == appearance.SAVE]
        self.assertTrue(all(row["selected_from_live_menu"] and not row["disabled"] for row in saves))
        returned = proof["checks"]["return_to_candidate"]["observations"]
        self.assertTrue(all(row["material"] == "transparent" for row in returned))
        self.assertNotEqual(returned[0]["material"], appearance.DEFAULT)

    def test_missing_or_duplicate_previous_commands_fail(self):
        controls = [{"id": 166, "label": "保存"}, {"id": 167, "label": "清除"}]
        appearance.preference_items(controls, True)
        for items in ([], controls[:1], controls[1:], controls + controls[:1]):
            with self.subTest(items=items), self.assertRaises(AssertionError):
                appearance.preference_items(items, True)
        scenario, proof = self.scenario(appearance.FakeDock())
        with self.assertRaises(AssertionError):
            scenario.run()
        self.assertEqual(proof["checks"]["actual_previous_rollback"]["status"], "FAIL")

    def test_previous_falling_back_to_default_fails(self):
        class IgnoresPreviousSaved(appearance.FakeDock):
            def run(self, exe, local, exercise):
                def ignore(dock, desk):
                    if self.old:
                        self.material = appearance.DEFAULT
                    return exercise(dock, desk)
                return super().run(exe, local, ignore)

        scenario, proof = self.scenario(IgnoresPreviousSaved(previous_has_appearance=True))
        with self.assertRaises(AssertionError):
            scenario.run()
        failed = proof["checks"]["actual_previous_rollback"]
        self.assertEqual(failed["status"], "FAIL")
        self.assertEqual(failed["observations"][0]["material"], appearance.DEFAULT)

    def test_previous_pretending_to_save_fails(self):
        class IgnoresPreviousSave(appearance.FakeDock):
            def choose(self, dock, desk, ident, **kwargs):
                if self.old and ident == appearance.SAVE:
                    return {"command_id": ident, "disabled": False, "selected_from_live_menu": True}
                return super().choose(dock, desk, ident, **kwargs)

        scenario, proof = self.scenario(IgnoresPreviousSave(previous_has_appearance=True))
        # 模型同步写入，失败可立即断言；原生路径保留有界等待。
        def immediate(path, preset):
            appearance.require(appearance.saved_preset(path) == preset, "旧版没有保存")
        with patch.object(scenario, "expect_saved", side_effect=immediate), self.assertRaises(AssertionError):
            scenario.run()
        self.assertEqual(proof["checks"]["previous_save_shared_preference"]["status"], "FAIL")

    def test_previous_read_must_preserve_config_fingerprint(self):
        class RewritesOnPreviousRead(appearance.FakeDock):
            def run(self, exe, local, exercise):
                def rewrite(dock, desk):
                    if self.old:
                        path = local / appearance.CONFIG
                        path.write_bytes(path.read_bytes() + b" ")
                    return exercise(dock, desk)
                return super().run(exe, local, rewrite)

        scenario, proof = self.scenario(RewritesOnPreviousRead(previous_has_appearance=True))
        with self.assertRaises(AssertionError):
            scenario.run()
        self.assertEqual(proof["checks"]["actual_previous_rollback"]["status"], "FAIL")

    def test_previous_protects_corrupt_and_future_files_in_both_window_modes(self):
        scenario, proof = self.scenario()
        scenario.run()
        for kind in ("corrupt", "future"):
            row = proof["checks"][f"{kind}_rollback_previous"]
            self.assertEqual(row["status"], "PASS")
            self.assertEqual(row["observations"][0]["material"], appearance.DEFAULT)
            self.assertEqual([item["command_id"] for item in row["selections"]
                              if item["command_id"] in (166, 167)], [166, 167, 166, 167])

    def test_previous_overwriting_corrupt_or_future_file_fails(self):
        for kind in ("corrupt", "future"):
            class OverwritesProtected(appearance.FakeDock):
                def choose(self, dock, desk, ident, **kwargs):
                    if self.old and self.local.name == kind and ident in (166, 167):
                        (self.local / appearance.CONFIG).write_text(
                            json.dumps({"version": 1, "preset": self.material}), encoding="utf-8")
                        return {"command_id": ident, "disabled": False, "selected_from_live_menu": True}
                    return super().choose(dock, desk, ident, **kwargs)

            with self.subTest(kind=kind):
                scenario, proof = self.scenario(
                    OverwritesProtected(previous_has_appearance=True), directory=kind)
                with self.assertRaises(AssertionError):
                    scenario.run()
                self.assertEqual(proof["checks"][f"{kind}_rollback_previous"]["status"], "FAIL")


if __name__ == "__main__":
    unittest.main()
