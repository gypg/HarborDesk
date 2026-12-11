import copy
import unittest

from audit import COMMIT, FROZEN_SHA, R2_SHA
from delivery import REQUIRED_CASES, validate


class DeliveryTests(unittest.TestCase):
    def setUp(self):
        self.summary = {"result": "private_fixture_and_offline_tests_pass", "offline_exit_code": 0,
                        "physical_screen_capture": False, "composition_provenance": "not_tested", "r2_attribution": "unresolved"}
        self.native = {"result": "fixture_pass_cleanup_pending", "cases": [{"case": n, "qa_pass": True} for n in sorted(REQUIRED_CASES)],
                       "physical_screen_capture": False, "composition_provenance": "not_tested", "r2_attribution": "unresolved",
                       "desktop_pixels_read": 0}
        self.custody = {"result": "fixture_pass", "exit_code": 0, "final_exit_code": 0, "timed_out": False,
                        "physical_context_unchanged": True, "cleanup": {"passed": True, "remaining_owned_desktop_windows": 0,
                                                                        "desktop_closed": True}}
        self.audit = {"source_commit": COMMIT, "frozen_exe_sha256": FROZEN_SHA, "r2_exe_sha256": R2_SHA,
                      "inputs_unchanged": True, "original_round4_measured": False, "r2_attribution": "unresolved",
                      "rounds": [{"round": n} for n in ("1-control-100", "2-slot-100", "3-slot-150", "4-control-150")]}
        self.audit["rounds"][-1].update(moving_dwm_frames=227, moving_changes=4, clean_intervals=3,
                                        application_phase1_s_ok=281, adequate_clean_sample=False)

    def check(self):
        return validate(self.summary, self.native, self.custody, self.audit)

    def test_complete_fixture_keeps_attribution_unresolved(self):
        self.assertEqual(self.check()["r2_attribution"], "unresolved")

    def test_missing_duplicate_or_failed_native_case_is_rejected(self):
        original = copy.deepcopy(self.native["cases"])
        for cases in (original[:-1], original + [original[0]], [dict(row, qa_pass=False) for row in original]):
            self.native["cases"] = cases
            with self.assertRaisesRegex(ValueError, "native_cases"):
                self.check()

    def test_timeout_or_cleanup_failure_is_rejected(self):
        for field, value in (("timed_out", True), ("exit_code", None), ("physical_context_unchanged", False)):
            original = copy.deepcopy(self.custody)
            self.custody[field] = value
            with self.assertRaises(ValueError):
                self.check()
            self.custody = original
        self.custody["cleanup"]["remaining_owned_desktop_windows"] = 1
        with self.assertRaises(ValueError):
            self.check()

    def test_wrong_frozen_hash_and_reclassified_missing_data_rejected(self):
        self.audit["frozen_exe_sha256"] = "0" * 64
        with self.assertRaises(ValueError):
            self.check()
        self.audit["frozen_exe_sha256"] = FROZEN_SHA
        self.audit["original_round4_measured"] = True
        with self.assertRaises(ValueError):
            self.check()

    def test_no_composition_or_cause_claim_can_be_derived(self):
        for field in ("composition_provenance", "r2_attribution"):
            self.native[field] = "passed"
            with self.assertRaises(ValueError):
                self.check()
            self.native[field] = "not_tested" if field == "composition_provenance" else "unresolved"

    def test_round_order_or_changed_anomaly_rejected(self):
        self.audit["rounds"].reverse()
        with self.assertRaises(ValueError):
            self.check()
        self.audit["rounds"].reverse()
        self.audit["rounds"][-1]["moving_changes"] = 400
        with self.assertRaises(ValueError):
            self.check()


if __name__ == "__main__":
    unittest.main()
