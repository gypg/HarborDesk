import unittest
from report_live import overlap, origin_bracket


class AssociationTests(unittest.TestCase):
    def test_nested_overlap_does_not_double_count(self):
        self.assertEqual(overlap(10, 30, [(0, 20), (12, 18), (20, 40)]), 20)

    def test_outside_and_zero_length_spans(self):
        self.assertEqual(overlap(10, 30, [(0, 10), (30, 40), (20, 20)]), 0)

    def test_partial_overlap_and_gaps(self):
        self.assertEqual(overlap(10, 30, [(0, 12), (18, 20), (28, 40)]), 6)

    def test_backwards_query_rejected(self):
        with self.assertRaises(ValueError):
            overlap(20, 10, [])

    def test_synchronous_phase_bounds_keep_uncertainty(self):
        events = [{"stage": "phase", "value": n, "ticks": t}
                  for n, t in [(1, 10), (2, 30), (3, 50)]]
        self.assertEqual(origin_bracket(events, {"start": 112, "end": 130, "idle": 151}), (101, 102))

    def test_duplicate_or_contradictory_phase_rejected(self):
        events = [{"stage": "phase", "value": n, "ticks": t}
                  for n, t in [(1, 10), (2, 30), (3, 50)]]
        with self.assertRaises(ValueError):
            origin_bracket(events + [events[0]], {"start": 112, "end": 130, "idle": 151})
        with self.assertRaises(ValueError):
            origin_bracket(events, {"start": 100, "end": 130, "idle": 151})


if __name__ == "__main__":
    unittest.main()
