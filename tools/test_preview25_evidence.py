"""Offline positive/negative tests for the public .25 evidence join."""

from __future__ import annotations

import copy
import hashlib
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import preview25_evidence as evidence


EXE_SHA, OLD_SHA = 'a' * 64, 'b' * 64
PRIVATE = r'C:\Users\private-evidence-canary\实际解压 桌面'
RECORDER = PRIVATE + r'\fixtures\msedge.exe'
PROFILE = '--profile-directory=QA Edge Profile'


def fingerprint(raw, identity=123):
    return {'sha256': hashlib.sha256(raw).hexdigest(), 'size': len(raw),
            'mtime_ns': 1797009000000000000, 'file_identity': [456, identity]}


def observation(material, edge, *, protected=False):
    labels = ((101, 'transparent', '透明'), (102, 'frosted', '磨砂'), (103, 'liquid', '液态'))
    return {
        'material': material, 'edge': edge,
        'source': 'edge-context:appearance' if edge else 'menubar:材质',
        'material_menu': [{'id': ident, 'label': label, 'state': 8 if material == preset else 0}
                          for ident, preset, label in labels],
        'preference_menu': [{'id': 166, 'label': '将当前材质用于下次启动', 'state': int(protected)},
                            {'id': 167, 'label': '清除启动材质', 'state': int(protected)}],
    }


def appearance_fixture():
    material_order = ('transparent', 'frosted', 'liquid')
    reopen = lambda preset: [(preset, False), (preset, True), (preset, False)]
    transient = ([(p, False) for p in material_order] + [(p, True) for p in material_order])
    states = {
        'initial_and_transient_materials': [('liquid', False)]
            + [(p, False) for p in material_order] * 2 + [(p, True) for p in material_order] * 2 + [('liquid', False)],
        'normal_save_transparent': [('liquid', False), ('transparent', False)],
        'normal_save_frosted': [('transparent', False), ('frosted', False)],
        'normal_save_liquid': [('frosted', False), ('liquid', False)],
        **{f'restart_{preset}': reopen(preset) for preset in material_order},
        'edge_context_save': [('liquid', False), ('frosted', True), ('frosted', False)],
        'restart_edge_saved_material': reopen('frosted'),
        'profile_b_initial_default': reopen('liquid'),
        'profile_b_save_independent_material': [('liquid', False)],
        'profile_b_restart': reopen('transparent'),
        'actual_previous_rollback': [('frosted', False), ('transparent', False), ('transparent', True), ('transparent', True)],
        'previous_save_shared_preference': [('frosted', False), ('liquid', False), ('transparent', True), ('transparent', False)],
        'return_to_candidate': reopen('transparent'),
        'edge_clear_saved_preference': [('transparent', False), ('transparent', True)],
        'normal_clear_saved_preference': [('transparent', False), ('transparent', False)],
        'edge_clear_restart_default': reopen('liquid'),
        'normal_clear_restart_default': reopen('liquid'),
        **{f'{kind}_{stage}': [('liquid', False)] + transient
           for kind in ('corrupt', 'future') for stage in ('read_only_current_materials_work', 'rollback_previous')},
        **{f'{kind}_return_and_restart': reopen('liquid') for kind in ('corrupt', 'future')},
    }
    source, edge_source, options = 'menubar:材质', 'edge-context:appearance', 'menubar:选项'
    selections = {
        'initial_and_transient_materials': [(i, mode, False) for mode in (source, edge_source) for i in (101, 102, 103)],
        **{f'normal_save_{preset}': [(i, source, False), (166, options, False), (166, options, False)]
           for i, preset in ((101, 'transparent'), (102, 'frosted'), (103, 'liquid'))},
        'edge_context_save': [(102, edge_source, False), (166, edge_source, False)],
        'profile_b_save_independent_material': [(101, source, False), (166, options, False)],
        'actual_previous_rollback': [(101, source, False), (101, edge_source, False)],
        'previous_save_shared_preference': [(103, source, False), (166, options, False), (166, options, False),
                                           (101, edge_source, False), (166, edge_source, False), (166, edge_source, False)],
        'edge_clear_saved_preference': [(167, edge_source, False)],
        'normal_clear_saved_preference': [(167, options, False)],
    }
    for kind in ('corrupt', 'future'):
        for stage in ('read_only_current_materials_work', 'rollback_previous'):
            selections[kind + '_' + stage] = [
                *((i, source, False) for i in (101, 102, 103)), (166, options, True), (167, options, True),
                *((i, edge_source, False) for i in (101, 102, 103)), (166, edge_source, True), (167, edge_source, True),
            ]
    rows = {}
    for name, values in states.items():
        old = name in ('actual_previous_rollback', 'previous_save_shared_preference',
                       'corrupt_rollback_previous', 'future_rollback_previous')
        rows[name] = {
            'status': 'PASS', 'executable': 'previous' if old else 'candidate',
            'observations': [observation(preset, mode, protected=name.startswith(('corrupt_', 'future_')))
                             for preset, mode in values],
        }
        if name in selections:
            rows[name]['selections'] = [{'command_id': ident, 'source': mode, 'disabled': disabled,
                                        'selected_from_live_menu': not disabled, 'state': int(disabled)}
                                       for ident, mode, disabled in selections[name]]
    for preset in material_order:
        rows['normal_save_' + preset]['saved_file'] = fingerprint(preset.encode())
    rows['actual_previous_rollback']['expected_saved_material'] = 'frosted'
    shared = rows['previous_save_shared_preference']
    shared['file_before'] = fingerprint(b'frosted')
    shared['saved_files'] = [dict(preset=preset, **fingerprint(preset.encode(), 987)) for preset in ('liquid', 'transparent')]
    for kind, raw in (('corrupt', b'{"version":1,"preset":'), ('future', b'{"version":2,"preset":"frosted"}\n')):
        for stage in ('read_only_current_materials_work', 'rollback_previous'):
            rows[kind + '_' + stage]['protected_file'] = fingerprint(raw)
    return {
        'status': 'PASS', 'execution_kind': 'candidate_black_box', 'previous_has_appearance': True,
        'exe_version': evidence.CURRENT, 'previous_version': evidence.PREVIOUS,
        'config_relative_path': 'HarborDesk/Appearance/dock-v1.json', 'expected_default': 'liquid',
        'material_commands': {'101': 'transparent', '102': 'frosted', '103': 'liquid'},
        'preference_commands': {'save': 166, 'clear': 167}, 'scenario_count': 25, 'checks': rows,
    }


