import unittest
from replay_fix import MEMBER, DEPENDENCIES, PUBLIC_HEADER, WORKER_HEADER, scope_check


class PatchScopeTests(unittest.TestCase):
    def inputs(self):
        before = {MEMBER: 'pub fn interactive() { keep_native_input(); }\n' + PUBLIC_HEADER + '\n    assert_real_playback();\n}\nfn close() { keep_cleanup(); }\n',
                  DEPENDENCIES: '[dependencies]\nfeatures = [\n    "Win32_UI_Input_KeyboardAndMouse",\n]\n'}
        wrapper = PUBLIC_HEADER + '\n std::thread::Builder::new().spawn(|| { ImmDisableIME(GetCurrentThreadId()); run(); }).join()\n}\n' + WORKER_HEADER
        after = {MEMBER: before[MEMBER].replace(PUBLIC_HEADER, wrapper),
                 DEPENDENCIES: before[DEPENDENCIES].replace('    "Win32_UI_Input_KeyboardAndMouse",', '    "Win32_UI_Input_Ime",\n    "Win32_UI_Input_KeyboardAndMouse",')}
        return before, after

    def test_hidden_wrapper_preserves_all_existing_checks_and_interactive_code(self):
        before, after = self.inputs()
        self.assertTrue(scope_check(before, after)["all_existing_self_check_assertions_identical"])

    def test_production_change_or_weakened_assertion_is_rejected(self):
        before, after = self.inputs()
        for old, new in (("keep_native_input", "disable_native_input"), ("assert_real_playback();", ""),
                         ("keep_cleanup();", "")):
            changed = dict(after, **{MEMBER: after[MEMBER].replace(old, new)})
            with self.subTest(old=old), self.assertRaisesRegex(ValueError, "interactive code or existing"):
                scope_check(before, changed)

    def test_diagnostic_logging_and_unrelated_dependency_changes_are_rejected(self):
        before, after = self.inputs()
        changed = dict(after, **{MEMBER: after[MEMBER].replace("run();", 'run(); MUSIC_HIDDEN_STAGE();')})
        with self.assertRaisesRegex(ValueError, "logging"):
            scope_check(before, changed)
        changed = dict(after, **{DEPENDENCIES: after[DEPENDENCIES] + 'other = "network"\n'})
        with self.assertRaisesRegex(ValueError, "dependencies"):
            scope_check(before, changed)

    def test_worker_without_ime_or_join_is_rejected(self):
        before, after = self.inputs()
        for missing in ("ImmDisableIME", ".join()"):
            changed = dict(after, **{MEMBER: after[MEMBER].replace(missing, "removed")})
            with self.subTest(missing=missing), self.assertRaisesRegex(ValueError, "initialization/join"):
                scope_check(before, changed)


if __name__ == "__main__":
    unittest.main()
