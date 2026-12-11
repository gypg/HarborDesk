"""Small offline fixtures: handoff races, lost segments, idle, bounds and safe builds."""
from __future__ import annotations

import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

import analyze
import build
import patch_source


class Trace:
    def __init__(self):
        self.rows = []
        self.tick = 0
        self.add("probe_begin", ticket=0, generation=0)
        self.add("interactive_begin", ticket=0, generation=0)
        self.add("clock_create", ticket=0, generation=0)

    def add(self, stage, value=0, *, ticket=1, generation=7, lane="ui", tick=None, phase=2):
        self.tick = self.tick + 10 if tick is None else tick
        self.rows.append(dict(type="event", seq=len(self.rows), ticks=self.tick, generation=generation,
                              ticket=ticket, phase=phase, lane=lane, stage=stage, value=value))
        return self

    def pair(self, stem, *, value=0, **kwargs):
        self.add(stem + "_begin", **kwargs)
        self.add(stem + "_end", value, **kwargs)
        return self

    def clock(self, ticket=1, generation=7, reject=None):
        kw = dict(ticket=ticket, generation=generation, lane="clock")
        self.add("wait_begin", **kw).pair("vblank", **kw).add("wait_end", 1, **kw)
        self.pair("gate_lock", **kw)
        if reject is not None:
            self.add("ticket_reject", reject, **kw)
        else:
            self.add("ticket_accept", **kw).add("post_begin", **kw).add("post_end", 1, **kw)
        return self

    def render(self, *, ticket=1, generation=7, skip=1, timer=False, orphan=False):
        kw = dict(ticket=ticket, generation=generation)
        if not orphan:
            self.add("timer_enter" if timer else "frame_enter", **kw)
            if not timer:
                self.pair("consume", value=1, **kw)
            self.add("advance_begin", **kw).pair("step", value=1, **kw).pair("refresh", **kw).add("update_begin", **kw)
        self.add("paint_begin", int(orphan), **kw).add("draw_begin", **kw)
        self.pair("resize", **kw).add("painter_begin", **kw).pair("end_draw", **kw).add("painter_end", **kw)
        self.pair("present", **kw).add("sample_begin", **kw)
        if skip:
            self.add("queries_skipped", skip, **kw)
        else:
            self.pair("last_present", **kw).pair("frame_stats", value=-2005270527, **kw)
        self.add("sample_end", **kw).add("draw_end", **kw).add("backend_dxgi", **kw).add("paint_end", **kw)
        if not orphan:
            self.add("update_end", **kw).add("advance_end", **kw).add("timer_exit" if timer else "frame_exit", **kw)
        return self

    def closed(self):
        for stage in ["window_destroy", "clock_stop", "clock_join_begin", "worker_exit", "clock_join_end", "run_exit"]:
            self.add(stage, 1 if stage == "run_exit" else 0, ticket=0, generation=0)
        return self

    def records(self, *, capacity=131072, **footer_overrides):
        footer = dict(type="footer", normal_shutdown=True, run_ok=True, worker_joined=True,
                      reserved=len(self.rows), written=len(self.rows), overflow=0, unfinished_slots=0,
                      after_seal=0, clock_errors=0)
        footer.update(footer_overrides)
        return [dict(type="header", schema=1, diagnostic=True, source_commit=patch_source.COMMIT,
                     qpc_frequency_hz=10000, capacity=capacity), *self.rows, footer]

    def report(self, **kwargs):
        records = self.records(**kwargs)
        return analyze.analyze_records(records[0], self.rows, records[-1], "0" * 64, "synthetic")


