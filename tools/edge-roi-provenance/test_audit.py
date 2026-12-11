import unittest
from audit import csv_rows, moving, source_evidence


class AuditTests(unittest.TestCase):
    def setUp(self):
        self.marks = {"frequency": 1000, "start": 100, "end": 900, "idle": 950}

    def test_static_dwm_frames_do_not_become_animation(self):
        report = moving(b"READY 1000\n100,1,-1\n200,1,0\n300,1,0\n", self.marks)
        self.assertEqual((report["moving_dwm_frames"], report["moving_changes"], report["clean_intervals"]), (3, 0, 0))
        self.assertFalse(report["adequate_clean_sample"])

    def test_three_clean_intervals_stay_missing(self):
        raw = b"READY 1000\n100,1,1\n200,1,1\n300,1,1\n400,1,1\n"
        report = moving(raw, self.marks)
        self.assertEqual(report["clean_intervals"], 3)
        self.assertEqual(report["cadence_p95"], "not_requalified")

    def test_original_accumulated_discontinuity_between_changes(self):
        report = moving(b"READY 1000\n100,1,1\n150,2,0\n200,1,1\n300,1,1\n", self.marks)
        self.assertEqual(report["coalesced_intervals"], 1)
        self.assertEqual(report["clean_intervals"], 1)

    def test_phase_end_is_excluded(self):
        report = moving(b"READY 1000\n100,1,1\n899,1,1\n900,1,1\n", self.marks)
        self.assertEqual(report["moving_dwm_frames"], 2)

    def test_original_threshold_boundary_is_thirty(self):
        for count in (30, 31):
            raw = ("READY 1000\n" + "".join(f"{100+i},1,1\n" for i in range(count))).encode()
            self.assertEqual(moving(raw, self.marks)["adequate_clean_sample"], count == 31)

    def test_bad_header_or_nonmonotonic_frame_rejected(self):
        for raw in (b"READY 999\n100,1,1\n", b"READY 1000\n100,1,1\n100,1,1\n",
                    b"READY 1000\n100,-1,1\n", b"READY 1000\n100,1,2\n"):
            with self.assertRaises(ValueError):
                moving(raw, self.marks)

    def test_csv_schema_and_missing_data_are_failures(self):
        for raw in (b"a,c\n1,2\n", b"a,b\n", b"a,b\n1,2,3\n", b"a,b\n1\n"):
            with self.assertRaises(ValueError):
                csv_rows(raw, ["a", "b"])

    def test_reviewed_sites_need_actual_source(self):
        self.assertEqual(source_evidence(b"a\nb\na\n", ["a"])["sites"][0]["lines"], [1, 3])
        with self.assertRaises(ValueError):
            source_evidence(b"a\n", ["missing"])


if __name__ == "__main__":
    unittest.main()
