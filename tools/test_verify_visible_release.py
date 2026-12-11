import copy
import json
import tempfile
import unittest
from pathlib import Path

from edge_visible_series import HOT, assess
from p7_visible.metrics import metrics, return_metrics
from verify_visible_release import ORDER, planned, recompute


class ReleaseGate(unittest.TestCase):
    def test_no_short_or_reordered_series_even_if_aggregate_says_pass(self):
        sha = '1' * 64
        valid = dict(exe_sha256=sha, device=dict(displays=1, refresh_hz=60), planned_pairs=3,
                     complete=True, passed=True, runs=[dict(pair=i, layout_percent=p) for i, p in ORDER])
        planned(valid, sha)
        for changes in [dict(exe_sha256='2' * 64), dict(planned_pairs=1),
                        dict(runs=valid['runs'][:2]), dict(runs=list(reversed(valid['runs'])))]:
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                planned({**valid, **changes}, sha)

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.raw = self.folder / '1-rust'
        self.raw.mkdir()
        m = dict(frequency=6000, start=100, end=25000, turns=[18100], leave=25800, idle=26700)
        rows = [(t, 1, int(100 <= t < 25000 or 25800 <= t < 26000)) for t in range(0, 28000, 100)]
        self.values = {**metrics(rows, 6000, m['start'], m['end'], m['turns'], m['idle']),
                       **return_metrics(rows, 6000, m['leave'], m['idle']),
                       'hot_slots': HOT, 'foreground_preserved': True, 'dpi': 96, 'physical_dpi': 96}
        (self.raw / 'composed.csv').write_text('READY 6000\n' + ''.join(f'{t},{a},{v}\n' for t, a, v in rows))
        (self.raw / 'submit.csv').write_text('phase,hot\n' + ''.join(f'1,{x}\n' for x in HOT))
        (self.raw / 'marks.json').write_text(json.dumps(m))
        (self.raw / 'result.json').write_text(json.dumps(self.values))
        row = {'subject': 'rust', **self.values}
        (self.folder / 'summary.json').write_text(json.dumps(dict(mode='liquid', full=True, edge=True, runs=[row])))
        self.run_info = dict(exit=0, passed=True, measured=True, layout_percent=100, values=row,
                             checks=assess(self.values))

    def test_original_samples_reproduce_the_gate(self):
        self.assertEqual(recompute(self.folder, self.run_info, 96)['observed_changes_per_second'], 60)

    def test_auditing_an_observed_failure_never_turns_it_into_a_release_pass(self):
        values = dict(self.values, foreground_preserved=False)
        (self.raw/'result.json').write_text(json.dumps(values))
        raw = {'subject':'rust', **values}
        (self.folder/'summary.json').write_text(json.dumps(dict(mode='liquid', full=True, edge=True, runs=[raw])))
        attempt = dict(self.run_info, values=raw, passed=False, checks=assess(values))
        self.assertEqual(recompute(self.folder, attempt, 96, require_passing=False)['observed_changes_per_second'], 60)
        with self.assertRaises(ValueError): recompute(self.folder, attempt, 96)
        for changed in ({'passed':True}, {'measured':False}, {'exit':False}, {'checks':assess(self.values)}):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                recompute(self.folder, {**attempt, **changed}, 96, require_passing=False)

    def test_claimed_pass_without_an_actual_pixel_or_slot_fails(self):
        data = (self.raw / 'composed.csv').read_text().replace('26700,1,0', '26700,1,1')
        (self.raw / 'composed.csv').write_text(data)
        with self.assertRaisesRegex(ValueError, 'captured pixels'):
            recompute(self.folder, self.run_info, 96)

    def test_unmeasured_or_stale_run_is_not_data(self):
        for field, value in [('measured', False), ('exit', 5), ('layout_percent', 150)]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                recompute(self.folder, {**self.run_info, field: value}, 96)
        wrong = copy.deepcopy(self.run_info)
        wrong['values']['p95_ms'] = 0
        with self.assertRaisesRegex(ValueError, 'summary differs'):
            recompute(self.folder, wrong, 96)
