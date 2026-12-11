"""No GUI, desktop switching, product launch, observer or physical capture."""

import ctypes
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import isolated_edge_pair as m


class Fixture(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="isolated-pair-tests-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.proofs = self.root / "proofs"
        self.proofs.mkdir()
        self.previous = self.root / "control.exe"
        self.candidate = self.root / "candidate.exe"
        self.previous.write_bytes(b"control is never executed")
        self.candidate.write_bytes(b"candidate is never executed")
        self.helpers = self.root / "helpers"
        self.helpers.mkdir()
        self.observer = self.helpers / "HarborPresentProbe.exe"
        self.observer.write_bytes(b"observer is never executed")
        self.driver = self.root / "frozen/tools/edge_visible_series.py"
        self.driver.parent.mkdir(parents=True)
        self.driver.write_text("# frozen no-op fixture\n", encoding="utf8")
        runner = self.driver.parent / "p7_visible/run.py"
        runner.parent.mkdir()
        runner.write_text("# no-op\n", encoding="utf8")
        for relative in ("p7_visible/metrics.py", "p7_motion/present_report.py"):
            target = self.driver.parent / relative
            target.parent.mkdir(exist_ok=True)
            target.write_bytes((m.TOOLS / relative).read_bytes())
        self.p0, self.p1 = self.proofs / "25.json", self.proofs / "26.json"
        self.reference = self.proofs / "previous-comparison.json"
        self.hashes = dict(control=m.sha(self.previous), candidate=m.sha(self.candidate),
                           driver=m.sha(self.driver), observer=m.sha(self.observer))
        for key, path in (("control", self.p0), ("candidate", self.p1)):
            self.write(path, dict(version=m.VERSIONS[key], binary_sha256=self.hashes[key]))
        self.write(self.reference, dict(versions=m.VERSIONS, hashes={k: self.hashes[k] for k in m.ORDER},
                   order=list(m.ORDER), pairs_each=3, driver_sha256=self.hashes["driver"],
                   observer_sha256=self.hashes["observer"]))
        self.output = self.root / "new-evidence"

    def write(self, path, doc):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(doc), encoding="utf8")

    def prepare(self, **overrides):
        args = dict(previous=self.previous, previous_proof=self.p0, candidate=self.candidate,
                    candidate_proof=self.p1, helpers=self.helpers, driver=self.driver,
                    new_output=self.output, reference=self.reference)
        args.update(overrides)
        return m.prepare(**args)

    def rewrite(self, path, **changes):
        data = m.load(path)
        data.update(changes)
        self.write(path, data)


