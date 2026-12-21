"""The .27 runner consumes the .26-compatible update harness; the reverse dependency is unnecessary."""
import json
import unittest
from unittest.mock import patch

import qualify_capture as capture
import update_panel_smoke as smoke
from test_update_panel_smoke import UpdatePairFixture


class CaptureUpdateIntegration(UpdatePairFixture, unittest.TestCase):
    def test_new_report_is_consumed_by_capture_pair_report_protocol(self):
        self.select(26)
        proof=smoke.run(self.exe,self.old,previous_preview=26)
        out=self.root/'synthetic-report';out.mkdir()
        report=out/'update_panel.json';report.write_text(json.dumps(proof),encoding='utf8')
        self.assertEqual((proof['candidate_version'],proof['previous_version']),capture.PAIR_REPORTS['update_panel'][2:4])
        capture._check_contract('update_panel',smoke)
        result=dict(passed=True,exe_sha256=self.sha,previous_sha256=self.oldsha,cases={
            'update_panel':dict(passed=True,exit_code=0,normal_exit=True,timed_out=False,stopped=True)})
        with patch.object(capture,'REQUIRED',{'update_panel'}), \
                patch.object(capture,'PAIR_REPORTS',{'update_panel':capture.PAIR_REPORTS['update_panel']}):
            capture._validate_result(result,out,self.sha,self.oldsha)
            for fields in ({'candidate_version':'HarborDesk Dock 0.6.0-preview.27'},
                           {'previous_version':'0.6.0-preview.25'},{'exe_sha256':self.oldsha},{'passed':1}):
                with self.subTest(fields=fields):
                    report.write_text(json.dumps(proof|fields),encoding='utf8')
                    with self.assertRaises(ValueError):capture._validate_result(result,out,self.sha,self.oldsha)


if __name__ == '__main__':
    unittest.main()
