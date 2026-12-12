import unittest

import package


class TrialContracts(unittest.TestCase):
    def test_launcher_has_both_versions_and_all_modes(self):
        text = package.runner("a" * 64, package.OLD_SHA).decode("utf-8-sig")
        self.assertIn("ValidateSet('35','36')", text)
        self.assertIn("'35'='" + package.BASE_VERSION + "'", text)
        self.assertIn("'36'='" + package.VERSION_TEXT + "'", text)
        self.assertIn("--countdown-days-check", text)
        self.assertIn("--countdown-days", text)
        self.assertIn("conflicting_modes", text)
        self.assertNotIn("'33'", text)
        self.assertNotIn("'34'", text)

    def test_launcher_keeps_literal_path_hash_and_profile_guards(self):
        text = package.runner("a" * 64, package.OLD_SHA).decode("utf-8-sig")
        self.assertIn("Get-Item -LiteralPath $TrialDirectory", text)
        self.assertIn("unexpected_trial_executable", text)
        self.assertIn("unexpected_link_in_trial", text)
        self.assertIn("$info.UseShellExecute=$false", text)
        self.assertIn("foreach($key in $dirs.Keys)", text)
        self.assertIn(package.COUNTDOWN_CHECK, text)

    def test_cmd_paths_stay_in_environment_not_command_strings(self):
        text = package.command("-Version '36' -CountdownCheck").decode("ascii")
        self.assertIn("WildcardPattern]::Escape($env:HARBOR_TRIAL_START)", text)
        self.assertIn("-TrialDirectory", text)
        self.assertIn("exit /b %ERRORLEVEL%", text)


if __name__ == "__main__":
    unittest.main()
