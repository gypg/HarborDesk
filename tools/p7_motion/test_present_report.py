import unittest

from present_report import summarize


def r(p=1, v=1, *, epoch=1, phase=1, hr='00000000', stats='00000000', sync='12'):
    return dict(epoch=epoch, phase=phase, present_hr=hr, stats_hr=stats, present=p,
                refresh=v, sync_qpc=sync, omitted=0)


class Observations(unittest.TestCase):
    def test_repeats_spans_and_jumps_are_different(self):
        rows = [r(2, 30), r(2, 30, sync='9999'), r(3, 31), r(4, 34), r(7, 37)]
        self.assertEqual(summarize(rows)['categories'], dict(
            first_valid=1, repeat=1, one_refresh=1, refresh_span=1, present_count_jump=1))

    def test_invalid_observations_break_the_series(self):
        rows = [r(), r(0, 0), r(), r(hr='087a0001'), r(), r(stats='887a000b'), r(),
                r(stats='887a0004'), r(hr='887a0005'), r(0, 9)]
        s = summarize(rows)
        self.assertEqual(s['usable_counter_samples'], 4)
        self.assertEqual(s['categories'], dict(first_valid=4, no_presentation_counters=2,
            occluded=1, disjoint=1, stats_error_887a0004=1, present_status_887a0005=1))

    def test_never_compare_across_resize_output_or_phase(self):
        rows = [r(1, 9), r(8, 30, epoch=2), r(11, 34, epoch=2, phase=0), r(14, 38, epoch=2),
                r(1, 1, epoch=2), dict(omitted=7)]
        s = summarize(rows, 1)
        self.assertEqual(s['categories'], dict(first_valid=3, counter_reset=1))
        self.assertEqual((s['sampled_calls'], s['omitted_in_entire_file']), (4, 7))

    def test_zero_and_empty_are_not_displayed_frames(self):
        for rows in ([], [r(0, 0) for _ in range(10)]):
            self.assertEqual(summarize(rows)['usable_counter_samples'], 0)
