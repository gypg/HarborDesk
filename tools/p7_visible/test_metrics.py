import unittest

from metrics import metrics, return_metrics


class CompositionTests(unittest.TestCase):
    def test_ignore_unrelated_repaints_and_separate_coalesced_updates(self):
        rows = [(n * 10, 1, 1) for n in range(40)] + [
            (400, 2, 0),
            (410, 1, 1),
            (420, 1, 0),
            (440, 1, 1),
            (510, 1, 0),
        ]
        s = metrics(rows, 1000, 0, 500, [50], 510)
        self.assertEqual(
            (s["changes"], s["clean_intervals"], s["coalesced_intervals"]), (42, 40, 1)
        )
        self.assertEqual((s["idle_changes"], s["over25_ms"], s["max_ms"]), (0, 1, 30))
        self.assertEqual(s["near_turn_intervals"], 6)

    def test_frozen_surface_or_wrong_clock_is_not_an_fps_measurement(self):
        with self.assertRaisesRegex(ValueError, "not enough"):
            metrics([(t, 1, 0) for t in range(80)], 1000, 0, 70, [], 75)
        with self.assertRaisesRegex(ValueError, "invalid duplication"):
            metrics([(12, 1, 1), (10, 1, 1)], 1000, 0, 70, [], 75)

    def test_leave_uses_only_changed_pixels_after_a_quiet_hold(self):
        s = return_metrics(
            [(120, 1, 0), (145, 1, 0), (157, 1, 1), (230, 1, 1), (260, 1, 0)],
            1000,
            150,
            250,
        )
        self.assertEqual(
            (s["leave_changes"], s["leave_first_ms"], s["leave_last_ms"]), (2, 7, 80)
        )

    def test_no_latency_claim_from_merged_or_still_moving_frames(self):
        for issue in [(140, 1, 1), (155, 2, 0)]:
            s = return_metrics(sorted([issue, (160, 1, 1)]), 1000, 150, 250)
            self.assertFalse(s["leave_clean"])
            self.assertIsNone(s["leave_first_ms"])