class Inputs(Fixture):
    def test_prepare_is_read_only_and_locks_original_measurement(self):
        before = {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in self.root.rglob("*") if p.is_file()}
        with patch.object(m, "Native", side_effect=AssertionError("USER32 called")), \
                patch.object(m.subprocess, "run", side_effect=AssertionError("process launched")):
            plan = self.prepare()
        self.assertEqual(plan["hashes"], self.hashes)
        self.assertFalse(self.output.exists())
        self.assertTrue(m.unchanged(plan))
        self.assertEqual(before, {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in before})

    def test_reject_wrong_candidate_version(self):
        self.rewrite(self.p1, version="HarborDesk Dock 0.6.0-preview.27")
        with self.assertRaisesRegex(m.Failure, "proof_version_mismatch_candidate"):
            self.prepare()

    def test_reject_skipped_previous_version(self):
        self.rewrite(self.p0, version="HarborDesk Dock 0.6.0-preview.24")
        with self.assertRaisesRegex(m.Failure, "proof_version_mismatch_control"):
            self.prepare()

    def test_reject_executable_hash_change(self):
        self.candidate.write_bytes(b"replacement")
        with self.assertRaisesRegex(m.Failure, "proof_hash_mismatch_candidate"):
            self.prepare()

    def test_reject_self_consistent_but_different_pair(self):
        self.candidate.write_bytes(b"replacement")
        self.rewrite(self.p1, binary_sha256=m.sha(self.candidate))
        with self.assertRaisesRegex(m.Failure, "reference_executable_mismatch_candidate"):
            self.prepare()

    def test_reject_unfrozen_driver_and_observer(self):
        for path, reason in ((self.driver, "driver"), (self.observer, "observer")):
            with self.subTest(reason=reason):
                original = path.read_bytes()
                path.write_bytes(b"different")
                with self.assertRaisesRegex(m.Failure, "frozen_" + reason + "_mismatch"):
                    self.prepare()
                path.write_bytes(original)

    def test_reject_missing_frozen_runner(self):
        (self.driver.parent / "p7_visible/run.py").unlink()
        with self.assertRaisesRegex(m.Failure, "frozen_visible_runner_missing"):
            self.prepare()

    def test_reject_identical_executables(self):
        self.candidate.write_bytes(self.previous.read_bytes())
        with self.assertRaisesRegex(m.Failure, "identical_executables"):
            self.prepare()

    def test_reject_reference_reordered_or_shortened(self):
        for changes in ({"order": ["candidate", "control"]}, {"pairs_each": 2},
                        {"versions": dict(m.VERSIONS, candidate="preview.27")}):
            with self.subTest(changes=changes):
                original = self.reference.read_bytes()
                self.rewrite(self.reference, **changes)
                with self.assertRaises(m.Failure):
                    self.prepare()
                self.reference.write_bytes(original)

    def test_refuses_existing_output_and_preserves_bytes(self):
        self.output.mkdir()
        path = self.output / "comparison.json"
        path.write_bytes(b"original failed result")
        with self.assertRaisesRegex(m.Failure, "output_already_exists"):
            self.prepare()
        self.assertEqual(path.read_bytes(), b"original failed result")

    def test_refuses_output_inside_original_evidence(self):
        with self.assertRaisesRegex(m.Failure, "output_inside_previous_evidence"):
            self.prepare(new_output=self.proofs / "new")

    def test_changed_protocol_detected_after_prepare(self):
        plan = self.prepare()
        (self.driver.parent / "p7_visible/run.py").write_bytes(b"modified during run")
        self.assertFalse(m.unchanged(plan))

    def test_reading_frozen_calculator_never_creates_bytecode(self):
        calculator = self.driver.parent / "p7_visible/metrics.py"
        with patch.object(m.sys, "dont_write_bytecode", False):
            module = m.read_module(calculator, "test_no_frozen_bytecode")
        self.assertTrue(callable(module.metrics))
        self.assertFalse((calculator.parent / "__pycache__").exists())

    def test_public_plan_has_no_paths_or_handles(self):
        plan = m.public_plan(self.prepare())
        text = json.dumps(plan)
        self.assertNotIn(str(self.root), text)
        self.assertNotIn("hwnd", text)
        self.assertIsNone(plan["version_regression_conclusion"])
        self.assertFalse(plan["replaces_physical_field_evidence"])

    def test_cli_without_execute_uses_no_physical_apis(self):
        args = [str(p) for p in (self.previous, self.p0, self.candidate, self.p1,
                                 self.helpers, self.driver, self.output)] + ["--reference", str(self.reference)]
        with patch.object(m, "Native", side_effect=AssertionError("physical API used")), \
                patch("sys.stdout", new_callable=io.StringIO) as stdout:
            self.assertEqual(m.main(args), 0)
        self.assertEqual(json.loads(stdout.getvalue())["result"], "PREPARED")
        self.assertFalse(self.output.exists())


class FakeSession:
    def __init__(self, failure=None, codes=(None, 0), escape=False, ready=True):
        self.calls, self.failure, self.codes = [], failure, iter(codes)
        self.escape, self.ready, self.last_code = escape, ready, None

    def call(self, name):
        self.calls.append(name)
        if name == self.failure:
            raise m.Failure(name + "_failed")

    def capture_original(self): self.call("capture_original")
    def create_owned(self): self.call("create_owned")
    def start_guard(self, timeout): self.call("start_guard")
    def start_worker(self): self.call("start_worker")
    def worker_ready(self): return self.ready
    def guard_alive(self): return self.failure != "dead_guard"
    def input_is_original(self): return self.failure != "changed_before_switch"
    def switch_once(self): self.call("switch_once")
    def arm_guard(self): self.call("arm_guard")
    def begin_measurement(self): self.call("begin_measurement")
    def input_is_owned(self): return not self.escape

    def worker_exit(self):
        self.last_code = next(self.codes, self.last_code)
        return self.last_code

    def stop_owned(self):
        self.call("stop_owned")
        return {"ok": True, "active_processes": 0}

    def restore_original(self):
        self.call("restore_original")
        return {"ok": True, "input_desktop_restored": True, "foreground_restored": True, "taskbar_restored": True}

    def finish_guard(self):
        self.call("finish_guard")
        return {"ok": True}

    def close(self):
        self.call("close")
        return {"ok": True}


