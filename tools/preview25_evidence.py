"""Validate .25/.24 native evidence and return a public, allowlisted summary.

summarize(exe_sha, previous_sha, ui) reads the completed native suite's
summary.json and four reports. It never launches a process or writes a file.
EvidenceError is a ValueError with a stable, path-free reason. This module uses
only the standard library and can validate copied evidence off Windows.
"""

from __future__ import annotations

import hashlib
import json
import math
import ntpath
import re
from pathlib import Path, PureWindowsPath


CURRENT = 'HarborDesk Dock 0.6.0-preview.25'
PREVIOUS = 'HarborDesk Dock 0.6.0-preview.24'
REPORTS = ('performance_panel', 'music_lyrics', 'appearance', 'edge_history')
SUITE_CASES = frozenset({
    'bookmarks', 'frames', 'series', 'routes', 'recovery', 'geometry', 'calendar',
    'edge_search', 'visual', 'resources', 'startup', 'subtasks', 'subtask_counts',
    'subtask_recovery', 'subtask_owners', 'forced_window_search', 'parent_geometry',
    'child_geometry', 'music_import', 'music_scroll', 'music_panel', 'music_transport',
    'edge_history', 'edge_documents', 'wallpaper_panel', 'music_lyrics', 'appearance',
    'performance_panel',
})
PERFORMANCE_CHECKS = (
    'native_self_check', 'menu_164', 'separate_panel_process', 'first_cpu_baseline',
    'immediate_memory', 'periodic_refresh', 'minimize_pauses', 'minimize_resume',
    'hide_pauses', 'hide_resume', 'closed_process_and_windows', 'preview24_menu_164_absent',
)
LYRICS_CHECKS = (
    'private_desktop', 'temporary_profile', 'adjacent_versions', 'previous_has_lyrics',
    'manual_button_5813', 'idle_open_and_escape', 'current_and_next_cues',
    'pause_past_next_cue_kept_both_lines', 'enter_and_space_toggle',
    'close_button_kept_music_alive', 'resume_advanced_cue', 'track_change_closed_lyrics',
    'explicit_missing_lrc_state', 'lyrics_did_not_rewrite_queue', 'previous_restored_cursor',
    'previous_5813_present', 'previous_lyrics_owner_is_music_panel', 'previous_empty_lyrics_open',
    'previous_lyrics_escape_kept_music_alive', 'previous_lyrics_reopen_reused_window',
    'previous_owner_shutdown_destroyed_lyrics', 'previous_owner_destroyed_lyrics_controls',
    'previous_exit_preserved_queue_bytes_and_metadata', 'previous_exit_preserved_original_media_and_lrc',
    'rollback_preserved_queue_bytes_and_mtime', 'rollback_preserved_media_and_lrc',
    'reopen_did_not_start_audio_or_lyrics', 'owner_destroyed_lyrics_controls', 'shutdown_released_files',
)
MATERIALS = {101: 'transparent', 102: 'frosted', 103: 'liquid'}
MATERIAL_LABELS = {101: '透明', 102: '磨砂', 103: '液态'}
NORMAL, EDGE, OPTIONS = 'menubar:材质', 'edge-context:appearance', 'menubar:选项'
REOPEN_MODES = (False, True, False)
OLD_APPEARANCE_CASES = frozenset({
    'actual_previous_rollback', 'previous_save_shared_preference',
    'corrupt_rollback_previous', 'future_rollback_previous',
})
APPEARANCE_STATES = {
    'initial_and_transient_materials': [('liquid', False),
        *((p, False) for p in MATERIALS.values()), *((p, False) for p in MATERIALS.values()),
        *((p, True) for p in MATERIALS.values()), *((p, True) for p in MATERIALS.values()), ('liquid', False)],
    'normal_save_transparent': [('liquid', False), ('transparent', False)],
    'normal_save_frosted': [('transparent', False), ('frosted', False)],
    'normal_save_liquid': [('frosted', False), ('liquid', False)],
    **{f'restart_{p}': [(p, mode) for mode in REOPEN_MODES] for p in MATERIALS.values()},
    'edge_context_save': [('liquid', False), ('frosted', True), ('frosted', False)],
    'restart_edge_saved_material': [('frosted', mode) for mode in REOPEN_MODES],
    'profile_b_initial_default': [('liquid', mode) for mode in REOPEN_MODES],
    'profile_b_save_independent_material': [('liquid', False)],
    'profile_b_restart': [('transparent', mode) for mode in REOPEN_MODES],
    'actual_previous_rollback': [('frosted', False), ('transparent', False), ('transparent', True), ('transparent', True)],
    'previous_save_shared_preference': [('frosted', False), ('liquid', False), ('transparent', True), ('transparent', False)],
    'return_to_candidate': [('transparent', mode) for mode in REOPEN_MODES],
    'edge_clear_saved_preference': [('transparent', False), ('transparent', True)],
    'normal_clear_saved_preference': [('transparent', False), ('transparent', False)],
    **{f'{mode}_clear_restart_default': [('liquid', edge) for edge in REOPEN_MODES] for mode in ('normal', 'edge')},
    **{f'{kind}_{stage}': [('liquid', False), *((p, False) for p in MATERIALS.values()),
                          *((p, True) for p in MATERIALS.values())]
       for kind in ('corrupt', 'future') for stage in ('read_only_current_materials_work', 'rollback_previous')},
    **{f'{kind}_return_and_restart': [('liquid', edge) for edge in REOPEN_MODES] for kind in ('corrupt', 'future')},
}
HISTORY_TITLES = (
    '打开绑定 Edge 配置；按 Ctrl+H 查看历史记录',
    '在这个 Edge 窗口按 Ctrl+Shift+T 恢复关闭的标签页',
)
OLD_HISTORY_TITLES = ('打开此配置的历史记录', '最近关闭的标签页：请在 Edge 历史记录中查看')
PROFILE_ARGUMENT = '--profile-directory=QA Edge Profile'
MAX_JSON_BYTES = 4 * 1024 * 1024


