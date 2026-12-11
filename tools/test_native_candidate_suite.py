"""Exercise batch evidence retention with short-lived local child scripts."""

from __future__ import annotations

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import native_candidate_suite as suite


WORKER_SOURCE = r'''import hashlib, json, pathlib, sys, time
exe = pathlib.Path(sys.argv[1])
mode = sys.argv[2]
out = pathlib.Path(sys.argv[3])
markers = pathlib.Path(sys.argv[4])
markers.mkdir(parents=True, exist_ok=True)
now = time.time()
(markers / (mode + ".start")).write_text(str(now), encoding="utf-8")
digest = hashlib.sha256(exe.read_bytes()).hexdigest()

if mode == "resource":
    names = sys.argv[5].split(",")
    missing = [name for name in names if not (out / (name + ".json")).is_file() or not (out / (name + ".err")).is_file()]
    if missing:
        print("missing prior artifacts: " + ",".join(missing), file=sys.stderr)
        raise SystemExit(9)
    (markers / "resource-after-all").write_text(str(time.time()), encoding="utf-8")
    print(json.dumps({"exe_sha256": digest, "resource_ran_after_all": True}))
    raise SystemExit(0)

if mode == "timeout":
    time.sleep(30)
else:
    # Each normal worker waits for every peer to start.  The overlap assertion
    # therefore tests actual parallel execution rather than startup timing.
    peers = sys.argv[5].split(",") if len(sys.argv) > 5 else []
    deadline = time.monotonic() + 12
    while peers and not all((markers / (peer + ".start")).is_file() for peer in peers):
        if time.monotonic() >= deadline:
            print("parallel start barrier timed out", file=sys.stderr)
            raise SystemExit(8)
        time.sleep(0.01)

if mode == "bad-json":
    print("{ this is not JSON")
elif mode == "wrong-hash":
    print(json.dumps({"exe_sha256": "0" * 64}))
elif mode == "nonzero":
    print(json.dumps({"exe_sha256": digest}))
    print("captured child diagnostic", file=sys.stderr)
    exit_code = 13
elif mode != "timeout":
    print(json.dumps({"exe_sha256": digest, "case": mode}))
if mode != "timeout":
    (markers / (mode + ".done")).write_text(str(time.time()), encoding="utf-8")
if mode == "nonzero":
    raise SystemExit(exit_code)
'''


