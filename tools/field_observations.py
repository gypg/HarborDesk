"""Prepare or review one candidate-specific physical field sheet. Never promote a release."""

import argparse
import json
import re
from datetime import date
from pathlib import Path


# Each value is a type, not a suggested answer. Unobserved measurements stay null.
RADIO = {'physical_adapter': bool, 'refresh_succeeded': bool, 'system_settings_checked': bool,
         'dock_count': int, 'settings_count': int}
FIELDS = {
    'clean_win11': {'clean_x64_installation': bool, 'launched': bool, 'normal_exit': bool,
                    'portable_removed': bool, 'taskbar_and_notification_area_usable': bool},
    'mixed_dpi_high_refresh': {'physical_displays': bool, 'first_scale_percent': int, 'second_scale_percent': int,
                               'first_hz': float, 'second_hz': float, 'correct_click_targets_on_both': bool,
                               'tray_menu_and_text_visible_on_both': bool, 'fullscreen_yielded_and_restored': bool},
    'real_sleep': {'machine_slept_and_woke': bool, 'dock_redraw': bool, 'tray_usable': bool,
                   'countdown_alerts': int, 'repeated_alerts_after_restart': int,
                   'paused_time_preserved': bool},
    'third_party_tray': {'third_party_item_selected': bool, 'application_menu_opened': bool,
                         'escape_restored_focus': bool},
    'wifi': RADIO,
    'classic_bluetooth': {**RADIO, 'classic_devices_only': bool},
}
FORMAT = 'HarborDock.physical-field-sheet.v1'
PENDING, ABSENT, OBSERVED = 'not_tested', 'unavailable', 'observed_on_hardware'


def require(condition, message):
    if not condition:
        raise ValueError(message)


def template(proof):
    version, sha = proof['version'], proof['binary_sha256']
    require(re.fullmatch(r'HarborDesk Dock \d+\.\d+\.\d+(?:-preview\.\d+)?', version)
            and re.fullmatch('[0-9a-f]{64}', sha), 'invalid published candidate identity')
    return {'format': FORMAT, 'candidate': {'version': version, 'expected_sha256': sha},
            'target': dict.fromkeys(['actual_exe_sha256', 'windows_client', 'build', 'architecture', 'observed_on']),
            'checks': {name: {'status': PENDING, 'values': dict.fromkeys(spec)} for name, spec in FIELDS.items()}}


def evaluate(name, values, target):
    yes = lambda *keys: all(values[k] for k in keys)
    if name == 'clean_win11':
        configured = (target['windows_client'] == 'Windows 11' and target['build'] >= 22000
                      and target['architecture'] == 'x64' and values['clean_x64_installation'])
        ok = all(values.values())
    elif name == 'mixed_dpi_high_refresh':
        scales = [values[k + '_scale_percent'] for k in ('first', 'second')]
        rates = [values[k + '_hz'] for k in ('first', 'second')]
        require(all(50 <= s <= 1000 for s in scales) and all(1 <= h <= 2000 for h in rates),
                'invalid physical display measurement')
        configured = values['physical_displays'] and scales[0] != scales[1] and max(rates) > 60
        ok = yes('correct_click_targets_on_both', 'tray_menu_and_text_visible_on_both', 'fullscreen_yielded_and_restored')
    elif name == 'real_sleep':
        configured = values['machine_slept_and_woke']
        ok = (yes('dock_redraw', 'tray_usable', 'paused_time_preserved')
              and values['countdown_alerts'] == 1 and values['repeated_alerts_after_restart'] == 0)
    elif name == 'third_party_tray':
        configured = values['third_party_item_selected']
        ok = yes('application_menu_opened', 'escape_restored_focus')
    else:
        configured = yes('physical_adapter', 'system_settings_checked') and values.get('classic_devices_only', True)
        ok = values['refresh_succeeded'] and values['dock_count'] == values['settings_count']
    if not configured:
        return 'required_conditions_missing'
    return 'observed_pass_for_review' if ok else 'observed_failure'


def review(proof, sheet):
    expected = template(proof)
    require(isinstance(sheet, dict) and set(sheet) == set(expected) and sheet['format'] == FORMAT,
            'not a physical field sheet')
    require(sheet['candidate'] == expected['candidate'], 'wrong candidate')
    target = sheet['target']
    require(type(target) is dict and set(target) == set(expected['target']), 'invalid target fields')
    checks = sheet['checks']
    require(type(checks) is dict and set(checks) == set(FIELDS), 'six separate checks are required')
    results = {}
    for name, fields in FIELDS.items():
        row = checks[name]
        require(type(row) is dict and set(row) == {'status', 'values'}, f'invalid {name} entry')
        vals = row['values']
        require(type(vals) is dict and set(vals) == set(fields), f'invalid {name} measurements')
        status = row['status']
        require(status in (PENDING, ABSENT, OBSERVED), f'invalid {name} status')
        if status != OBSERVED:
            require(all(v is None for v in vals.values()), f'unobserved {name} values must stay null')
            results[name] = status
            continue
        require(target['actual_exe_sha256'] == proof['binary_sha256'], 'measure the extracted EXE on the target')
        require(target['windows_client'] in ('Windows 10', 'Windows 11') and type(target['build']) is int
                and 10240 <= target['build'] <= 99999 and target['architecture'] in ('x64', 'arm64', 'x86'),
                'record the actual Windows client, build and architecture')
        require(type(target['observed_on']) is str and re.fullmatch(r'\d{4}-\d{2}-\d{2}', target['observed_on']),
                'record the actual date as YYYY-MM-DD')
        date.fromisoformat(target['observed_on'])
        for k, t in fields.items():
            v = vals[k]
            if name in ('wifi', 'classic_bluetooth') and ((k == 'dock_count' and vals['refresh_succeeded'] is False)
                    or (k == 'settings_count' and vals['system_settings_checked'] is False)):
                require(v is None, f'leave {name}.{k} null when no live count was obtained')
                continue
            require((t is bool and type(v) is bool) or (t is int and type(v) is int and 0 <= v <= 100000)
                    or (t is float and type(v) in (int, float)), f'missing or invalid {name}.{k}')
        results[name] = evaluate(name, vals, target)
    return {'candidate': expected['candidate'], 'by_check': results}


def load(path):
    return json.loads(path.read_text(encoding='utf-8-sig'))


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('action', choices=('new', 'review'))
    cli.add_argument('published_proof', type=Path)
    cli.add_argument('field_sheet', type=Path)
    args = cli.parse_args()
    try:
        proof = load(args.published_proof)
        if args.action == 'new':
            data = json.dumps(template(proof), indent=2) + '\n'
            with args.field_sheet.open('x', encoding='utf-8') as output:
                output.write(data)
        else:
            print(json.dumps(review(proof, load(args.field_sheet)), indent=2))
    except (ValueError, OSError, TypeError, KeyError) as exc:
        cli.exit(1, f'{exc}\n')


if __name__ == '__main__':
    main()
