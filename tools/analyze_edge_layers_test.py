"""纯离线回归：原始字节、完整轮次、跨层时钟语义及负向输入。"""

from __future__ import annotations

import copy
import csv
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import analyze_edge_layers as analysis


CONTROL = "a" * 64
CANDIDATE = "b" * 64
OBSERVER = "c" * 64


def csv_bytes(fields, rows):
    stream = io.StringIO(newline="")
    out = csv.DictWriter(stream, fieldnames=fields, lineterminator="\n")
    out.writeheader()
    out.writerows(rows)
    return stream.getvalue().encode("utf-8")


def fixture_data():
    marks = {"frequency": 6000, "start": 10000, "end": 34000, "leave": 37600,
             "idle": 42700, "turns": list(range(11800, 34000, 1800)), "input_p95_ms": 8.333}
    composed = b"READY 6000\n" + "".join(
        f"{stamp},1,{int(10000 <= stamp < 34000 or 37700 <= stamp <= 40600)}\n"
        for stamp in range(9700, 45000, 100)
    ).encode("ascii")
    submit, present = [], []
    for i in range(242):
        phase = 0 if i == 0 else 2 if i == 241 else 1
        submit.append({"phase": phase, "end_us": 20000 + round(i * 1000000 / 60),
                       "step_to_submit_us": 1000, "backend": "dxgi", "width_dip": 730 + (i % 6),
                       "hot": analysis.HOT[i % len(analysis.HOT)]})
        present.append({"epoch": 2, "phase": phase, "query_us": 25000 + round(i * 1000000 / 60),
                        "present_hr": "00000000", "last_submit": i + 3, "stats_hr": "00000000",
                        "present": i + 1, "refresh": 10000 + i, "sync_refresh": 10000 + i,
                        "sync_qpc": 9900 + i * 100, "omitted": 0})
    return marks, composed, csv_bytes(analysis.SUBMIT_FIELDS, submit), csv_bytes(analysis.PRESENT_FIELDS, present)


def put_doc(path, doc):
    path.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")


def make_series(root, exe_sha):
    root.mkdir(parents=True)
    series = {"exe_sha256": exe_sha, "observer_sha256": OBSERVER, "planned_pairs": 3,
              "complete": True, "passed": True, "device": {"build": 19045, "width": 1920,
              "height": 1080, "refresh_hz": 60, "system_dpi": 96, "displays": 1}, "runs": []}
    for pair, percent in analysis.ORDER:
        folder = root / f"{pair}-{percent}"
        h = folder / "1-rust"
        h.mkdir(parents=True)
        marks, composed, submit, present = fixture_data()
        put_doc(h / "marks.json", marks)
        (h / "composed.csv").write_bytes(composed)
        (h / "submit.csv").write_bytes(submit)
        (h / "present.csv").write_bytes(present)
        _, _, values = analysis.composed_layer(composed, marks)
        sub, _, _ = analysis.submit_layer(submit)
        _, _, dxgi = analysis.presentation_layer(present, marks["frequency"])
        values.update(dxgi=dxgi, hot_slots=sub["hot_slots"], input_p95_ms=marks["input_p95_ms"],
                      dpi=round(96 * percent / 100), physical_dpi=96, foreground_preserved=True)
        put_doc(h / "result.json", values)
        put_doc(folder / "summary.json", {"edge": True, "full": True, "mode": "liquid",
                                          "runs": [{"subject": "rust", **values}]})
        gates = analysis.original_gates(values)
        series["runs"].append({"pair": pair, "layout_percent": percent, "measured": True,
                               "passed": all(gates.values()), "exit": 0, "checks": gates,
                               "values": {"subject": "rust", **values}})
    series["passed"] = all(r["passed"] for r in series["runs"])
    put_doc(root / "summary.json", series)