class Lifecycle(unittest.TestCase):
    def run_fake(self, session, timeout=2):
        now = [0.]
        def sleep(duration): now[0] += duration
        return m.supervise(session, timeout, clock=lambda: now[0], sleep=sleep)

    def test_success_switches_once_then_stops_before_restoring(self):
        session = FakeSession()
        result = self.run_fake(session)
        self.assertIsNone(result["reason"])
        self.assertEqual(result["worker_exit_code"], 0)
        self.assertTrue(result["cleanup_ok"])
        self.assertEqual(session.calls.count("switch_once"), 1)
        self.assertLess(session.calls.index("stop_owned"), session.calls.index("restore_original"))
        self.assertEqual(session.calls[-4:], ["stop_owned", "restore_original", "finish_guard", "close"])

    def test_partial_startup_failures_always_cleanup(self):
        for name in ("capture_original", "create_owned", "start_guard", "start_worker", "switch_once", "begin_measurement"):
            with self.subTest(name=name):
                session = FakeSession(failure=name)
                result = self.run_fake(session)
                self.assertEqual(result["reason"], name + "_failed")
                self.assertEqual(session.calls[-4:], ["stop_owned", "restore_original", "finish_guard", "close"])
                self.assertLessEqual(session.calls.count("switch_once"), 1)

    def test_timeout_stops_job_and_restores(self):
        session = FakeSession(codes=(None,))
        result = self.run_fake(session, .2)
        self.assertEqual(result["reason"], "measurement_timeout")
        self.assertTrue(result["cleanup_ok"])
        self.assertIsNone(result["worker_exit_code"])

    def test_escape_stops_observer_before_restore(self):
        session = FakeSession(escape=True)
        result = self.run_fake(session)
        self.assertEqual(result["reason"], "input_desktop_escaped")
        self.assertEqual(session.calls[-4:], ["stop_owned", "restore_original", "finish_guard", "close"])

    def test_before_switch_escape_never_switches(self):
        session = FakeSession(failure="changed_before_switch")
        result = self.run_fake(session)
        self.assertEqual(result["reason"], "input_changed_before_switch")
        self.assertNotIn("switch_once", session.calls)

    def test_guard_death_is_not_a_pass(self):
        result = self.run_fake(FakeSession(failure="dead_guard"))
        self.assertEqual(result["reason"], "guardian_exited_during_measurement")

    def test_early_worker_exit_and_startup_timeout(self):
        result = self.run_fake(FakeSession(ready=False, codes=(17,)))
        self.assertEqual(result["reason"], "worker_exited_before_ready")
        result = self.run_fake(FakeSession(ready=False, codes=(None,)), .2)
        self.assertEqual(result["reason"], "worker_ready_timeout")

    def test_cleanup_error_does_not_skip_other_cleanup(self):
        for name in ("stop_owned", "restore_original", "finish_guard", "close"):
            with self.subTest(name=name):
                session = FakeSession(failure=name)
                result = self.run_fake(session)
                self.assertFalse(result["cleanup_ok"])
                self.assertEqual(session.calls[-4:], ["stop_owned", "restore_original", "finish_guard", "close"])

    def test_keyboard_interrupt_still_stops_job_first(self):
        session = FakeSession()
        session.begin_measurement = lambda: (_ for _ in ()).throw(KeyboardInterrupt())
        result = self.run_fake(session)
        self.assertEqual(result["reason"], "KeyboardInterrupt")
        self.assertTrue(result["cleanup_ok"])

    def test_abnormal_exit_cannot_pass_even_complete_data(self):
        lifecycle = self.run_fake(FakeSession(codes=(13,)))
        self.assertEqual(m.outcome(lifecycle, dict(complete=True, passed=True), True), "ERROR")

    def test_partial_and_dxgi_failure_not_measured(self):
        lifecycle = self.run_fake(FakeSession(codes=(1,)))
        self.assertEqual(m.outcome(lifecycle, dict(complete=False, passed=False), True), "NOT_MEASURED")
        self.assertEqual(m.outcome(lifecycle, dict(complete=True, passed=False), True), "FAIL")
        self.assertEqual(m.outcome(lifecycle, dict(complete=True, passed=True), False), "ERROR")


