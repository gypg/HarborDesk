import contextlib
import io
import os
from pathlib import Path
import sys
import tempfile
import unittest
import run_qa

class RunnerTests(unittest.TestCase):
    def run_owned(self, name, code, timeout=10):
        with contextlib.redirect_stdout(io.StringIO()):
            passed=run_qa.run([sys.executable,"-B","-c",code],"runner-test-"+name,os.environ.copy(),timeout)
        import json
        record=json.loads((run_qa.QA/("runner-test-"+name+".json")).read_text(encoding="utf-8"))
        return passed,record

    @unittest.skipUnless(os.name=="nt","Windows Job required")
    def test_actual_natural_job_zero(self):
        passed,r=self.run_owned("natural","import time; time.sleep(.1); print('owned process')")
        self.assertTrue(passed);self.assertTrue(r["natural_exit"]);self.assertEqual(r["job_active_before_close"],0);self.assertTrue(r["job_closed"]);self.assertFalse(r["forced_cleanup"])

    @unittest.skipUnless(os.name=="nt","Windows Job required")
    def test_natural_nonzero_is_failure(self):
        passed,r=self.run_owned("nonzero","import time; time.sleep(.1); raise SystemExit(7)")
        self.assertFalse(passed);self.assertTrue(r["natural_exit"]);self.assertEqual(r["exit_code"],7)

    @unittest.skipUnless(os.name=="nt","Windows Job required")
    def test_actual_timeout_forced_cleanup_is_failure(self):
        passed,r=self.run_owned("timeout","import time; time.sleep(15)",.15)
        self.assertFalse(passed);self.assertTrue(r["forced_cleanup"]);self.assertFalse(r["natural_exit"]);self.assertTrue(r["job_closed"])

    @unittest.skipUnless(os.name=="nt","Windows Job required")
    def test_descendant_cannot_be_killed_then_reported_natural(self):
        passed,r=self.run_owned("descendant","import subprocess,sys,time; subprocess.Popen([sys.executable,'-B','-c','import time; time.sleep(15)']); time.sleep(.1)")
        self.assertFalse(passed);self.assertEqual(r["exit_code"],0);self.assertGreater(r["job_active_before_close"],0);self.assertTrue(r["forced_cleanup"]);self.assertFalse(r["natural_exit"])

    def test_totals_aggregate_actual_binaries(self):
        text="test result: ok. 7 passed; 0 failed; 0 ignored; measured\ntest result: ok. 3 passed; 0 failed; 1 ignored; measured"
        self.assertEqual(run_qa.test_totals(text),dict(passed=10,failed=0,ignored=1,test_binaries=2))

    def test_empty_or_failure_output_does_not_invent_passes(self):
        for text in ("","error: compilation failed","test result: FAILED. 1 passed; 1 failed; 0 ignored;"):
            self.assertEqual(run_qa.test_totals(text)["passed"],0)

    def test_source_identity_includes_preferences_and_root(self):
        with tempfile.TemporaryDirectory(prefix="runner-hash-",dir=run_qa.QA) as temp:
            root=Path(temp)
            (root/"Cargo.toml").write_text("workspace",encoding="utf-8");(root/"Cargo.lock").write_text("lock",encoding="utf-8")
            path=root/"crates/app-preferences/src/lib.rs";path.parent.mkdir(parents=True);path.write_text("baseline",encoding="utf-8")
            hashes=run_qa.source_hashes(root);self.assertEqual(len(hashes),3)
            path.write_text("changed",encoding="utf-8");self.assertNotEqual(hashes,run_qa.source_hashes(root))

if __name__=="__main__":unittest.main(verbosity=2)