class AnalyzeTests(unittest.TestCase):
    def test_complete_disabled_query_is_explicit_not_missing(self):
        r = Trace().clock().render().closed().report()
        self.assertTrue(r["integrity_ok"])
        self.assertEqual(r["statuses"], {"executed": 1})
        self.assertEqual(r["query_skip_counts"], {"present_trace_disabled": 1})
        self.assertNotIn("frame_stats_query", r["wall_summaries"])
        self.assertIn("vblank_return_to_post_begin", r["wall_summaries"])

    def test_actual_query_api_failure_still_has_measured_span(self):
        r = Trace().clock().render(skip=0).closed().report()
        self.assertTrue(r["integrity_ok"])
        self.assertEqual(r["wall_summaries"]["frame_stats_query"]["count"], 1)
        self.assertEqual(r["query_skip_counts"], {})

    def test_frame_entry_before_post_return_is_a_valid_handoff(self):
        t = Trace().clock().render().closed()
        enter = next(r for r in t.rows if r["stage"] == "frame_enter")
        post_end = next(r for r in t.rows if r["stage"] == "post_end")
        post_end["ticks"] = enter["ticks"] + 1
        r = t.report()
        self.assertTrue(r["integrity_ok"])
        self.assertTrue(r["tickets"][0]["entry_before_post_return"])
        self.assertIn("post_return_after_entry", r["wall_summaries"])
        self.assertNotIn("post_return_to_entry", r["wall_summaries"])

    def test_discarded_stale_backlog_and_idle_are_separate(self):
        t = Trace().clock(reject=4).clock(ticket=2, reject=8).clock(ticket=3, reject=2)
        t.add("clock_idle", ticket=0).add("clock_active", ticket=0, generation=8).closed()
        r = t.report()
        self.assertTrue(r["integrity_ok"])
        self.assertEqual(r["statuses"], {"discarded": 3})
        self.assertEqual([x["rejected_because"] for x in r["tickets"]], [["stale_generation"], ["backlog"], ["inactive"]])
        self.assertEqual(r["idle_intervals"][0]["ended_by"], "clock_active")
        self.assertNotIn("step", r["wall_summaries"])

    def test_pause_cancellation_with_stale_queued_message(self):
        t = Trace().clock().add("pending_cancel", 1).add("frame_enter").pair("consume", value=0).add("frame_exit").closed()
        r = t.report()
        self.assertTrue(r["integrity_ok"])
        self.assertEqual(r["tickets"][0]["cancelled_by"], ["pause"])
        self.assertEqual(r["tickets"][0]["status"], "rejected_at_frame")

    def test_post_failure_does_not_become_a_successful_frame(self):
        t = Trace().clock()
        next(r for r in t.rows if r["stage"] == "post_end")["value"] = 0
        r = t.add("pending_cancel", 4).closed().report()
        self.assertTrue(r["integrity_ok"])
        self.assertEqual(r["statuses"], {"post_failed": 1})

    def test_missing_entire_step_pair_remains_visible(self):
        t = Trace().clock().render().closed()
        t.rows = [r for r in t.rows if r["stage"] not in ("step_begin", "step_end")]
        r = t.report()
        self.assertFalse(r["integrity_ok"])
        self.assertIn("step_begin", r["tickets"][0]["missing"])
        self.assertIn("step_end", r["tickets"][0]["missing"])

    def test_missing_end_of_call_is_visible(self):
        t = Trace().clock().render(skip=0).closed()
        t.rows = [r for r in t.rows if r["stage"] != "frame_stats_end"]
        r = t.report()
        self.assertFalse(r["integrity_ok"])
        self.assertIn("frame_stats_end", r["tickets"][0]["missing"])

    def test_one_skipped_query_cannot_hide_another_missing_query(self):
        t = Trace().clock().render(skip=1).render(orphan=True, skip=0).closed()
        t.rows = [r for r in t.rows if r["stage"] not in ("frame_stats_begin", "frame_stats_end")]
        r = t.report()
        self.assertFalse(r["integrity_ok"])
        self.assertIn("frame_stats_begin", r["tickets"][0]["missing"])

    def test_identical_generation_distinct_ticket_is_never_merged(self):
        t = Trace().clock(ticket=1).render(ticket=1).clock(ticket=2, reject=8).clock(ticket=3).render(ticket=3).closed()
        r = t.report()
        self.assertEqual(r["ticket_count"], 3)
        self.assertEqual(r["statuses"], {"discarded": 1, "executed": 2})

    def test_cold_paint_and_timer_need_no_vblank_segment(self):
        r = Trace().render(orphan=True, generation=0).render(ticket=2, timer=True, generation=0).closed().report()
        self.assertTrue(r["integrity_ok"])
        self.assertEqual(r["statuses"], {"unsolicited_paint": 1, "timer_fallback": 1})

    def test_unconsumed_post_is_not_misclassified_idle(self):
        r = Trace().clock().closed().report()
        self.assertFalse(r["integrity_ok"])
        self.assertEqual(r["statuses"], {"posted_not_consumed": 1})

    def test_truncation_late_writer_and_bad_shutdown_cannot_pass(self):
        t = Trace().clock().render().closed()
        for overrides in (dict(overflow=1), dict(unfinished_slots=1), dict(after_seal=1),
                          dict(clock_errors=1), dict(worker_joined=False), dict(normal_shutdown=False)):
            with self.subTest(overrides=overrides):
                self.assertFalse(t.report(**overrides)["integrity_ok"])

    def test_multi_paint_cross_segment_is_marked_ambiguous(self):
        t = Trace().clock().render().render(orphan=True).closed()
        r = t.report()
        self.assertIn("paint_to_present", r["tickets"][0]["ambiguous_cross_spans"])
        self.assertEqual(r["wall_summaries"]["present_api"]["count"], 2)

    def test_ticket_mismatch_is_an_anomaly(self):
        r = Trace().clock().render().add("ticket_mismatch").closed().report()
        self.assertFalse(r["integrity_ok"])
        self.assertIn("gate_and_message_ticket_mismatch", r["tickets"][0]["anomalies"])

    def test_false_normal_footer_does_not_replace_cleanup_evidence(self):
        t = Trace().clock().render().closed()
        for stage in ("clock_join_end", "window_destroy", "run_exit"):
            with self.subTest(stage=stage):
                mutated = [r for r in t.rows if r["stage"] != stage]
                records = t.records()
                r = analyze.analyze_records(records[0], mutated, records[-1], "0" * 64, "synthetic")
                self.assertFalse(r["integrity_ok"])
                self.assertTrue(r["global_missing"])

    def test_constructed_events_are_labeled(self):
        r = Trace().add("constructed_events", 1, ticket=0).clock().render().closed().report()
        self.assertEqual(r["event_source"], "constructed")