class EvidenceError(ValueError):
    """Invalid or incomplete evidence; messages contain no source values or paths."""


def _need(condition, reason):
    if not condition:
        raise EvidenceError(reason)


def _object(value, reason):
    _need(type(value) is dict, reason)
    return value


def _list(value, reason):
    _need(type(value) is list, reason)
    return value


def _integer(value, minimum=0):
    return type(value) is int and value >= minimum


def _number(value, minimum=0):
    return (type(value) is int or type(value) is float and math.isfinite(value)) and value >= minimum


def _sha(value):
    return type(value) is str and re.fullmatch('[0-9a-f]{64}', value) is not None


def _true(report, keys, reason):
    _need(all(report.get(key) is True for key in keys), reason)


def _no_errors(report, reason):
    for key in ('error', 'errors', 'error_type', 'missing_checks'):
        _need(key not in report or report[key] in (None, '', []), reason)


def _pairs(pairs):
    result = {}
    for key, value in pairs:
        _need(key not in result, 'json:duplicate_key')
        result[key] = value
    return result


def _constant(_value):
    raise EvidenceError('json:nonfinite_number')


def _load(ui, name):
    try:
        path = ui / (name + '.json')
        resolved = path.resolve(strict=True)
        _need(resolved.parent == ui and resolved == path and not path.is_symlink(), 'json:outside_suite')
        with path.open('rb') as stream:
            raw = stream.read(MAX_JSON_BYTES + 1)
        _need(len(raw) <= MAX_JSON_BYTES, 'json:size_limit')
        value = json.loads(raw.decode('utf-8-sig'), object_pairs_hook=_pairs, parse_constant=_constant)
        return _object(value, 'json:object_required')
    except EvidenceError:
        raise
    except (OSError, ValueError, UnicodeError, RecursionError):
        raise EvidenceError('json:unreadable_' + name) from None


def _identity(report, exe_sha, previous_sha, *, candidate_key='candidate_version', token=False):
    _need(report.get('exe_sha256') == exe_sha and report.get('previous_sha256') == previous_sha,
          'identity:hash_pair')
    prefix = len('HarborDesk Dock ') if token else 0
    _need(report.get(candidate_key) == CURRENT[prefix:] and report.get('previous_version') == PREVIOUS[prefix:],
          'identity:preview25_24')
    _no_errors(report, 'identity:error_present')


