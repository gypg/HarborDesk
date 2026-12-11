import copy
import json
import unittest
from pathlib import Path

from field_observations import FIELDS, OBSERVED, PENDING, review, template


class FieldSheets(unittest.TestCase):
    def setUp(self):
        self.proof = {'version': 'HarborDesk Dock 0.6.0-preview.20', 'binary_sha256': '1' * 64}
        self.sheet = template(self.proof)
        self.sheet['target'].update(actual_exe_sha256='1' * 64, windows_client='Windows 10',
                                    architecture='x64', build=19045, observed_on='2026-12-11')

    def row(self, name, **values):
        entry = self.sheet['checks'][name]
        entry['status'] = OBSERVED
        vals = entry['values']
        vals.update({k: True for k, typ in FIELDS[name].items() if typ is bool})
        vals.update(values)
        return review(self.proof, self.sheet)['by_check'][name]

    def test_blank_sheet_for_each_published_candidate_requires_no_developer_tools_on_target(self):
        docs = Path(__file__).resolve().parents[1] / 'docs'
        for v in (19, 20):
            proof = json.loads((docs / f'validation/preview-{v}.json').read_bytes())
            blank = json.loads((docs / f'field-sheet-{v}.json').read_bytes())
            self.assertEqual(blank, template(proof))
            self.assertEqual(list(review(proof, blank)['by_check'].values()), [PENDING] * 6)

    def test_candidate_host_and_physical_origin_cannot_be_omitted(self):
        self.row('third_party_tray')
        for key, wrong in [('actual_exe_sha256', '2'*64), ('build', None), ('observed_on', '2026-02-30')]:
            bad = copy.deepcopy(self.sheet)
            bad['target'][key] = wrong
            with self.subTest(key=key), self.assertRaises(ValueError):
                review(self.proof, bad)
        self.sheet['checks']['third_party_tray']['status'] = 'replayed'
        with self.assertRaises(ValueError):
            review(self.proof, self.sheet)
        with self.assertRaises(ValueError):
            review(self.proof, {'status': 'LOCAL_OFFLINE_PASS'})

    def test_radio_success_empty_failure_and_missing_hardware_are_distinct(self):
        self.assertEqual(self.row('wifi', dock_count=0, settings_count=0), 'observed_pass_for_review')
        self.assertEqual(self.row('wifi', dock_count=1, settings_count=0), 'observed_failure')
        self.assertEqual(self.row('wifi', refresh_succeeded=False, dock_count=None, settings_count=0), 'observed_failure')
        self.assertEqual(self.row('classic_bluetooth', physical_adapter=False, dock_count=0, settings_count=0), 'required_conditions_missing')
        with self.assertRaises(ValueError):
            self.row('wifi', refresh_succeeded=False, dock_count=0, settings_count=0)

    def test_display_sleep_and_clean_win11_have_independent_device_conditions(self):
        self.assertEqual(self.row('clean_win11'), 'required_conditions_missing')
        self.sheet['target'].update(windows_client='Windows 11', build=26100)
        self.assertEqual(self.row('clean_win11'), 'observed_pass_for_review')
        dims = dict(first_scale_percent=100, second_scale_percent=150, first_hz=60, second_hz=144)
        self.assertEqual(self.row('mixed_dpi_high_refresh', **dims), 'observed_pass_for_review')
        dims['second_hz'] = 59.94
        self.assertEqual(self.row('mixed_dpi_high_refresh', **dims), 'required_conditions_missing')
        times = dict(countdown_alerts=1, repeated_alerts_after_restart=0)
        self.assertEqual(self.row('real_sleep', machine_slept_and_woke=False, **times), 'required_conditions_missing')
        self.assertEqual(self.row('real_sleep', **times), 'observed_pass_for_review')
        self.assertEqual(self.row('third_party_tray', escape_restored_focus=False), 'observed_failure')

    def test_unknown_measurements_and_mismatched_versions_are_rejected(self):
        self.sheet['checks']['wifi']['values']['network_name'] = 'unwanted'
        with self.assertRaises(ValueError):
            review(self.proof, self.sheet)
        other = template(dict(self.proof, version='HarborDesk Dock 0.6.0-preview.19'))
        with self.assertRaises(ValueError):
            review(self.proof, other)


if __name__ == '__main__':
    unittest.main()