class ReadbackTests(unittest.TestCase):
    def write(self, root, records):
        p = Path(root) / "构造事件.jsonl"
        p.write_text("".join(json.dumps(r) + "\n" for r in records), encoding="utf-8")
        return p

    def test_native_schema_utf8_readback_and_quantiles(self):
        with tempfile.TemporaryDirectory() as root:
            t = Trace().clock().render().closed()
            h, rows, f, sha = analyze.read_trace(self.write(root, t.records()))
            self.assertEqual(len(rows), len(t.rows))
            self.assertEqual(len(sha), 64)
            self.assertTrue(analyze.analyze_records(h, rows, f, sha, "fixture")["integrity_ok"])
            self.assertEqual(analyze.summary(list(range(1, 21)))["p95_ms"], 19)

    def test_missing_footer_and_duplicate_seq_rejected(self):
        for mutation in (lambda r: r.pop(), lambda r: r[2].update(seq=r[1]["seq"]),
                         lambda r: r[0].update(qpc_frequency_hz=0), lambda r: r[-1].update(written=0),
                         lambda r: r[1].update(stage="private title"), lambda r: r[1].update(ticks=-1)):
            with self.subTest(mutation=mutation), tempfile.TemporaryDirectory() as root:
                records = Trace().clock().render().closed().records()
                mutation(records)
                with self.assertRaises(ValueError):
                    analyze.read_trace(self.write(root, records))

    def test_report_cli_refuses_overwrite(self):
        with tempfile.TemporaryDirectory() as root:
            path = self.write(root, Trace().clock().render().closed().records())
            report = Path(root) / "report.json"
            args = [sys.executable, str(Path(analyze.__file__)), "--input", str(path), "--report", str(report)]
            first = subprocess.run(args, capture_output=True, text=True)
            self.assertEqual(first.returncode, 0, first.stderr)
            original = report.read_bytes()
            second = subprocess.run(args, capture_output=True, text=True)
            self.assertEqual(second.returncode, 2)
            self.assertEqual(report.read_bytes(), original)


