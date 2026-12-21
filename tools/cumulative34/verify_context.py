"""Read the routing decision from one real .34 EXE; never open a preview or set an AppBar flag."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent/'taskbar34-qa'))
from native import Run


def require(value, why):
    if not value:
        raise ValueError(why)


def identity(path):
    with path.open('rb') as fp:
        return hashlib.file_digest(fp, 'sha256').hexdigest()


def run(exe, expected, out):
    require(re.fullmatch('[0-9a-f]{64}', expected) and identity(exe) == expected, 'wrong .34 executable')
    exe = exe.resolve(strict=True)
    out.mkdir(parents=False, exist_ok=False)
    normal = {k.upper():v for k,v in os.environ.items() if not k.upper().startswith('HARBOR')}
    def read(args, env):
        p = subprocess.run([str(exe), *args], env=env, cwd=out, capture_output=True, timeout=20,
                           creationflags=subprocess.CREATE_NO_WINDOW, check=True)
        require(not p.stderr, 'unexpected diagnostic on stderr')
        return p.stdout.decode('ascii').strip()
    require(read(['--version'], normal) == 'HarborDesk Dock 0.6.0-preview.34', 'wrong version')
    rows = []
    def record(name, actual, want):
        require(actual == want, f'{name}: expected {want}; got {actual}')
        rows.append(dict(case=name, route=actual))
    # Never point a *window* at the real profile. This mode only queries Win32 identity.
    record('active_desktop_normal_profile', read(['--taskbar-context'], normal), 'interactive-profile')
    for key in ('APPDATA', 'LOCALAPPDATA', 'USERPROFILE'):
        redirected = out/('isolated-'+key)
        redirected.mkdir()
        record('active_desktop_redirected_'+key, read(['--taskbar-context'], normal | {key:str(redirected)}), 'read-only-profile')
        require(not list(redirected.iterdir()), 'classification created a profile file')
    record('explicit_read_only', read(['--taskbar-context'], normal | {'HARBORDOCK_TASKBAR_READ_ONLY':'1'}), 'read-only-requested')
    native = {}
    with Run(out/'private-cli', out/'private-profile', native) as private:
        record('private_desktop_isolated_profile', private.cli(exe, ['--taskbar-context'])[0], 'read-only-desktop')
        for key in ('APPDATA','LOCALAPPDATA','USERPROFILE'):
            private.env[key] = normal[key]
        record('private_desktop_normal_profile_names', private.cli(exe, ['--taskbar-context'])[0], 'read-only-desktop')
        private.finish()
    require(native['input_desktop_unchanged'] and not native['forced_cleanup'] and native['desktop_handle_released'], 'private desktop lifecycle failed')
    require(identity(exe) == expected, 'EXE changed')
    proof = dict(scope='read_only_context_command', exe_sha256=expected, cases=rows,
                 private_processes_exit0=len(native['processes']), private_job_empty=True,
                 input_desktop_unchanged=True, real_system_mutation_acceptance='not_tested')
    with (out/'verified.json').open('x',encoding='utf8', newline='\n') as fp:
        fp.write(json.dumps(proof,ensure_ascii=False, indent=2)+'\n')
    print('PASS',len(rows),'routing cases; EXE', expected)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('exe',type=Path); p.add_argument('sha256'); p.add_argument('new_output',type=Path)
    a = p.parse_args(); run(a.exe, a.sha256, a.new_output)