def edge_menu(*, old=False, bound=False):
    titles = (('打开此配置的历史记录', '最近关闭的标签页：请在 Edge 历史记录中查看') if old else
              ('打开绑定 Edge 配置；按 Ctrl+H 查看历史记录', '在这个 Edge 窗口按 Ctrl+Shift+T 恢复关闭的标签页'))
    return [{'index': i, 'id': ident, 'text': text, 'disabled': disabled, 'state': int(disabled)}
            for i, (ident, text, disabled) in enumerate([
                (0, 'Edge · ' + ('QA Edge Profile' if bound else '默认配置'), True),
                (201, '新建窗口', False), (202, '新建 InPrivate 窗口', False),
                (214, titles[0], False), (215, titles[1], True),
                (216, '查看系统最近和常用文档', False), (203, '恢复默认 Edge 配置', False),
            ])]


def edge_fixture():
    launch = lambda target: {'binding': {'path': RECORDER, 'args': [PROFILE]},
                             'history_launch': {'image': RECORDER, 'pid': 12345,
                                                'argv': [PROFILE, '--new-window', target],
                                                'verified_against_os_process': True}}
    return {
        'status': 'passed', 'exe_version': evidence.CURRENT, 'previous_version': evidence.PREVIOUS,
        'candidate_edge_menu_version': '.25', 'previous_edge_menu_version': '.24', 'selected_history_command': 214,
        'evidence_layer': 'native_dock_command_with_argv_recorder', 'real_browser_history_or_restore_tested': False,
        'personal_edge_started': False, 'user_edge_data_read': False,
        'shell_recent_frequent_conflated_with_closed_tabs': False,
        'candidate_bound_profile': dict(launch('about:blank'), unbound_menu=edge_menu(), bound_menu=edge_menu(bound=True)),
        'previous_menu': dict(launch('edge://history/'), menu=edge_menu(old=True, bound=True),
                              previous_edge_menu_version='.24', binding_unchanged=True,
                              normal_and_inprivate_menu_actions_remain=True),
        'clear_binding': {'config_is_unbound': True, 'after_clear_menu': edge_menu()},
    }