def _suite(report, exe_sha, previous_sha):
    _need(report.get('exe_sha256') == exe_sha and report.get('previous_sha256') == previous_sha,
          'suite:hash_pair')
    _need(report.get('passed') is True, 'suite:not_passed')
    _no_errors(report, 'suite:error_present')
    for key, expected in (('candidate_version', CURRENT), ('exe_version', CURRENT), ('previous_version', PREVIOUS)):
        _need(key not in report or report[key] == expected, 'suite:version_mismatch')
    _need('native_case_count' not in report or type(report['native_case_count']) is int
          and report['native_case_count'] == 28, 'suite:case_count_mismatch')
    cases = _object(report.get('cases'), 'suite:cases')
    _need(set(cases) == SUITE_CASES, 'suite:expected_28_cases')
    for name in sorted(SUITE_CASES):
        row = _object(cases[name], 'suite:case_object')
        _true(row, ('passed', 'normal_exit', 'started', 'stopped'), 'suite:case_not_completed')
        _need(type(row.get('exit_code')) is int and row['exit_code'] == 0
              and row.get('timed_out') is False and _number(row.get('wall_seconds')), 'suite:case_failed')
        _need(not row.get('report_error') and not row.get('launch_error'), 'suite:case_error')


def _performance(report, exe_sha, previous_sha):
    _identity(report, exe_sha, previous_sha)
    _true(report, ('ok', 'private_desktops', 'temporary_profiles', 'binaries_unchanged',
                   'foreground_unchanged_at_checkpoints'), 'performance:isolation_or_result')
    _need(report.get('errors') == [] and report.get('missing_checks') == [], 'performance:incomplete')
    checks = _object(report.get('checks'), 'performance:checks')
    _need(set(checks) == set(PERFORMANCE_CHECKS), 'performance:expected_12_checks')
    _true(checks, PERFORMANCE_CHECKS, 'performance:assertion_failed')
    _need(type(report.get('native_self_check_exit_code')) is int and report['native_self_check_exit_code'] == 0,
          'performance:self_check_exit')
    sampling = _object(report.get('periodic_sampling'), 'performance:periodic_sampling')
    waits = _list(sampling.get('wait_ms'), 'performance:sampling_waits')
    _need(type(sampling.get('refreshes')) is int and sampling['refreshes'] == 3
          and len(waits) == 3 and all(_integer(v) for v in waits)
          and _integer(sampling.get('elapsed_ms'), 1800) and sum(waits) <= sampling['elapsed_ms'] + 3,
          'performance:periodic_timing')
    timings = _object(report.get('timing_ms'), 'performance:pause_timing')
    _need(all(_integer(timings.get(key), 2250) for key in ('minimize_observation', 'hide_observation')),
          'performance:pause_too_short')
    return {'passed': True, 'native_assertion_count': 12, 'checks': dict.fromkeys(PERFORMANCE_CHECKS, True),
            'periodic_refreshes': 3, 'periodic_elapsed_ms': sampling['elapsed_ms'],
            'pause_observation_ms': {key: timings[key] for key in ('minimize_observation', 'hide_observation')},
            'private_desktops': True, 'temporary_profiles': True, 'binaries_unchanged': True,
            'foreground_unchanged_at_checkpoints': True}


def _lyrics(report, exe_sha, previous_sha):
    _identity(report, exe_sha, previous_sha, token=True)
    _true(report, ('ok', *LYRICS_CHECKS), 'lyrics:missing_observed_check')
    _need(type(report.get('candidate_preview')) is int and report['candidate_preview'] == 25
          and type(report.get('previous_preview')) is int and report['previous_preview'] == 24,
          'lyrics:explicit_previous_preview_24_required')
    _need(type(report.get('silent_wav_tracks')) is int and report['silent_wav_tracks'] == 2
          and type(report.get('cue_interval_ms')) is int and report['cue_interval_ms'] == 4000
          and _integer(report.get('pause_hold_ms'), 5200), 'lyrics:fixture_or_pause_timing')
    return {'passed': True, 'previous_preview': 24, 'checks': dict.fromkeys(LYRICS_CHECKS, True),
            'pause_hold_ms': report['pause_hold_ms'], 'cue_interval_ms': 4000}


def _fingerprint(value):
    row = _object(value, 'appearance:file_fingerprint')
    ident = row.get('file_identity')
    _need(_sha(row.get('sha256')) and _integer(row.get('size'), 1) and _integer(row.get('mtime_ns'))
          and type(ident) is list and len(ident) == 2 and all(_integer(v) for v in ident),
          'appearance:file_fingerprint')
    return row['sha256'], row['size'], row['mtime_ns'], tuple(ident)