class Evidence(Fixture):
    """Synthetic files model receipts; these fixtures are never product evidence."""

    def build_evidence(self, passed=True):
        self.plan = self.prepare()
        self.measurement = self.root / "synthetic"
        compare = dict(order=list(m.ORDER), versions=m.VERSIONS, pairs_each=3,
                       hashes={k: self.hashes[k] for k in m.ORDER}, driver_sha256=self.hashes["driver"],
                       observer_sha256=self.hashes["observer"], runs={})
        for key in m.ORDER:
            group = dict(exe_sha256=self.hashes[key], observer_sha256=self.hashes["observer"],
                         planned_pairs=3, complete=True, passed=passed, runs=[],
                         device=dict(displays=1, refresh_hz=60, system_dpi=96))
            for n, pct in m.ROUNDS:
                folder = self.measurement / key / f"{n}-{pct}" / "1-rust"
                folder.mkdir(parents=True)
                marks = dict(frequency=6000, start=100, end=40000, turns=[18100],
                             leave=40800, idle=41700, input_p95_ms=8.)
                rows = [(t, 1, int(100 <= t < 40000 or 40800 <= t < 41200))
                        for t in range(0, 43000, 100 if passed else 150)]
                calculator = m.read_module(self.driver.parent / "p7_visible/metrics.py", "test_pair_metrics")
                values = dict(calculator.metrics(rows, 6000, 100, 40000, [18100], 41700),
                              **calculator.return_metrics(rows, 6000, 40800, 41700),
                              foreground_preserved=True, hot_slots=m.HOT, physical_dpi=96,
                              dpi=round(96 * pct/100))
                gates = m.assess(values)
                group["runs"].append(dict(pair=n, layout_percent=pct, exit=0, measured=True,
                                          passed=passed, checks=gates, values=dict(values, subject="rust")))
                self.write(folder / "result.json", values)
                self.write(folder.parent / "summary.json", dict(mode="liquid", full=True, edge=True,
                           runs=[dict(values, subject="rust")]))
                self.write(folder / "marks.json", marks)
                (folder / "submit.csv").write_text("phase,hot\n" + "".join(f"1,{x}\n" for x in m.HOT), encoding="utf8")
                (folder / "present.csv").write_text(
                    "epoch,phase,query_us,present_hr,last_submit,stats_hr,present,refresh,sync_refresh,sync_qpc,omitted\n"
                    "2,1,1,00000000,1,00000000,1,1,1,100,0\n", encoding="utf8")
                (folder / "composed.csv").write_text("READY 6000\n" +
                    "".join(f"{t},{a},{v}\n" for t, a, v in rows), encoding="utf8")
            self.write(self.measurement / key / "summary.json", group)
            compare["runs"][key] = dict(complete=True, passed=passed, exit_code=0 if passed else 1, cpu_median=47.5)
        self.write(self.measurement / "comparison.json", compare)

    def audit(self):
        return m.audit_evidence(self.plan, self.measurement)

    def test_complete_twelve_rounds_and_36_distinct_raw_csvs(self):
        self.build_evidence()
        audit = self.audit()
        self.assertTrue(audit["complete"], audit)
        self.assertTrue(audit["passed"], audit)
        raw = [r for g in audit["groups"].values() for row in g["rounds"] for r in row["raw"]]
        self.assertEqual(len(raw), 36)
        self.assertEqual(len({r["path"] for r in raw}), 36)

    def test_original_p95_threshold_failure_preserved(self):
        self.build_evidence(passed=False)
        audit = self.audit()
        self.assertTrue(audit["complete"], audit)
        self.assertFalse(audit["passed"])
        self.assertEqual(audit["groups"]["control"]["passed_rounds"], 0)

    def test_reordered_or_missing_round_rejected(self):
        self.build_evidence()
        path = self.measurement / "candidate/summary.json"
        original = m.load(path)
        for rows in (original["runs"][:-1], list(reversed(original["runs"])), original["runs"] + original["runs"][:1]):
            self.rewrite(path, runs=rows)
            audit = self.audit()
            self.assertFalse(audit["complete"])
            self.assertIn("missing_or_reordered_rounds", audit["errors"])

    def test_missing_or_empty_csv_is_not_measured(self):
        self.build_evidence()
        path = self.measurement / "candidate/3-150/1-rust/composed.csv"
        path.write_bytes(b"")
        self.assertFalse(self.audit()["complete"])
        path.unlink()
        self.assertFalse(self.audit()["complete"])

    def test_reused_hardlink_csv_rejected(self):
        self.build_evidence()
        source = self.measurement / "candidate/1-100/1-rust/submit.csv"
        dest = self.measurement / "candidate/1-150/1-rust/submit.csv"
        dest.unlink()
        os.link(source, dest)
        audit = self.audit()
        self.assertFalse(audit["complete"])
        self.assertIn("raw_csv_reused", audit["errors"])

    def test_bad_json_and_bad_hash_cannot_pass(self):
        self.build_evidence()
        path = self.measurement / "candidate/summary.json"
        original = path.read_bytes()
        path.write_text("bad JSON", encoding="utf8")
        self.assertFalse(self.audit()["complete"])
        path.write_bytes(original)
        self.rewrite(path, exe_sha256="0" * 64)
        self.assertIn("group_hash_mismatch", self.audit()["errors"])

    def test_forged_pass_flag_and_wrong_exit_cannot_pass(self):
        self.build_evidence(passed=False)
        path = self.measurement / "candidate/summary.json"
        doc = m.load(path)
        doc["runs"][0]["passed"] = True
        self.write(path, doc)
        self.assertIn("threshold_receipt_mismatch", self.audit()["errors"])

    def test_dxgi_error_preserved_without_fallback(self):
        self.build_evidence()
        path = self.measurement / "control/1-100/1-rust/composed.csv"
        path.write_text("DXGI/D3D HRESULT 0x80070005\n", encoding="utf8")
        audit = self.audit()
        self.assertFalse(audit["complete"])
        self.assertEqual(audit["dxgi_errors"], [dict(group="control", pair=1, layout_percent=100,
                                                  hresult=["0x80070005"])])

    def test_partial_report_does_not_become_pass(self):
        self.build_evidence()
        (self.measurement / "candidate/summary.json").unlink()
        audit = self.audit()
        self.assertFalse(audit["complete"])
        self.assertEqual(audit["groups"]["control"]["measured_rounds"], 6)

    def test_outer_subject_tag_required_and_inner_receipt_exact(self):
        self.build_evidence()
        path = self.measurement / "candidate/summary.json"
        data = m.load(path)
        data["runs"][0]["values"]["subject"] = "lume"
        self.write(path, data)
        self.assertIn("result_summary_mismatch", self.audit()["errors"])

    def test_reported_pass_without_idle_samples_remains_unmeasured(self):
        self.build_evidence()
        folder = self.measurement / "candidate/1-100/1-rust"
        path = folder / "composed.csv"
        rows = path.read_text(encoding="utf8").splitlines()
        path.write_text("\n".join(line for line in rows if line.startswith("READY") or
                        int(line.split(",")[0]) < 41700) + "\n", encoding="utf8")
        audit = self.audit()
        self.assertFalse(audit["complete"], audit)
        self.assertEqual(audit["groups"]["candidate"]["driver_reported_passed_rounds"], 6)
        self.assertEqual(audit["groups"]["candidate"]["measured_rounds"], 5)
        row = audit["groups"]["candidate"]["rounds"][0]
        self.assertFalse(row["measured"])
        self.assertFalse(row["passed"])
        self.assertEqual(row["reason"], "incomplete_replay_idle_not_covered")
        self.assertEqual(row["partial_diagnostic"]["idle_phase_samples"], 0)

    def test_last_sample_exactly_at_idle_meets_frozen_coverage_contract(self):
        self.build_evidence()
        path = self.measurement / "candidate/1-100/1-rust/composed.csv"
        lines = path.read_text(encoding="utf8").splitlines()
        path.write_text("\n".join(line for line in lines if line.startswith("READY") or
                        int(line.split(",")[0]) <= 41700) + "\n", encoding="utf8")
        self.assertTrue(self.audit()["complete"])

    def test_failed_driver_keeps_all_raw_but_zero_changes_cannot_make_cadence(self):
        self.build_evidence()
        group_path = self.measurement / "control/summary.json"
        group = m.load(group_path)
        row = group["runs"][3]
        row.update(exit=1, measured=False, passed=False)
        row.pop("values")
        row.pop("checks")
        group["passed"] = False
        self.write(group_path, group)
        compare_path = self.measurement / "comparison.json"
        compare = m.load(compare_path)
        compare["runs"]["control"].update(passed=False, exit_code=1)
        self.write(compare_path, compare)
        folder = self.measurement / "control/2-100/1-rust"
        (folder / "result.json").unlink()
        (folder / "composed.csv").write_text("READY 6000\n" +
            "".join(f"{t},1,0\n" for t in range(0, 43000, 100)), encoding="utf8")
        audit = self.audit()
        self.assertFalse(audit["complete"])
        row = audit["groups"]["control"]["rounds"][3]
        self.assertFalse(row["measured"])
        self.assertEqual(len(row["raw"]), 3)
        diagnostic = row["partial_diagnostic"]
        self.assertIsNone(diagnostic["metrics"])
        self.assertEqual(diagnostic["active_changed_samples"], 0)
        self.assertEqual(diagnostic["metrics_error"]["message"],
                         "not enough independently observed moving images (0 intervals)")


