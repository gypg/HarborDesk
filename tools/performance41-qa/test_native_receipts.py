"""Evidence-validation contracts; these fixtures are never device qualification."""
import copy
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location("performance41_native", Path(__file__).with_name("run_native_checks.py"))
qa = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qa)


def fixture():
    samples = [{"event": "device-sample", "source": "real-win32", "index": n,
                "monotonic_ms": (n + 1) * 1000, "shared_source_reads": n + 1,
                "cpu_status": {"state": "available"}, "cpu_percent": 20.0,
                "gpu_status": {"state": "error", "api": "PdhAddEnglishCounterW", "code": 5},
                "gpu_percent": None, "network_status": {"state": "unavailable"},
                "download_bytes_per_sec": None, "upload_bytes_per_sec": None} for n in range(2)]
    return [*samples,
            {"event": "all-consumers-paused", "reads_unchanged": True, "backend_resources": 0},
            {"event": "resumed-baseline"},
            {"event": "observation-complete", "samples": 2, "gpu_available_samples": 0,
             "network_available_samples": 0, "backend_resources": 0, "active_consumers": 0}]


class ReceiptContracts(unittest.TestCase):
    def test_unavailable_device_stays_pending_with_actual_error(self):
        result = qa.validate_observation(fixture(), 2)
        self.assertEqual(result["gpu_device_qualification"], "pending-unavailable-or-backend-error")
        self.assertEqual(result["network_available_samples"], 0)
        self.assertEqual(result["gpu_statuses"][0]["code"], 5)

    def test_unavailable_with_fabricated_zero_is_rejected(self):
        events = fixture()
        events[0]["gpu_percent"] = 0.0
        with self.assertRaisesRegex(RuntimeError, "device measurement"):
            qa.validate_observation(events, 2)

    def test_measured_zero_is_available_when_status_and_totals_match(self):
        events = fixture()
        for event in events[:2]:
            event.update(gpu_status={"state": "available"}, gpu_percent=0.0,
                         network_status={"state": "available"}, download_bytes_per_sec=0.0,
                         upload_bytes_per_sec=0.0)
        events[-1].update(gpu_available_samples=2, network_available_samples=2)
        result = qa.validate_observation(events, 2)
        self.assertEqual(result["gpu_device_qualification"], "observed")
        self.assertEqual(result["network_available_samples"], 2)

    def test_duplicate_read_count_missing_cleanup_and_bad_totals_fail(self):
        for change in (lambda e: e[1].update(shared_source_reads=3),
                       lambda e: e[-1].update(backend_resources=1),
                       lambda e: e[-1].update(gpu_available_samples=1),
                       lambda e: e[1].update(monotonic_ms=1000)):
            events = copy.deepcopy(fixture())
            change(events)
            with self.assertRaises(RuntimeError):
                qa.validate_observation(events, 2)

    def test_error_without_api_or_code_and_unmarked_source_fail(self):
        for change in (lambda e: e[0].update(gpu_status={"state": "error"}),
                       lambda e: e[0].update(source="fixture")):
            events = fixture()
            change(events)
            with self.assertRaises(RuntimeError):
                qa.validate_observation(events, 2)


if __name__ == "__main__":
    unittest.main()