class BuildSafetyTests(unittest.TestCase):
    def test_unsafe_archive_names_are_rejected(self):
        for name in ("../x", "/x", "C:/x", "a\\b", "a//b", "a/./b", "NUL.txt", "a/b.", "a/b "):
            with self.subTest(name=name), self.assertRaises(ValueError):
                build.safe_member(name)
        self.assertEqual(build.safe_member("crates/示例/src/lib.rs"), "crates/示例/src/lib.rs")

    def tar(self, path, members):
        with tarfile.open(path, "w") as out:
            for name, data, kind in members:
                info = tarfile.TarInfo(name)
                info.type = kind
                info.size = len(data) if kind == tarfile.REGTYPE else 0
                info.linkname = "../outside" if kind == tarfile.SYMTYPE else ""
                out.addfile(info, io.BytesIO(data))

    def test_archive_collision_symlink_and_traversal_fail_before_extraction(self):
        cases = [[("A", b"x", tarfile.REGTYPE), ("a", b"y", tarfile.REGTYPE)],
                 [("link", b"", tarfile.SYMTYPE)], [("../outside", b"x", tarfile.REGTYPE)]]
        for members in cases:
            with self.subTest(members=members), tempfile.TemporaryDirectory() as root:
                archive, dest = Path(root) / "source.tar", Path(root) / "source"
                self.tar(archive, members)
                with self.assertRaises(ValueError): build.extract_source(archive, dest)
                self.assertFalse(dest.exists())

    def test_valid_small_utf8_snapshot_extracts_exact_bytes(self):
        with tempfile.TemporaryDirectory() as root:
            archive, dest = Path(root) / "source.tar", Path(root) / "source"
            self.tar(archive, [("crates/示例/a.rs", b"example\n", tarfile.REGTYPE)])
            hashes = build.extract_source(archive, dest)
            self.assertEqual((dest / "crates/示例/a.rs").read_bytes(), b"example\n")
            self.assertEqual(hashes["crates/示例/a.rs"], build.digest(dest / "crates/示例/a.rs"))

    def test_existing_output_and_worktree_output_are_rejected(self):
        with tempfile.TemporaryDirectory() as root:
            repo = Path(root) / "repo"; repo.mkdir()
            existing = Path(root) / "existing"; existing.mkdir()
            (existing / "sentinel").write_bytes(b"keep")
            for candidate in (existing, repo / "target", Path(root)):
                with self.subTest(candidate=candidate), self.assertRaises(ValueError):
                    build.new_output(candidate, repo)
            self.assertEqual((existing / "sentinel").read_bytes(), b"keep")

    def test_fixed_source_tamper_is_rejected(self):
        before = {path: b"tampered\n" for path in patch_source.EDITS}
        with self.assertRaisesRegex(ValueError, "preimage mismatch"):
            patch_source.patched(before, b"payload")

    def test_missing_patch_member_is_named_value_error(self):
        with self.assertRaisesRegex(ValueError, "members differ"):
            patch_source.patched({}, b"payload")

    def test_reparse_component_is_rejected_without_resolving_it_away(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root)
            original = Path.lstat
            def injected(p):
                if p == path:
                    return mock.Mock(st_mode=0o040755, st_file_attributes=0x400)
                return original(p)
            with mock.patch.object(Path, "lstat", injected), self.assertRaises(ValueError):
                build.no_reparse(path)


if __name__ == "__main__":
    unittest.main(verbosity=2)