class Guardian(unittest.TestCase):
    def run_guard(self, *, marker=None, alive=True, desktop="Owned", timeout=10,
                  poll_error=False, stop_error=False):
        with tempfile.TemporaryDirectory(prefix="isolated-guardian-tests-") as folder:
            root = Path(folder)
            for item in ((marker,) if isinstance(marker, str) else marker or ()):
                (root / item).touch()
            if desktop != "Owned" or poll_error:
                (root / "armed").touch()
            config = root / "config.json"
            m.save_new(config, dict(output=str(root), scratch=str(root), snapshot={"desktop": "Default"},
                      desktop="Owned", job="ThisTestOnly", supervisor_pid=42))
            calls = []

            class Api:
                ACCESS = 0
                def OpenDesktopW(self, *_): return 1
                def OpenJobObjectW(self, *_): return 2
                def OpenProcess(self, *_): return 3
                def check(self, value, _): return value
                def WaitForSingleObject(self, *_): return 258 if alive else 0
                def input_name(self):
                    if poll_error:
                        raise OSError("synthetic polling error")
                    return desktop
                def stop(self, job):
                    calls.append("stop_job")
                    if stop_error:
                        raise OSError("synthetic stop error")
                    return {"ok": True}
                def restore(self, *_):
                    calls.append("restore")
                    return {"ok": True}
                def CloseHandle(self, *_): pass
                def CloseDesktop(self, *_): pass

            with patch.object(m, "Native", return_value=Api()):
                exit_code = m.guardian(config, timeout)
            return exit_code, m.load(root / "guardian-result.json"), calls

    def test_normal_finish_does_not_switch_again(self):
        code, result, calls = self.run_guard(marker="finished")
        self.assertEqual(code, 0)
        self.assertEqual(result["reason"], "supervisor_finished")
        self.assertEqual(calls, [])

    def test_supervisor_death_timeout_and_escape_stop_job_then_restore(self):
        for kwargs, reason in (({"alive": False}, "supervisor_exited"),
                               ({"timeout": 0}, "guardian_timeout"),
                               ({"desktop": "Default"}, "input_desktop_escaped"),
                               ({"marker": "rescue"}, "supervisor_requested_rescue")):
            with self.subTest(reason=reason):
                code, result, calls = self.run_guard(**kwargs)
                self.assertEqual(code, 0)
                self.assertEqual(result["reason"], reason)
                self.assertEqual(calls, ["stop_job", "restore"])

    def test_input_poll_failure_still_restores(self):
        code, result, calls = self.run_guard(poll_error=True)
        self.assertEqual(code, 2)
        self.assertEqual(result["error"], "OSError")
        self.assertEqual(calls, ["stop_job", "restore"])

    def test_guardian_restore_attempt_survives_stop_exception(self):
        code, result, calls = self.run_guard(alive=False, stop_error=True)
        self.assertEqual(code, 2)
        self.assertEqual(result["error"], "OSError")
        self.assertIn("restore", calls)

    def test_rescue_has_priority_over_finished(self):
        code, result, calls = self.run_guard(marker=("finished", "rescue"))
        self.assertEqual(code, 0)
        self.assertEqual(result["reason"], "supervisor_requested_rescue")
        self.assertEqual(calls, ["stop_job", "restore"])


@unittest.skipUnless(os.name == "nt", "Windows ABI only")
class NativeAbi(unittest.TestCase):
    def test_struct_layout_and_export_signatures_without_calls(self):
        native = m.Native()  # Bind DLL exports; deliberately make no USER32 call.
        if ctypes.sizeof(ctypes.c_void_p) == 8:
            self.assertEqual(ctypes.sizeof(m.Startup), 104)
            self.assertEqual(ctypes.sizeof(m.Process), 24)
            self.assertEqual(ctypes.sizeof(m.ExtendedLimits), 144)
            self.assertEqual(ctypes.sizeof(m.JobAccounting), 48)
        self.assertEqual(len(native.CreateProcessW.argtypes), 10)
        self.assertEqual(len(native.AssignProcessToJobObject.argtypes), 2)
        self.assertIs(native.CreateDesktopW.restype, m.w.HANDLE)


if __name__ == "__main__":
    unittest.main()
