"""Independent checks for .25 evidence classification and publication redaction."""

import json
import unittest

import edge_history_guidance25_smoke as smoke


class GuidanceEvidenceTests(unittest.TestCase):
    def setUp(self):
        self.docs = [{"title": "Synthetic A", "url": "file:///owned-A.html", "filename": "owned-A.html"},
                     {"title": "Synthetic B", "url": "file:///owned-B.html", "filename": "owned-B.html"}]

    def row(self, index, parent, name, kind=50020, offscreen=False):
        return {"index": index, "parent": parent, "name": name, "type": kind, "offscreen": offscreen}

    def test_native_history_flyout_with_owned_entries_passes_without_url(self):
        tree = {"rows": [self.row(0, -1, "Microsoft Edge", 50032), self.row(1, 0, "历史记录", 50033),
                         self.row(2, 1, "Synthetic A owned-A.html", 50024),
                         self.row(3, 1, "Synthetic B owned-B.html", 50024)]}
        result = smoke.history_evidence(tree, self.docs)
        self.assertTrue(result["surface_observed"])
        self.assertTrue(result["owned_entries_observed"])
        self.assertTrue(all(row["same_history_entry_matched"] for row in result["best_surface"]["entries"]))

    def test_title_and_path_in_unrelated_nodes_do_not_count_as_one_entry(self):
        tree = {"rows": [self.row(0, -1, "Microsoft Edge", 50032), self.row(1, 0, "History", 50033),
                         self.row(2, 1, "Synthetic A"), self.row(3, 1, "owned-A.html"),
                         self.row(4, 1, "Synthetic B owned-B.html", 50024)]}
        self.assertFalse(smoke.history_evidence(tree, self.docs)["owned_entries_observed"])

    def test_empty_document_set_cannot_pass(self):
        tree = {"rows": [self.row(0, -1, "History", 50033)]}
        self.assertFalse(smoke.history_evidence(tree, [])["owned_entries_observed"])

    def test_tab_titles_and_toolbar_history_button_do_not_count(self):
        tree = {"rows": [self.row(0, -1, "Microsoft Edge", 50032), self.row(1, 0, "历史记录", 50000),
                         self.row(2, 0, "Synthetic A", 50019), self.row(3, 0, "Synthetic B", 50019)]}
        self.assertFalse(smoke.history_evidence(tree, self.docs)["surface_observed"])

    def test_owned_entries_outside_history_container_do_not_count(self):
        tree = {"rows": [self.row(0, -1, "Microsoft Edge", 50032), self.row(1, 0, "History", 50033),
                         self.row(2, 0, "Synthetic A"), self.row(3, 0, "Synthetic B")]}
        result = smoke.history_evidence(tree, self.docs)
        self.assertTrue(result["surface_observed"])
        self.assertFalse(result["owned_entries_observed"])

    def test_invisible_surface_and_incomplete_entries_do_not_pass(self):
        rows = [self.row(0, -1, "Microsoft Edge", 50032), self.row(1, 0, "History", 50033),
                self.row(2, 1, "Synthetic A"), self.row(3, 1, "Synthetic B", offscreen=True)]
        self.assertFalse(smoke.history_evidence({"rows": rows}, self.docs)["owned_entries_observed"])
        rows[1]["offscreen"] = True
        self.assertFalse(smoke.history_evidence({"rows": rows}, self.docs)["surface_observed"])

    def test_publication_never_copies_paths_urls_pids_ui_or_exceptions(self):
        private = {"status": "partial", "candidate": {"path": r"C:\Private\User\Dock.exe", "sha256": "a" * 64},
                   "script_sha256": "b" * 64, "error": r"raw C:\Private\User\secret",
                   "edge": {"file_version": "158.0.4370.61", "path": "private-edge", "sha256": "c" * 64},
                   "isolation": {"profile": "private-profile", "pid": 99999, "no_global_input": True},
                   "layers": {"dock_actual_command": {"status": "passed", "bridge": {"pid": 99999}},
                              "native_ctrl_h": {"status": "partial", "reason_code": "history_surface_not_observed",
                                                "error": "secret URL file:///private", "raw": "private-label"},
                              "native_restore": {"status": "passed", "url_matched": True}}}
        result = smoke.publication_report(private)
        text = json.dumps(result)
        for forbidden in ("Private", "secret", "99999", "file:///", "private-label", "private-profile", "private-edge"):
            self.assertNotIn(forbidden, text)
        self.assertEqual(result["native_ctrl_h"]["failure_reason"], "history_surface_not_observed")
        self.assertEqual(result["evidence_levels"]["history"], "partial_or_not_observed")
        self.assertFalse(result["native_ctrl_h"]["webdriver_navigation_counted"])

    def test_unsafe_version_hash_or_reason_is_omitted(self):
        result = smoke.publication_report({"status": "failed", "candidate": {"sha256": "path/not/hash"},
            "edge": {"file_version": r"C:\Private\Edge"},
            "layers": {"native_ctrl_h": {"reason_code": "arbitrary private exception"}}})
        self.assertIsNone(result["sha256"]["candidate"])
        self.assertIsNone(result["versions"]["edge"])
        self.assertIsNone(result["native_ctrl_h"]["failure_reason"])


if __name__ == "__main__":
    unittest.main()
