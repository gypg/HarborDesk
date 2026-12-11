"""Observe the update button against a real, independently retrieved candidate catalog."""
import argparse
import hashlib
import json
import shutil
import subprocess
import sys
from pathlib import Path

from build_update_catalog import order
from record_portable_delivery import require, sha


URL = 'https://raw.githubusercontent.com/gypg/HarborDesk/feature/night9-edge-search/docs/update-catalog.json'
FLAGS = ('private_desktops','injected_hidden_ui_passed','rollback_update_menu_absent','profile_sentinel_preserved','binaries_unchanged','passed')


def checked_commands(proof):
    commands = (
        ('candidate_version', '--version', 'HarborDesk Dock 0.6.0-preview.26'),
        ('previous_version', '--version', 'HarborDesk Dock 0.6.0-preview.25'),
        ('candidate_hidden_self_check', '--updates-check',
         'PASS hidden update panel: explicit check, version offers, failure recovery and close'),
    )
    rows = proof.get('cli_checks')
    require(type(rows) is list and len(rows) == len(commands), 'missing native update command evidence')
    summary = {}
    for row, (stage, arg, text) in zip(rows, commands):
        expected = text.encode('utf8')
        require(row.get('stage') == stage and row.get('argument') == arg and row.get('desktop') == 'private_unactivated'
                and row.get('startup') == 'SW_HIDE' and type(row.get('exit_code')) is int and row['exit_code'] == 0
                and row.get('stdout_bytes') == len(expected) and row.get('stdout_sha256') == hashlib.sha256(expected).hexdigest()
                and type(row.get('stderr_bytes')) is int and row['stderr_bytes'] == 0
                and row.get('stderr_sha256') == hashlib.sha256(b'').hexdigest(), 'incorrect native update command: ' + stage)
        for snapshot in ('profile_before', 'profile_after'):
            p = row.get(snapshot) or {}
            require(p.get('directory_exists') is True and p.get('harbordesk_exists') is False,
                    'update probe touched the profile: ' + stage)
        summary[stage] = {'argument': arg, 'text': text, 'exit_code': 0}
    return summary


def validate(proof, binary, old, *, expected=None):
    require(proof['exe_sha256'] == binary and proof['previous_sha256'] == old and binary != old
            and proof['candidate_version'] == '0.6.0-preview.26' and proof['previous_version'] == '0.6.0-preview.25'
            and all(proof[k] is True for k in FLAGS) and proof['menu_command'] == 165 and proof['new_panel_processes'] == 2,
            'incomplete update panel / rollback observations')
    safe = {k:proof[k] for k in (*FLAGS,'exe_sha256','previous_sha256','candidate_version','previous_version','menu_command','new_panel_processes')}
    safe['private_cli'] = checked_commands(proof)
    observed = proof['live_catalog']
    if expected is None:
        require(observed is None, 'offline test must not issue a request')
    else:
        old_key, new_key = order(proof['candidate_version']), order(expected['version'])
        relation = 'older' if new_key < old_key else 'same' if new_key == old_key else 'newer'
        require(isinstance(observed,dict) and observed.get('relation') == relation and
                observed.get('independently_observed_catalog_version') == expected['version'] and
                observed.get('shell_launch_requested') is False and type(observed.get('archive_links_enabled')) is list
                and len(observed['archive_links_enabled']) == 3
                and all(flag is (relation == 'newer') for flag in observed['archive_links_enabled']),
                'observed result does not match the independently fetched channel')
        safe['live_catalog'] = dict(endpoint=URL, independently_observed_catalog_version=expected['version'],
                                    artifact_commit=expected['artifact_commit'],relation=relation,
                                    archive_links_enabled=relation=='newer', shell_launch_requested=False)
    return safe


def evidence(folder,binary,old):
    measured=json.loads((folder/'result.json').read_bytes())
    catalog=(folder/'catalog.json').read_bytes()
    entry=json.loads(catalog)
    from build_update_catalog import ROOT, catalog as released_catalog
    number=order(entry['version'])[-1]
    receipt=json.loads((ROOT/'docs/validation'/f'portable-{number}.json').read_bytes())
    require(entry == released_catalog(entry['version'],receipt), 'live catalog does not identify the accepted public ZIPs')
    safe=validate(measured,binary,old,expected=entry)
    safe['catalog_sha256']=hashlib.sha256(catalog).hexdigest()
    return safe


def run(exe,previous,out,expected):
    out.mkdir(parents=True,exist_ok=False)
    local=out/'catalog.json'
    curl=shutil.which('curl.exe') or shutil.which('curl')
    require(curl,'curl required for independent channel observation')
    subprocess.run([curl,'-q','--fail','--silent','--show-error','--proto','=https','--max-filesize','4096',
                    '--connect-timeout','10','--max-time','40','--retry','2','--retry-all-errors',
                    '--output',str(local),URL],check=True,timeout=130)
    require(local.read_bytes()==expected.read_bytes(), 'live catalog bytes differ from supplied release record')
    with (out/'result.json').open('xb') as output,(out/'run.err').open('xb') as errors:
        subprocess.run([sys.executable,'-B','-X','utf8',Path(__file__).with_name('update_panel_smoke.py'),exe,
                        '--previous',previous,'--live-catalog',local],stdout=output,stderr=errors,check=True,timeout=110)
    return evidence(out,sha(exe),sha(previous))


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for key in ('exe','previous','new_directory','expected_catalog'):
        p.add_argument(key,type=Path)
    a=p.parse_args();print(json.dumps(run(a.exe,a.previous,a.new_directory,a.expected_catalog),indent=2))