def _appearance_observation(obs, material, edge, protected):
    _object(obs, 'appearance:observation')
    _need(obs.get('material') == material and obs.get('edge') is edge
          and obs.get('source') == (EDGE if edge else NORMAL), 'appearance:material_or_mode')
    menu = _list(obs.get('material_menu'), 'appearance:material_menu')
    _need(len(menu) == 3, 'appearance:material_menu')
    for item, (ident, preset) in zip(menu, MATERIALS.items()):
        _object(item, 'appearance:material_item')
        state = item.get('state')
        _need(type(item.get('id')) is int and item['id'] == ident and _integer(state)
              and state & 3 == 0 and bool(state & 8) == (preset == material)
              and item.get('label') in (MATERIAL_LABELS[ident], MATERIAL_LABELS[ident] + '\t' + str(ident - 100)),
              'appearance:checked_material_menu')
    prefs = _list(obs.get('preference_menu'), 'appearance:preference_menu')
    _need(len(prefs) == 2, 'appearance:preference_menu')
    for item, ident, label in zip(prefs, (166, 167), ('将当前材质用于下次启动', '清除启动材质')):
        _object(item, 'appearance:preference_item')
        _need(type(item.get('id')) is int and item['id'] == ident and _integer(item.get('state'))
              and bool(item['state'] & 3) == protected and type(item.get('label')) is str
              and item['label'].startswith(label), 'appearance:preference_menu_state')


def _appearance_selections(name):
    material = lambda source: [(ident, source, False) for ident in MATERIALS]
    if name == 'initial_and_transient_materials':
        return material(NORMAL) + material(EDGE)
    if name.startswith('normal_save_'):
        ident = next(k for k, v in MATERIALS.items() if name == 'normal_save_' + v)
        return [(ident, NORMAL, False), (166, OPTIONS, False), (166, OPTIONS, False)]
    if name == 'edge_context_save':
        return [(102, EDGE, False), (166, EDGE, False)]
    if name == 'profile_b_save_independent_material':
        return [(101, NORMAL, False), (166, OPTIONS, False)]
    if name == 'actual_previous_rollback':
        return [(101, NORMAL, False), (101, EDGE, False)]
    if name == 'previous_save_shared_preference':
        return [(103, NORMAL, False), (166, OPTIONS, False), (166, OPTIONS, False),
                (101, EDGE, False), (166, EDGE, False), (166, EDGE, False)]
    if name in ('edge_clear_saved_preference', 'normal_clear_saved_preference'):
        return [(167, EDGE if name.startswith('edge') else OPTIONS, False)]
    if name.startswith(('corrupt_', 'future_')) and not name.endswith('_return_and_restart'):
        return (material(NORMAL) + [(166, OPTIONS, True), (167, OPTIONS, True)]
                + material(EDGE) + [(166, EDGE, True), (167, EDGE, True)])
    return []


