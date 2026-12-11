import copy
import tempfile
from pathlib import Path
import unittest
from analyze import KINDS, analyze, write
from summarize import has_absolute_local_path


def fixture():
    header = dict(type="header", schema=1, pid=100, controller_tid=101, qpc_frequency_hz=10000000,
                  capacity=14, repeats=2, etw_sessions_started=0, privilege_adjustments=0,
                  wct_open_error=0, elevated_at_start=False)
    rows = [header]
    for repeat in (1, 2):
        for idx, kind in enumerate(KINDS):
            before = dict(qpc_before=0, qpc_after=1, kernel_100ns=0, user_100ns=0, cycles=100, times_error=0, cycles_error=0)
            cpu = kind not in ("sleep", "event_wait", "mutex_wait")
            after = dict(qpc_before=2000000, qpc_after=2000001, kernel_100ns=0, user_100ns=1000000 if cpu else 0, cycles=10000 if cpu else 101, times_error=0, cycles_error=0)
            tid = 110 + idx
            rows.append(dict(type="case", kind=kind, repeat=repeat, pid=100, tid=tid, joined=True,
                             enter=2, leave=1999999, before=before, after=after, wait_result=0,
                             affinity_requested=kind.startswith("cpu_contended_"), affinity_error=0, restore_affinity_error=0,
                             queued=3, first_finished=1500000, second_started=1500001, second_finished=1800000,
                             profiling=dict(query_error=0, enable_error=50, previously_enabled=False, read_before_error=0, read_after_error=0, disable_error=0,
                                            context_switches_before=0, context_switches_after=0, wait_reason_bitmap_before=0, wait_reason_bitmap_after=0),
                             wct=[dict(qpc_begin=100, qpc_end=102, error=0, dropped_foreign=0, dropped_unowned=0, nodes=[dict(pid=100, tid=tid, status=2, context_switches_raw=0, wait_time_raw=0)], lock_types=[]) for _ in range(3)]))
    return rows + [dict(type="footer", normal_exit=True, wct_closed=True, joined_threads=14, cases=14)]


class SchedulingContractTests(unittest.TestCase):
    def test_public_doc_urls_allowed_and_local_drive_paths_rejected(self):
        self.assertFalse(has_absolute_local_path('https://learn.microsoft.com/en-us/windows/win32/etw/system-providers'))
        self.assertTrue(has_absolute_local_path(r'"C:\\Users\\example\\file"'))
        self.assertTrue(has_absolute_local_path('"F:/data/file"'))

    def test_counter_contrasts_and_no_invented_ready_durations(self):
        report = analyze(fixture())
        self.assertEqual(len(report["cases"]), 14)
        self.assertFalse(report["capabilities"]["ready_vs_blocked_time_split_available"])
        self.assertTrue(all(r["ready_duration_ms"] is None and r["blocked_duration_ms"] is None for r in report["cases"]))

    def test_running_wct_status_does_not_classify_sleep_as_runnable(self):
        report = analyze(fixture())
        sleep = next(r for r in report["cases"] if r["kind"] == "sleep")
        self.assertEqual(sleep["wct_target_status_counts"], {"2": 3})
        self.assertIsNone(sleep["ready_duration_ms"])
        self.assertIsNone(sleep["blocked_duration_ms"])

    def test_foreign_process_or_unowned_thread_rejected(self):
        for key, value in (("pid", 900), ("tid", 999)):
            rows = fixture(); rows[1]["wct"][0]["nodes"][0][key] = value
            with self.assertRaises(ValueError): analyze(rows)

    def test_no_object_names_or_extra_wct_data(self):
        rows = fixture(); rows[1]["wct"][0]["nodes"][0]["path"] = "private"
        with self.assertRaises(ValueError): analyze(rows)

    def test_missing_cleanup_or_extra_case_rejected(self):
        for mutate in (lambda r: r.pop(), lambda r: r.insert(1, copy.deepcopy(r[1])), lambda r: r[-1].update(normal_exit=False), lambda r: r[1].update(joined=False)):
            rows = fixture(); mutate(rows)
            with self.assertRaises(ValueError): analyze(rows)

    def test_counter_errors_or_decreases_rejected(self):
        for mutate in (lambda r: r[1]["after"].update(cycles=0), lambda r: r[1]["before"].update(times_error=5), lambda r: r[1]["after"].update(qpc_before=1)):
            rows = fixture(); mutate(rows)
            with self.assertRaises(ValueError): analyze(rows)

    def test_cpu_accounting_quantization_is_preserved_not_clamped_to_ready(self):
        rows = fixture(); rows[1]["after"]["user_100ns"] = 2100000
        report = analyze(rows)
        self.assertLess(report["cases"][0]["wall_minus_accounted_cpu_ms"], 0)
        self.assertIsNone(report["cases"][0]["ready_duration_ms"])

    def test_etw_or_privilege_scope_changes_rejected(self):
        for key in ("etw_sessions_started", "privilege_adjustments"):
            rows = fixture(); rows[0][key] = 1
            with self.assertRaises(ValueError): analyze(rows)

    def test_same_cpu_affinity_failure_visible(self):
        rows = fixture(); rows[5]["affinity_error"] = 5
        with self.assertRaises(ValueError): analyze(rows)

    def test_queue_handoff_and_wait_failure_rejected(self):
        rows = fixture(); rows[7]["second_started"] = 0
        with self.assertRaises(ValueError): analyze(rows)
        rows = fixture(); rows[3]["wait_result"] = 258
        with self.assertRaises(ValueError): analyze(rows)

    def test_profiling_failure_or_enabled_counter_is_explicit(self):
        rows = fixture(); rows[1]["profiling"].update(enable_error=0, context_switches_after=7, wait_reason_bitmap_before=64, wait_reason_bitmap_after=16,
                                                   cycle_time_before=100, cycle_time_after=500, before_read_ticks=10, after_read_ticks=20)
        report = analyze(rows)
        self.assertEqual(report["cases"][0]["profiling_dispatch_switch_delta"], 7)
        # WaitReasonBitMap is read-and-reset since the preceding read, not cumulative.
        self.assertEqual(report["cases"][0]["profiling_wait_reason_bitmap"], 16)
        self.assertEqual(report["cases"][0]["profiling_cycle_delta_excluding_interruption"], 400)
        self.assertEqual(report["cases"][0]["profiling_read_wall_ms"], [.001, .002])
        self.assertIsNone(report["cases"][0]["blocked_duration_ms"])
        rows[1]["profiling"]["disable_error"] = 5
        with self.assertRaises(ValueError): analyze(rows)

    def test_profile_cycle_decrease_is_not_running_time(self):
        rows = fixture(); rows[1]["profiling"].update(enable_error=0, cycle_time_before=200, cycle_time_after=100)
        with self.assertRaises(ValueError): analyze(rows)

    def test_existing_output_not_overwritten(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "report.json"; p.write_bytes(b"original")
            with self.assertRaises(FileExistsError): write(p, {})
            self.assertEqual(p.read_bytes(), b"original")


if __name__ == "__main__":
    unittest.main()