def fixtures():
    data = {
        'summary': {'passed': True, 'cases': {name: {
            'passed': True, 'exit_code': 0, 'normal_exit': True, 'timed_out': False,
            'started': True, 'stopped': True, 'wall_seconds': 1.25,
        } for name in evidence.SUITE_CASES}},
        'performance_panel': {
            'ok': True, 'candidate_version': evidence.CURRENT, 'previous_version': evidence.PREVIOUS,
            'checks': dict.fromkeys(evidence.PERFORMANCE_CHECKS, True), 'errors': [], 'missing_checks': [],
            'private_desktops': True, 'temporary_profiles': True, 'binaries_unchanged': True,
            'foreground_unchanged_at_checkpoints': True, 'native_self_check_exit_code': 0,
            'periodic_sampling': {'refreshes': 3, 'elapsed_ms': 3024, 'wait_ms': [1030, 983, 1006]},
            'timing_ms': {'hide_observation': 2251, 'minimize_observation': 2251},
        },
        'music_lyrics': dict.fromkeys(evidence.LYRICS_CHECKS, True),
        'appearance': appearance_fixture(), 'edge_history': edge_fixture(),
    }
    data['music_lyrics'].update(ok=True, candidate_version='0.6.0-preview.25', previous_version='0.6.0-preview.24',
                                candidate_preview=25, previous_preview=24, silent_wav_tracks=2,
                                cue_interval_ms=4000, pause_hold_ms=5201)
    for report in data.values():
        report.update(exe_sha256=EXE_SHA, previous_sha256=OLD_SHA)
    return data


class EvidenceTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='preview25-evidence-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name) / 'full suite 含空格'
        self.root.mkdir()
        self.data = fixtures()
        self.write()

    def write(self):
        for name, report in self.data.items():
            (self.root / (name + '.json')).write_text(json.dumps(report, ensure_ascii=False), encoding='utf-8')

    def summarize(self):
        return evidence.summarize(EXE_SHA, OLD_SHA, self.root)

    def reject(self, data, pattern=None):
        self.data = data
        self.write()
        with self.assertRaisesRegex(evidence.EvidenceError, pattern or '^[a-z_0-9:]+$') as error:
            self.summarize()
        self.assertNotIn(PRIVATE, str(error.exception))

    def test_complete_reports_produce_public_summary_without_changing_inputs(self):
        stamps = lambda: {p.name: (p.read_bytes(), p.stat().st_mtime_ns, p.stat().st_ino) for p in self.root.iterdir()}
        before = stamps()
        output = self.summarize()
        self.assertTrue(output['passed'])
        self.assertEqual(output['native_suite_case_count'], 28)
        self.assertEqual(output['cases']['performance_panel']['native_assertion_count'], 12)
        self.assertEqual(output['cases']['appearance']['native_scenario_count'], 25)
        self.assertEqual(output['cases']['music_lyrics']['previous_preview'], 24)
        self.assertEqual(output['browser_verification'], {
            'status': 'not_tested_by_native_suite', 'history_ui_tested': False, 'closed_tab_restore_tested': False})
        self.assertEqual(json.loads(json.dumps(output)), output)
        self.assertEqual(stamps(), before)

    def test_unknown_paths_handles_and_private_strings_are_never_copied(self):
        baseline = self.summarize()

        def contaminate(value):
            if type(value) is dict:
                for child in list(value.values()):
                    contaminate(child)
                value.update(private_note=PRIVATE, hwnd=987654321, username='private-evidence-canary',
                             report_file=PRIVATE + r'\native.json', stderr_excerpt=PRIVATE)
            elif type(value) is list:
                for child in value:
                    contaminate(child)

        for report in self.data.values():
            # Contaminate objects with extensible diagnostics; ID maps are strict contracts.
            report.update(exe=PRIVATE, previous=PRIVATE, hwnd=987654321, stderr_excerpt=PRIVATE)
        contaminate(self.data['edge_history'])
        contaminate(self.data['appearance']['checks']['previous_save_shared_preference'])
        self.write()
        result = self.summarize()
        self.assertEqual(result, baseline)
        text = json.dumps(result, ensure_ascii=False)
        for forbidden in (PRIVATE, 'private-evidence-canary', '987654321', 'file_identity', 'mtime_ns', '"pid"', '"hwnd"'):
            self.assertNotIn(forbidden, text)

    def test_hash_arguments_are_strict_and_distinct(self):
        for new, old in (('', OLD_SHA), ('a' * 63, OLD_SHA), ('G' * 64, OLD_SHA),
                         ('A' * 64, OLD_SHA), (EXE_SHA, EXE_SHA), (None, OLD_SHA), (EXE_SHA, PRIVATE)):
            with self.subTest(new=new, old=old), self.assertRaises(evidence.EvidenceError):
                evidence.summarize(new, old, self.root)

    def test_each_report_is_bound_to_both_executable_hashes(self):
        baseline = copy.deepcopy(self.data)
        for name in baseline:
            for field in ('exe_sha256', 'previous_sha256'):
                for value in ('c' * 64, None, ''):
                    data = copy.deepcopy(baseline)
                    data[name][field] = value
                    with self.subTest(name=name, field=field, value=value):
                        self.reject(data)

    def test_exact_25_24_versions_reject_old_reports_and_cross_release_pairs(self):
        baseline = copy.deepcopy(self.data)
        for name in evidence.REPORTS:
            current_key = 'exe_version' if name in ('appearance', 'edge_history') else 'candidate_version'
            for field, value in ((current_key, '0.6.0-preview.24'), ('previous_version', '0.6.0-preview.23'),
                                 ('previous_version', 'HarborDesk Dock 0.6.1-preview.24')):
                data = copy.deepcopy(baseline)
                data[name][field] = value
                with self.subTest(name=name, field=field):
                    self.reject(data)

    def test_every_performance_assertion_is_mandatory_true(self):
        baseline = copy.deepcopy(self.data)
        for key in evidence.PERFORMANCE_CHECKS:
            for value in (False, 1, 'true', None):
                data = copy.deepcopy(baseline)
                data['performance_panel']['checks'][key] = value
                with self.subTest(key=key, value=value):
                    self.reject(data)
        data = copy.deepcopy(baseline)
        del data['performance_panel']['checks']['native_self_check']
        self.reject(data)

    def test_performance_exit_errors_and_observation_timing_gate_pass(self):
        baseline = copy.deepcopy(self.data)
        changes = [
            ('native_self_check_exit_code', False), ('native_self_check_exit_code', 1), ('ok', False),
            ('errors', [{'reason': PRIVATE}]), ('missing_checks', ['hide_pauses']),
            ('binaries_unchanged', False), ('foreground_unchanged_at_checkpoints', False),
            ('periodic_sampling', {'refreshes': 3, 'elapsed_ms': 200, 'wait_ms': [0, 0, 0]}),
            ('periodic_sampling', {'refreshes': True, 'elapsed_ms': 3000, 'wait_ms': [1000] * 3}),
            ('timing_ms', {'hide_observation': 2249, 'minimize_observation': 3000}),
        ]
        for key, value in changes:
            data = copy.deepcopy(baseline)
            data['performance_panel'][key] = value
            with self.subTest(key=key, value=value):
                self.reject(data)

    def test_every_lyrics_check_and_explicit_pair_are_required(self):
        baseline = copy.deepcopy(self.data)
        for key in evidence.LYRICS_CHECKS:
            data = copy.deepcopy(baseline)
            del data['music_lyrics'][key]
            with self.subTest(key=key):
                self.reject(data)
        for key, value in (('previous_preview', 23), ('previous_preview', '24'), ('candidate_preview', 26),
                           ('pause_hold_ms', 5199), ('silent_wav_tracks', 1)):
            data = copy.deepcopy(baseline)
            data['music_lyrics'][key] = value
            with self.subTest(key=key):
                self.reject(data)
        data = copy.deepcopy(baseline)
        del data['music_lyrics']['previous_preview']
        data['music_lyrics']['previous_23_5813_present'] = True
        self.reject(data)

    def test_full_suite_incomplete_timeout_nonzero_or_failure_cannot_pass(self):
        baseline = copy.deepcopy(self.data)
        for field, value in (('passed', False), ('exit_code', 1), ('exit_code', False), ('normal_exit', False),
                             ('timed_out', True), ('started', False), ('stopped', False),
                             ('wall_seconds', -1), ('wall_seconds', True), ('report_error', PRIVATE)):
            data = copy.deepcopy(baseline)
            data['summary']['cases']['resources'][field] = value
            with self.subTest(field=field):
                self.reject(data)
        for field in ('resources', 'performance_panel', 'music_lyrics'):
            data = copy.deepcopy(baseline)
            del data['summary']['cases'][field]
            self.reject(data)

    def test_every_appearance_scenario_and_role_is_required(self):
        baseline = copy.deepcopy(self.data)
        for name in baseline['appearance']['checks']:
            for field, value in (('status', 'FAIL'), ('executable', 'unverified')):
                data = copy.deepcopy(baseline)
                data['appearance']['checks'][name][field] = value
                with self.subTest(name=name, field=field):
                    self.reject(data)
        data = copy.deepcopy(baseline)
        data['appearance']['previous_has_appearance'] = False
        self.reject(data)

    def test_appearance_material_selection_save_and_roundtrip_cannot_be_faked_by_pass(self):
        baseline = copy.deepcopy(self.data)
        for name, field, value in (
            ('actual_previous_rollback', 'expected_saved_material', 'liquid'),
            ('previous_save_shared_preference', 'saved_files', []),
            ('return_to_candidate', 'observations', [observation('frosted', False)]),
        ):
            data = copy.deepcopy(baseline)
            data['appearance']['checks'][name][field] = value
            self.reject(data)
        for value in (False, None, 1):
            data = copy.deepcopy(baseline)
            data['appearance']['checks']['previous_save_shared_preference']['selections'][1]['selected_from_live_menu'] = value
            self.reject(data)
        data = copy.deepcopy(baseline)
        data['appearance']['checks']['restart_transparent']['observations'][0]['material_menu'][0]['state'] = 0
        self.reject(data)

    def test_future_and_corrupt_files_compare_bytes_size_mtime_and_identity(self):
        baseline = copy.deepcopy(self.data)
        for kind in ('corrupt', 'future'):
            for field, value in (('sha256', 'c' * 64), ('size', 99), ('mtime_ns', 1), ('file_identity', [0, 1])):
                data = copy.deepcopy(baseline)
                data['appearance']['checks'][kind + '_rollback_previous']['protected_file'][field] = value
                with self.subTest(kind=kind, field=field):
                    self.reject(data)
            data = copy.deepcopy(baseline)
            data['appearance']['checks'][kind + '_rollback_previous']['selections'][3]['disabled'] = False
            self.reject(data)

    def test_edge_exact_new_old_menu_labels_states_and_profile_titles(self):
        baseline = copy.deepcopy(self.data)
        for section, menu in (('candidate_bound_profile', 'bound_menu'), ('previous_menu', 'menu'),
                               ('clear_binding', 'after_clear_menu')):
            for index, field, value in ((3, 'text', '旧或误导文案'), (4, 'disabled', False),
                                         (1, 'text', '未知动作'), (0, 'text', PRIVATE)):
                data = copy.deepcopy(baseline)
                data['edge_history'][section][menu][index][field] = value
                with self.subTest(section=section, index=index, field=field):
                    self.reject(data)

    def test_edge_argv_recorder_image_profile_and_rollback_binding(self):
        baseline = copy.deepcopy(self.data)
        for section in ('candidate_bound_profile', 'previous_menu'):
            for field, value in (('argv', [PROFILE, '--new-window', 'edge://newtab/']),
                                 ('verified_against_os_process', False), ('image', r'C:\other\msedge.exe'),
                                 ('pid', False)):
                data = copy.deepcopy(baseline)
                data['edge_history'][section]['history_launch'][field] = value
                with self.subTest(section=section, field=field):
                    self.reject(data)
        data = copy.deepcopy(baseline)
        data['edge_history']['previous_menu']['binding_unchanged'] = False
        self.reject(data)

    def test_browser_verification_is_separate_from_recorder_success(self):
        baseline = self.summarize()
        self.assertFalse(baseline['browser_verification']['history_ui_tested'])
        for key in ('real_browser_history_or_restore_tested', 'personal_edge_started', 'user_edge_data_read',
                    'shell_recent_frequent_conflated_with_closed_tabs'):
            data = fixtures()
            data['edge_history'][key] = True
            with self.subTest(key=key):
                self.reject(data)

    def test_unknown_failed_top_level_result_cannot_hide_behind_valid_assertions(self):
        baseline = copy.deepcopy(self.data)
        for name, key, value in (('summary', 'passed', False), ('performance_panel', 'ok', False),
                                  ('music_lyrics', 'ok', False), ('appearance', 'status', 'FAIL'),
                                  ('edge_history', 'status', 'failed')):
            data = copy.deepcopy(baseline)
            data[name][key] = value
            with self.subTest(name=name):
                self.reject(data)
        for name in baseline:
            data = copy.deepcopy(baseline)
            data[name]['errors'] = [{'message': PRIVATE}]
            with self.subTest(error_report=name):
                self.reject(data)

    def test_appearance_exact_contract_and_integer_menu_ids(self):
        baseline = copy.deepcopy(self.data)
        for key, value in (('previous_preview', 23), ('previous_preview', '24'),
                           ('execution_kind', 'self_test'), ('scenario_count', 24),
                           ('preference_commands', {'save': 166.0, 'clear': 167}),
                           ('config_relative_path', PRIVATE)):
            data = copy.deepcopy(baseline)
            data['appearance'][key] = value
            with self.subTest(key=key):
                self.reject(data)

    def test_resolved_report_outside_the_suite_is_rejected_before_read(self):
        report = self.root / 'music_lyrics.json'
        outside = Path(self.temp.name) / 'outside.json'
        resolve = Path.resolve

        def redirected(path, *args, **kwargs):
            return outside if path == report else resolve(path, *args, **kwargs)

        # Model the OS resolution of a link without requiring symlink privilege.
        with patch.object(Path, 'resolve', redirected), patch.object(Path, 'open') as opened:
            with self.assertRaisesRegex(evidence.EvidenceError, '^json:outside_suite$'):
                evidence._load(self.root.resolve(), 'music_lyrics')
        opened.assert_not_called()

    def test_optional_suite_metadata_cannot_contradict_the_reports(self):
        baseline = copy.deepcopy(self.data)
        for key, value in (('candidate_version', evidence.PREVIOUS), ('previous_version', evidence.CURRENT),
                           ('native_case_count', 27), ('native_case_count', '28')):
            data = copy.deepcopy(baseline)
            data['summary'][key] = value
            with self.subTest(key=key):
                self.reject(data)

    def test_missing_bad_json_duplicate_keys_nonfinite_and_nonobjects_rejected(self):
        path = self.root / 'performance_panel.json'
        for raw in (b'', b'{bad', b'[]', b'null', b'{"ok":false,"ok":true}', b'{"ok":NaN}',
                    b'{"ok":Infinity}', b'\xff', b'{}\n{}'):
            path.write_bytes(raw)
            with self.subTest(raw=raw), self.assertRaises(evidence.EvidenceError):
                self.summarize()
        path.unlink()
        with self.assertRaises(evidence.EvidenceError):
            self.summarize()

    def test_oversized_report_and_nondirectory_rejected(self):
        (self.root / 'appearance.json').write_bytes(b' ' * (evidence.MAX_JSON_BYTES + 1))
        with self.assertRaises(evidence.EvidenceError):
            self.summarize()
        for path in (self.root / 'absent', self.root / 'summary.json'):
            with self.subTest(path=path), self.assertRaises(evidence.EvidenceError):
                evidence.summarize(EXE_SHA, OLD_SHA, path)


if __name__ == '__main__':
    unittest.main(verbosity=2)