def _appearance(report, exe_sha, previous_sha):
    _identity(report, exe_sha, previous_sha, candidate_key='exe_version')
    _need(report.get('status') == 'PASS' and report.get('execution_kind') == 'candidate_black_box'
          and report.get('previous_has_appearance') is True, 'appearance:actual_saving_rollback_required')
    # Current upstream uses --previous-has-appearance, not --previous-preview.
    _need('previous_preview' not in report or type(report['previous_preview']) is int and report['previous_preview'] == 24,
          'appearance:previous_preview')
    _need(report.get('config_relative_path') == 'HarborDesk/Appearance/dock-v1.json'
          and report.get('expected_default') == 'liquid'
          and report.get('material_commands') == {str(k): v for k, v in MATERIALS.items()}
          and report.get('preference_commands') == {'save': 166, 'clear': 167}, 'appearance:commands_or_config')
    _need(all(type(value) is int for value in report['preference_commands'].values()),
          'appearance:command_type')
    rows = _object(report.get('checks'), 'appearance:checks')
    _need(type(report.get('scenario_count')) is int and report['scenario_count'] == 25
          and set(rows) == set(APPEARANCE_STATES), 'appearance:expected_25_scenarios')
    public = {}
    for name, expected in APPEARANCE_STATES.items():
        row = _object(rows[name], 'appearance:scenario')
        role = 'previous' if name in OLD_APPEARANCE_CASES else 'candidate'
        _need(row.get('status') == 'PASS' and row.get('executable') == role, 'appearance:scenario_failed_or_wrong_role')
        _no_errors(row, 'appearance:scenario_error')
        obs = _list(row.get('observations'), 'appearance:observations')
        _need(len(obs) == len(expected), 'appearance:observation_count')
        for value, (material, edge) in zip(obs, expected):
            _appearance_observation(value, material, edge, name.startswith(('corrupt_', 'future_')))
        selections = _list(row.get('selections', []), 'appearance:selections')
        expected_selections = _appearance_selections(name)
        _need(len(selections) == len(expected_selections), 'appearance:selection_count')
        for value, (ident, source, disabled) in zip(selections, expected_selections):
            _object(value, 'appearance:selection')
            _need(type(value.get('command_id')) is int and value['command_id'] == ident
                  and value.get('source') == source and value.get('disabled') is disabled
                  and value.get('selected_from_live_menu') is (not disabled)
                  and _integer(value.get('state')) and bool(value['state'] & 3) == disabled,
                  'appearance:live_selection')
        public[name] = {'passed': True, 'executable': role, 'observations': len(obs)}
    saved = {p: _fingerprint(rows['normal_save_' + p].get('saved_file')) for p in MATERIALS.values()}
    shared = rows['previous_save_shared_preference']
    before = _fingerprint(shared.get('file_before'))
    _need(before[:2] == saved['frosted'][:2] and rows['actual_previous_rollback'].get('expected_saved_material') == 'frosted',
          'appearance:candidate_to_previous')
    files = _list(shared.get('saved_files'), 'appearance:previous_saved_files')
    _need(len(files) == 2, 'appearance:previous_saved_files')
    for value, preset in zip(files, ('liquid', 'transparent')):
        _need(type(value) is dict and value.get('preset') == preset, 'appearance:previous_saved_preset')
        after = _fingerprint(value)
        _need(after[:2] == saved[preset][:2] and after[0] != before[0], 'appearance:previous_real_write')
        before = after
    for kind, raw in (('corrupt', b'{"version":1,"preset":'), ('future', b'{"version":2,"preset":"frosted"}\n')):
        initial = _fingerprint(rows[kind + '_read_only_current_materials_work'].get('protected_file'))
        old = _fingerprint(rows[kind + '_rollback_previous'].get('protected_file'))
        _need(initial == old and initial[:2] == (hashlib.sha256(raw).hexdigest(), len(raw)),
              'appearance:protected_file_changed')
    return {'passed': True, 'previous_has_appearance': True, 'native_scenario_count': 25,
            'candidate_to_previous_saved_material': 'frosted', 'previous_to_candidate_saved_material': 'transparent',
            'corrupt_and_future_read_only_in_both_versions': True, 'native_cases': public}


def _edge_menu(value, *, previous=False, bound=False):
    rows = _list(value, 'edge:menu')
    _need(1 <= len(rows) <= 64, 'edge:menu_size')
    indexed = {}
    for index, row in enumerate(rows):
        _object(row, 'edge:menu_row')
        _need(type(row.get('index')) is int and row['index'] == index and _integer(row.get('id'))
              and _integer(row.get('state')) and type(row.get('disabled')) is bool
              and row['disabled'] == bool(row['state'] & 3), 'edge:menu_state')
        if row['id']:
            _need(row['id'] not in indexed, 'edge:duplicate_menu_id')
            indexed[row['id']] = row
    title = 'Edge · ' + ('QA Edge Profile' if bound else '默认配置')
    _need(rows[0].get('text') == title and rows[0]['id'] == 0 and rows[0]['disabled'] is True,
          'edge:profile_title')
    history, closed = OLD_HISTORY_TITLES if previous else HISTORY_TITLES
    required = {201: '新建窗口', 202: '新建 InPrivate 窗口', 214: history,
                215: closed, 216: '查看系统最近和常用文档', 203: '恢复默认 Edge 配置'}
    for ident, label in required.items():
        row = indexed.get(ident, {})
        _need(row.get('text') == label and row.get('disabled') is (ident == 215), 'edge:exact_menu_contract')
        if ident == 215:
            _need(row['state'] & 1 == 1, 'edge:closed_tabs_guidance_not_gray')
    positions = [indexed[ident]['index'] for ident in required]
    _need(positions == sorted(positions), 'edge:menu_order')


def _recorder_path(value):
    _need(type(value) is str and PureWindowsPath(value).is_absolute()
          and PureWindowsPath(value).name.lower() == 'msedge.exe', 'edge:recorder_image')
    return ntpath.normcase(ntpath.normpath(value))


