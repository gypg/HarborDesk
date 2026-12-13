"""Contracts for the three G1 repairs and original problem qualification gates."""
from pathlib import Path
import importlib.util
import unittest

SOURCE = Path(__file__).resolve().parents[2]


def text(name):
    return (SOURCE / name).read_text("utf8")


class Group1Contracts(unittest.TestCase):
    def test_clock_native_operands_and_durability_are_explicit(self):
        value = text("crates/clock-widget/src/persistence.rs")
        self.assertIn("let from = fs::canonicalize(from)", value)
        self.assertIn("let parent = fs::canonicalize(to.parent()", value)
        self.assertIn("MOVEFILE_WRITE_THROUGH", value)
        self.assertIn("MOVEFILE_REPLACE_EXISTING", value)
        self.assertIn("read_bytes(&target)? != self.snapshot", value)
        self.assertIn("ordinary_long_native_replace_preserves_create_overwrite_and_neighbor", text("crates/clock-widget/src/persistence/tests.rs"))

    def test_layout_keeps_cas_lock_and_new_long_path_conflict_regression(self):
        value = text("crates/widget-layout/src/store.rs")
        self.assertIn("let native_temp = fs::canonicalize(&temp)?;", value)
        self.assertIn("MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH", value)
        self.assertIn("!= expected", value)
        self.assertIn("Duration::from_millis(250)", value)
        tests = text("crates/widget-layout/src/store/tests.rs")
        self.assertIn("ordinary_long_layout_paths_preserve_create_overwrite_conflict_and_neighbor", tests)
        self.assertIn("assert!(stale.save(prefs(false, 200)).is_err())", tests)

    def test_preferences_retains_transaction_snapshot_lock_and_long_path_regression(self):
        value = text("crates/app-preferences/src/store.rs")
        self.assertIn("let native_temp = fs::canonicalize(temp)", value)
        self.assertIn("w(&native_path).as_ptr()", value)
        self.assertIn("snapshot(&self.path)? != self.expected", value)
        self.assertIn("Duration::from_millis(300)", value)
        self.assertIn("MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH", value)
        self.assertIn("ordinary_long_preferences_commit_preserves_create_overwrite_cas_and_neighbor", text("crates/app-preferences/src/tests.rs"))

    def test_music_library_uses_native_canonicalization_and_long_path_regression(self):
        value = text("crates/music-library/src/lib.rs")
        self.assertIn("let source = fs::canonicalize(source)", value)
        self.assertIn("MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8)", value)
        self.assertIn("native_atomic_replace_preserves_new_existing_and_neighbor_long_paths", value)

    def test_both_ui_harnesses_change_only_owned_copy_permissions(self):
        for name in ("ui50_qa.py", "ui50_product_qa.py"):
            value = text("tools/music50-qa/" + name)
            self.assertIn("assets=suite.folder/'owned-visual-assets'", value)
            self.assertIn("host=assets/'host50.js';host.chmod(0o600)", value)
            self.assertIn("self.p.wait(26)==0", value)
            self.assertIn("def wait(self,pred,limit=22)", value)
            self.assertIn("queue-reopen-no-network", value)
        self.assertIn("'--music-online'", text("tools/music50-qa/ui50_product_qa.py"))

    def test_browser_waits_for_actual_cdp_ack_before_websocket_close(self):
        value = text("crates/music-visuals/src/process.rs")
        send = value.index("good = WinHttpWebSocketSend(")
        receive = value.index("WinHttpWebSocketReceive(ws", send)
        closed = value.index("WinHttpCloseHandle(ws);", receive)
        self.assertLess(send, receive)
        self.assertLess(receive, closed)
        self.assertIn('value["id"] == 1 && value["result"].is_object()', value)
        self.assertIn("WinHttpSetTimeouts(session, 500, 500, 500, 500)", value)
        self.assertIn("start.elapsed() < budget", value)
        self.assertIn('"browser_close_ack":browser_close_ack', value)

    def test_original_202_109_96_boundaries_and_timeouts_remain(self):
        value = text("tools/group1-path-qa/boundary.py")
        self.assertIn('"deep_plain", 202, False', value)
        self.assertIn('"deep_extended", 202, True', value)
        self.assertIn('"settings109", 109', value)
        self.assertIn('"settings96", 96', value)
        self.assertIn("WaitForSingleObject(process.process, 10000)", value)
        process = text("tools/group1-path-qa/settings_boundary_process-2.ps1")
        self.assertIn("$info.Arguments='--settings-check'", process)
        self.assertIn("$p.WaitForExit(180000)", process)
        self.assertIn("PSModuleAnalysisCachePath", value)

    def test_current_cumulative_audit_keeps_original_strict_gates_and_external_cache(self):
        value = text("tools/preview50/cumulative.py")
        self.assertIn('audit["top_level_summary"]["passed"] == expected["passed"]', value)
        self.assertIn('audit["top_level_summary"]["failed"] == 0', value)
        self.assertIn('audit["top_level_completed_targets"] >= config["minimum_targets"]', value)
        self.assertIn('extra["PSModuleAnalysisCachePath"] = str(output / "ModuleAnalysisCache.bin")', value)


if __name__ == "__main__":
    unittest.main(verbosity=2)