class NativeCandidateSuiteRegression(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory(prefix="native-candidate-suite-test-")
        self.root = Path(self.temp.name)
        self.exe = self.root / "fixture.exe"
        self.previous = self.root / "previous.exe"
        self.exe.write_bytes(b"fixture-candidate-binary")
        self.previous.write_bytes(b"fixture-previous-binary")
        self.worker = self.root / "case_worker.py"
        self.worker.write_text(WORKER_SOURCE, encoding="utf-8")
        self.markers = self.root / "markers"
        self.out = self.root / "evidence"

    def tearDown(self) -> None:
        self.temp.cleanup()

    def run_suite(self, cases: dict, *, timeout: float = 3.0) -> dict:
        return suite.run_cases(
            self.exe,
            self.previous,
            self.out,
            cases,
            timeout_seconds=timeout,
            max_workers=5,
        )

    def case(self, mode: str, *extra: str) -> tuple[str, ...]:
        return (str(self.worker), mode, str(self.out), str(self.markers), *extra)

    def test_mixed_parallel_failures_and_serial_resources_keep_all_evidence(self) -> None:
        parallel_names = ["slow_timeout", "bad_json", "wrong_hash", "nonzero_exit", "success"]
        barrier = "bad-json,wrong-hash,nonzero,success"
        cases = {
            "slow_timeout": self.case("timeout"),
            "bad_json": self.case("bad-json", barrier),
            "wrong_hash": self.case("wrong-hash", barrier),
            "nonzero_exit": self.case("nonzero", barrier),
            "success": self.case("success", barrier),
            "resources": self.case("resource", ",".join(parallel_names)),
        }
        # Five seconds covers concurrent Windows interpreter startup; the
        # timeout child's 30-second sleep still deterministically expires.
        proof = self.run_suite(cases, timeout=5.0)
        self.assertFalse(proof["passed"])
        self.assertEqual(set(proof["cases"]), set(cases))
        rows = proof["cases"]

        timeout = rows["slow_timeout"]
        self.assertFalse(timeout["passed"])
        self.assertTrue(timeout["timed_out"])
        self.assertTrue(timeout["stopped"])
        self.assertFalse(timeout["normal_exit"])
        self.assertIsNotNone(timeout["exit_code"])

        self.assertFalse(rows["bad_json"]["passed"])
        self.assertEqual(rows["bad_json"]["exit_code"], 0)
        self.assertIn("invalid JSON", rows["bad_json"]["report_error"])

        self.assertFalse(rows["wrong_hash"]["passed"])
        self.assertEqual(rows["wrong_hash"]["exit_code"], 0)
        self.assertIn("does not identify", rows["wrong_hash"]["report_error"])

        self.assertFalse(rows["nonzero_exit"]["passed"])
        self.assertEqual(rows["nonzero_exit"]["exit_code"], 13)
        self.assertTrue(rows["nonzero_exit"]["normal_exit"])
        self.assertIn("captured child diagnostic", rows["nonzero_exit"]["stderr_excerpt"])
        self.assertIn("captured child diagnostic", (self.out / "nonzero_exit.err").read_text(encoding="utf-8"))

        self.assertTrue(rows["success"]["passed"])
        self.assertEqual(rows["success"]["exit_code"], 0)
        self.assertTrue(rows["resources"]["passed"])
        self.assertTrue((self.markers / "resource-after-all").is_file())

        # The four non-timeout scripts actually overlapped; resources began only
        # after orchestration closed and retained all of their artifacts.
        starts = [float((self.markers / (mode + ".start")).read_text()) for mode in ("bad-json", "wrong-hash", "nonzero", "success")]
        finishes = [float((self.markers / (mode + ".done")).read_text()) for mode in ("bad-json", "wrong-hash", "nonzero", "success")]
        self.assertLess(max(starts), min(finishes))
        self.assertTrue(all((self.out / f"{name}.json").exists() and (self.out / f"{name}.err").exists() for name in parallel_names))
        self.assertTrue((self.out / "summary.json").is_file())
        saved = json.loads((self.out / "summary.json").read_text(encoding="utf-8"))
        self.assertEqual(saved, proof)
        self.assertEqual(saved["cases"]["slow_timeout"]["timed_out"], True)

    def test_future_exception_is_recorded_and_does_not_skip_resources(self) -> None:
        non_resource_names = ["raises_in_worker", "success"]
        cases = {
            "raises_in_worker": self.case("success"),
            "success": self.case("success"),
            "resources": self.case("resource", ",".join(non_resource_names)),
        }
        original = suite._run_case

        def injected(name, *args, **kwargs):
            if name == "raises_in_worker":
                raise RuntimeError("synthetic worker failure")
            return original(name, *args, **kwargs)

        with patch.object(suite, "_run_case", side_effect=injected):
            proof = self.run_suite(cases)

        self.assertFalse(proof["passed"])
        self.assertEqual(set(proof["cases"]), set(cases))
        row = proof["cases"]["raises_in_worker"]
        self.assertFalse(row["passed"])
        self.assertIsNone(row["exit_code"])
        self.assertFalse(row["normal_exit"])
        self.assertIn("synthetic worker failure", row["report_error"])
        self.assertIn("synthetic worker failure", (self.out / "raises_in_worker.err").read_text(encoding="utf-8"))
        self.assertTrue(proof["cases"]["success"]["passed"])
        self.assertTrue(proof["cases"]["resources"]["passed"])
        self.assertTrue((self.markers / "resource-after-all").is_file())
        self.assertTrue((self.out / "summary.json").is_file())


if __name__ == "__main__":
    unittest.main(verbosity=2)