def _edge(report, exe_sha, previous_sha):
    _identity(report, exe_sha, previous_sha, candidate_key='exe_version')
    _need(report.get('status') == 'passed' and report.get('candidate_edge_menu_version') == '.25'
          and report.get('previous_edge_menu_version') == '.24'
          and type(report.get('selected_history_command')) is int and report['selected_history_command'] == 214
          and report.get('evidence_layer') == 'native_dock_command_with_argv_recorder', 'edge:version_or_layer')
    _need(all(report.get(key) is False for key in ('real_browser_history_or_restore_tested', 'personal_edge_started',
          'user_edge_data_read', 'shell_recent_frequent_conflated_with_closed_tabs')), 'edge:browser_scope')
    candidate = _object(report.get('candidate_bound_profile'), 'edge:candidate_binding')
    previous = _object(report.get('previous_menu'), 'edge:previous_binding')
    _edge_menu(candidate.get('unbound_menu'))
    _edge_menu(candidate.get('bound_menu'), bound=True)
    _edge_menu(previous.get('menu'), previous=True, bound=True)
    _true(previous, ('binding_unchanged', 'normal_and_inprivate_menu_actions_remain'), 'edge:previous_binding_preserved')
    _need(previous.get('previous_edge_menu_version') == '.24', 'edge:actual_previous_menu')
    images = []
    for value, target in ((candidate, 'about:blank'), (previous, 'edge://history/')):
        binding = _object(value.get('binding'), 'edge:binding')
        launch = _object(value.get('history_launch'), 'edge:history_launch')
        image = _recorder_path(binding.get('path'))
        images.append(image)
        _need(binding.get('args') == [PROFILE_ARGUMENT] and _recorder_path(launch.get('image')) == image
              and launch.get('verified_against_os_process') is True and _integer(launch.get('pid'), 1)
              and launch.get('argv') == [PROFILE_ARGUMENT, '--new-window', target], 'edge:exact_argv_handoff')
    _need(images[0] == images[1], 'edge:binding_changed_on_rollback')
    clear = _object(report.get('clear_binding'), 'edge:clear_binding')
    _need(clear.get('config_is_unbound') is True, 'edge:clear_binding_failed')
    _edge_menu(clear.get('after_clear_menu'))
    return {'passed': True, 'evidence_layer': 'native_dock_command_with_argv_recorder',
            'candidate_menu_version': '.25', 'previous_menu_version': '.24',
            'candidate_history_menu': {'214': HISTORY_TITLES[0], '215': HISTORY_TITLES[1]},
            'previous_history_menu': {'214': OLD_HISTORY_TITLES[0], '215': OLD_HISTORY_TITLES[1]},
            'candidate_launch': {'profile_argument_preserved': True, 'new_window': True, 'target': 'about:blank'},
            'previous_launch': {'profile_argument_preserved': True, 'new_window': True, 'target': 'edge://history/'},
            'both_recorder_images_verified_against_os': True, 'previous_binding_preserved': True,
            'clear_binding_restored_default_menu': True, 'closed_tabs_guidance_disabled': True}


def summarize(exe_sha: str, previous_sha: str, ui: Path) -> dict:
    """Return validated .25 public evidence; raise EvidenceError for any incomplete input.

    ui is the completed 28-case suite directory, with summary.json and the four
    fixed REPORTS files. All input reports remain untouched. Raw diagnostics,
    executable/profile paths, PIDs, HWNDs, file IDs and timestamps are never copied.
    Browser interaction needs its own evidence; argv-recorder success does not
    upgrade that separate result.
    """
    _need(_sha(exe_sha) and _sha(previous_sha) and exe_sha != previous_sha, 'identity:distinct_sha256_required')
    try:
        root = Path(ui).resolve(strict=True)
        _need(root.is_dir(), 'suite:directory_required')
    except (OSError, ValueError):
        raise EvidenceError('suite:directory_required') from None
    _suite(_load(root, 'summary'), exe_sha, previous_sha)
    validators = (_performance, _lyrics, _appearance, _edge)
    cases = {name: validate(_load(root, name), exe_sha, previous_sha) for name, validate in zip(REPORTS, validators)}
    return {'schema_version': 1, 'passed': True, 'exe_sha256': exe_sha, 'previous_sha256': previous_sha,
            'candidate_version': CURRENT, 'previous_version': PREVIOUS,
            'native_suite_case_count': 28, 'cases': cases,
            'browser_verification': {'status': 'not_tested_by_native_suite',
                                     'history_ui_tested': False, 'closed_tab_restore_tested': False}}