def make_pair(root):
    make_series(root / "control", CONTROL)
    make_series(root / "candidate", CANDIDATE)
    comparison = {"order": ["control", "candidate"], "pairs_each": 3,
                  "versions": {"control": "HarborDesk Dock 0.6.0-preview.25",
                               "candidate": "HarborDesk Dock 0.6.0-preview.26"},
                  "hashes": {"control": CONTROL, "candidate": CANDIDATE},
                  "observer_sha256": OBSERVER, "quiet_window_met": False,
                  "preflight_cpu": [21, 60, 35], "runs": {}}
    for role in ("control", "candidate"):
        comparison["runs"][role] = {"complete": True, "passed": True,
                                   "cpu": [10, 60, 20, 80], "cpu_median": 40,
                                   "cpu_sample_errors": []}
    put_doc(root / "comparison.json", comparison)


class LayerTests(unittest.TestCase):
    def test_quantiles_match_original_nearest_rank_not_interpolation(self):
        values = [1] * 19 + [40]
        result = analysis.distribution(values)
        self.assertEqual(result["p95"], 1)
        self.assertEqual(result["p99"], 40)
        self.assertIsNone(analysis.distribution([])["p95"])

    def test_submit_records_wall_span_and_reconstructed_start(self):
        _, _, raw, _ = fixture_data()
        result, _, active = analysis.submit_layer(raw)
        self.assertEqual(result["sweep_rows"], 240)
        self.assertEqual(result["step_to_submit_wall_ms"]["p95"], 1)
        self.assertAlmostEqual(result["completion_interval_ms"]["p95"], 16.667)
        self.assertEqual(len(active), 240)
        self.assertEqual(result["phase_rows"].get("3", 0), 0)

    def test_arbitrary_trace_origin_does_not_change_cadence_or_render_span(self):
        _, _, raw, _ = fixture_data()
        baseline, _, _ = analysis.submit_layer(raw)
        rows = list(csv.DictReader(io.StringIO(raw.decode())))
        for row in rows:
            row["end_us"] = int(row["end_us"]) + 5000000
        shifted, _, _ = analysis.submit_layer(csv_bytes(analysis.SUBMIT_FIELDS, rows))
        self.assertEqual(shifted, baseline)

    def test_bad_submit_times_columns_and_numbers_are_rejected(self):
        _, _, raw, _ = fixture_data()
        rows = list(csv.DictReader(io.StringIO(raw.decode())))
        mutations = [("end_us", rows[0]["end_us"]), ("phase", "4"), ("width_dip", "nan"),
                     ("backend", "private-user-path"), ("step_to_submit_us", "999999999")]
        for field, value in mutations:
            sample = copy.deepcopy(rows)
            sample[1][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                analysis.submit_layer(csv_bytes(analysis.SUBMIT_FIELDS, sample))
        with self.assertRaises(ValueError):
            analysis.submit_layer(raw.replace(b"phase,end_us", b"phase,unknown", 1))

    def test_qpc_mismatch_and_nonmonotonic_observation_fail(self):
        marks, raw, _, _ = fixture_data()
        with self.assertRaises(ValueError):
            analysis.composed_layer(raw.replace(b"READY 6000", b"READY 6001"), marks)
        with self.assertRaises(ValueError):
            analysis.composed_layer(raw.replace(b"9800,1,0", b"9700,1,0"), marks)
        with self.assertRaises(ValueError):
            analysis.composed_layer(raw.replace(b",1,1", b",1,2", 1), marks)

    def test_coalesced_observations_remain_excluded_by_original_rule_and_visible(self):
        marks, raw, _, _ = fixture_data()
        baseline, _, _ = analysis.composed_layer(raw, marks)
        sample, _, _ = analysis.composed_layer(raw.replace(b"11000,1,1", b"11000,2,1"), marks)
        self.assertEqual(sample["changes"], baseline["changes"])
        self.assertEqual(sample["coalesced_intervals"], 1)
        self.assertEqual(sample["clean_intervals"], baseline["clean_intervals"] - 1)
        self.assertEqual(sample["all_changed_interval_ms_including_coalesced"]["n"], baseline["changes"] - 1)

    def test_present_history_has_its_own_epoch_and_is_not_display_fps(self):
        _, _, _, raw = fixture_data()
        result, active, _ = analysis.presentation_layer(raw, 6000)
        self.assertEqual(result["categories"], {"first_valid": 1, "one_refresh": 239})
        self.assertEqual(result["last_submit_minus_last_reported_present_counts"]["median"], 2)
        self.assertEqual(len(active), 240)
        rows = list(csv.DictReader(io.StringIO(raw.decode())))
        rows[2]["epoch"] = "4"
        for row in rows[3:]:
            row["epoch"] = "4"
        result, _, _ = analysis.presentation_layer(csv_bytes(analysis.PRESENT_FIELDS, rows), 6000)
        self.assertEqual(result["categories"]["first_valid"], 2)

    def test_occlusion_disjoint_and_omitted_are_reported_not_called_drops(self):
        _, _, _, raw = fixture_data()
        rows = list(csv.DictReader(io.StringIO(raw.decode())))
        rows[1].update(present_hr="087a0001", stats_hr="", last_submit="", present="", refresh="", sync_refresh="", sync_qpc="")
        rows[2].update(stats_hr="887a000b", present="", refresh="", sync_refresh="", sync_qpc="")
        omitted = {key: "" for key in analysis.PRESENT_FIELDS}
        omitted["omitted"] = "7"
        rows.append(omitted)
        result, _, _ = analysis.presentation_layer(csv_bytes(analysis.PRESENT_FIELDS, rows), 6000)
        self.assertEqual(result["categories"]["occluded"], 1)
        self.assertEqual(result["categories"]["disjoint"], 1)
        self.assertEqual(result["omitted_in_entire_file"], 7)

    def test_counterexamples_refute_unique_causal_inference(self):
        result = analysis.offline_counterexamples()
        phase = result["constant_submission_with_composition_phase_variation"]
        self.assertLess(phase["submit_interval_ms"]["p95"], 22)
        self.assertGreater(phase["visible_change_interval_ms"]["p95"], 22)
        self.assertTrue(phase["submission_and_visible_event_counts_equal"])
        polling = result["historical_counter_polling"]
        self.assertTrue(polling["history_has_no_missing_events"])
        self.assertGreater(polling["repeat_samples"], 0)
        self.assertGreater(polling["jump_samples"], 0)


class IntegrityTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="离线帧分析-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.series = self.root / "series"
        make_series(self.series, CANDIDATE)

    def test_six_planned_runs_are_all_kept_even_when_a_gate_fails(self):
        doc = json.loads((self.series / "summary.json").read_bytes())
        # A failure of an independent existing gate must survive analysis.
        row = doc["runs"][0]
        row["values"]["foreground_preserved"] = False
        row["checks"]["foreground_preserved"] = False
        row["passed"] = False
        doc["passed"] = False
        folder = self.series / "1-100"
        put_doc(folder / "1-rust/result.json", {k: v for k, v in row["values"].items() if k != "subject"})
        put_doc(folder / "summary.json", {"edge": True, "full": True, "mode": "liquid",
                                          "runs": [{"subject": "rust", **row["values"]}]})
        put_doc(self.series / "summary.json", doc)
        result = analysis.analyze_series(self.series, "test-series", analysis.Inputs())
        self.assertEqual(len(result["runs"]), 6)
        self.assertEqual(result["aggregate"]["original_passed_runs"], 5)
        self.assertFalse(result["runs"][0]["original_passed"])
        self.assertFalse(result["runs"][0]["cross_layer"]["absolute_time_join_valid"])

    def test_missing_reordered_or_unmeasured_round_is_not_silently_skipped(self):
        path = self.series / "summary.json"
        original = json.loads(path.read_bytes())
        for mode in ("missing", "reordered", "unmeasured"):
            doc = copy.deepcopy(original)
            if mode == "missing":
                doc["runs"].pop()
            elif mode == "reordered":
                doc["runs"].reverse()
            else:
                doc["runs"][0]["measured"] = False
            put_doc(path, doc)
            with self.subTest(mode=mode), self.assertRaises(ValueError):
                analysis.analyze_series(self.series, "test-series", analysis.Inputs())

    def test_changed_trace_or_fabricated_report_is_rejected(self):
        raw = self.series / "1-100/1-rust/submit.csv"
        before = raw.read_bytes()
        # Mutate a measured hot slot, not only an unmeasured warm-up field.
        rows = list(csv.DictReader(io.StringIO(before.decode())))
        rows[1]["hot"] = "99"
        raw.write_bytes(csv_bytes(analysis.SUBMIT_FIELDS, rows))
        with self.assertRaises(ValueError):
            analysis.analyze_series(self.series, "test-series", analysis.Inputs())
        raw.write_bytes(before)
        path = self.series / "1-100/1-rust/result.json"
        doc = json.loads(path.read_bytes())
        doc["p95_ms"] = 1
        put_doc(path, doc)
        with self.assertRaises(ValueError):
            analysis.analyze_series(self.series, "test-series", analysis.Inputs())

    def test_input_mutation_during_analysis_is_detected(self):
        inputs = analysis.Inputs()
        path = self.series / "summary.json"
        inputs.read(path, "test-series/summary.json")
        path.write_bytes(path.read_bytes() + b"\n")
        with self.assertRaises(ValueError):
            inputs.finish()

    def test_report_is_utf8_path_free_and_cannot_overwrite(self):
        result = analysis.analyze_series(self.series, "test-series", analysis.Inputs())
        text = json.dumps(result, ensure_ascii=False)
        self.assertNotIn(str(self.root), text)
        path = self.root / "统计.json"
        analysis.write_report(path, result)
        before = path.read_bytes()
        self.assertIn("提交", before.decode("utf-8"))
        with self.assertRaises(FileExistsError):
            analysis.write_report(path, {"result": "different"})
        self.assertEqual(before, path.read_bytes())

    def test_full_pair_reports_cpu_scope_and_all_eighteen_rounds(self):
        pair = self.root / "pair"
        make_pair(pair)
        with patch.object(analysis, "source_audit", return_value={"reviewed_frame_path_identical": True}):
            result = analysis.analyze(self.series, pair, self.root, self.root, self.root)
        self.assertEqual(sum(len(s["runs"]) for s in result["series"]), 18)
        self.assertEqual(len(result["all_six_matched_run_differences"]), 6)
        self.assertFalse(result["load_context"]["quiet_window_met"])
        self.assertEqual(result["load_context"]["series_cpu_percent"]["control"]["samples"]["median"], 40)
        self.assertNotIn(str(self.root), json.dumps(result, ensure_ascii=False))
        comparison_path = pair / "comparison.json"
        doc = json.loads(comparison_path.read_bytes())
        doc["runs"]["control"]["cpu_median"] = 1
        put_doc(comparison_path, doc)
        with patch.object(analysis, "source_audit"), self.assertRaises(ValueError):
            analysis.analyze(self.series, pair, self.root, self.root, self.root)

    def test_cli_existing_output_refuses_before_read_or_subprocess(self):
        path = self.root / "report.json"
        path.write_bytes(b"old\n")
        with patch.object(analysis, "analyze") as analyze, patch.object(analysis.sys, "stderr", io.StringIO()):
            code = analysis.main(["--after-native", "unused", "--pair", "unused", "--lume", "unused",
                                  "--glassboard", "unused", "--report", str(path)])
        self.assertEqual(code, 1)
        analyze.assert_not_called()
        self.assertEqual(path.read_bytes(), b"old\n")


if __name__ == "__main__":
    unittest.main()
