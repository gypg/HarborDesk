"""Qualification registration contracts; no Station or clipboard API is called."""
import json
import os
from pathlib import Path
import tempfile
import unittest

import prepare_manifest as manifest

TEST_ROOT = Path(os.environ["HARBOR_BATCH_TEST_ROOT"]).resolve(strict=True)


class QualificationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="manifest-", dir=TEST_ROOT)
        self.root = Path(self.temp.name).resolve(strict=True)
        if not self.root.is_relative_to(TEST_ROOT) or self.root == TEST_ROOT:
            raise ValueError("Manifest fixture escaped its registered QA directory")
        self.addCleanup(self.temp.cleanup)
        self.capabilities = self.root / "capabilities.json"
        self.attempt = self.root / "attempt.log"
        self.diagnostic = dict(diagnostic_completed=True, can_create_owned_noninteractive_station=False,
                               existing_station_or_job_modified=False, clipboard_apis_called=0,
                               station_attempts=[dict(created=False, create_error=5)] * 3)
        self.save()
        self.attempt.write_text("CreateWindowStationW failed: 5\nCLIPBOARD_RUNNER_EXIT=1\n", encoding="utf8")

    def save(self):
        self.capabilities.write_text(json.dumps(self.diagnostic), encoding="utf8")

    def test_observed_error_is_bound_as_pending_not_passed(self):
        gap = manifest.station_gap(self.capabilities, self.attempt)
        self.assertEqual(gap["id"], "clipboard-native")
        self.assertEqual(gap["status"], "pending_execution_conditions")
        self.assertEqual(gap["evidence"][0]["sha256"], manifest.BATCH.sha(self.capabilities))
        self.assertEqual(gap["evidence"][1]["sha256"], manifest.BATCH.sha(self.attempt))

    def test_successful_station_is_not_registered_as_gap(self):
        self.diagnostic["can_create_owned_noninteractive_station"] = True
        self.save()
        with self.assertRaisesRegex(ValueError, "capability gap"):
            manifest.station_gap(self.capabilities, self.attempt)

    def test_mixed_unexplained_creation_errors_rejected(self):
        self.diagnostic["station_attempts"][-1] = dict(created=False, create_error=8)
        self.save()
        with self.assertRaisesRegex(ValueError, "creation error 5"):
            manifest.station_gap(self.capabilities, self.attempt)

    def test_original_failed_runner_log_required(self):
        self.attempt.write_text("No observed clipboard attempt", encoding="utf8")
        with self.assertRaisesRegex(ValueError, "failed clipboard runner"):
            manifest.station_gap(self.capabilities, self.attempt)


if __name__ == "__main__":
    unittest.main(verbosity=2)
