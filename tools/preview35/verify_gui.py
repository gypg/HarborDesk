"""Verify four extracted .35/.33 CMD launches and their owned native windows."""
import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import sys
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / 'taskbar34-qa'))
from native import Run, DOCK, TASKBAR, IN_JOB, process_details, need, s
from driver import verify_menu, taskbar_snapshot


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def inspect(session, pid):
    handle = s.OPEN_PROCESS(0x101000, False, pid)
    need(handle, 'missing launcher process')
    try:
        inside = w.BOOL()
        need(IN_JOB(handle, session.desk.job, c.byref(inside)) and inside.value,
             'ancestor not in owned Job')
        path, length = c.create_unicode_buffer(32768), w.DWORD(32768)
        need(s.PROCESS_IMAGE(handle, 0, path, c.byref(length)), 'missing ancestor image')
        parent, _ = process_details(handle)
        return parent, Path(path.value)
    finally:
        s.release(handle)


def verify(archive, proof_file, out):
    proof = json.loads(proof_file.read_text('utf-8'))
    need(proof['passed'] and digest(archive) == proof['zip_sha256'], 'unverified trial ZIP')
    out.mkdir(parents=True, exist_ok=False)
    root = out / '实际解压 [33-35] & launchers'
    root.mkdir()
    with zipfile.ZipFile(archive) as package:
        names = package.namelist()
        expected = {'33/HarborDock.exe', '35/HarborDock.exe', 'Start-Trial.ps1', 'Start-35.cmd',
            'Rollback-33.cmd', 'Check-35.cmd', 'Taskbar-35.cmd', 'README.txt', 'SHA256SUMS',
            'evidence.json', *{'profile/' + part + '/.keep'
                for part in ('local', 'roaming', 'home', 'common', 'temp')}}
        need(len(names) == len(set(names)) == proof['members'] and set(names) == expected,
             'unexpected ZIP member')
        package.extractall(root)
    before = {name: digest(root / name) for name in names}
    need(before['33/HarborDock.exe'] == proof['previous_sha256']
         and before['35/HarborDock.exe'] == proof['current_sha256'], 'wrong extracted programs')
    ps = Path(os.environ['SystemRoot']) / 'System32/WindowsPowerShell/v1.0/powershell.exe'
    cmd = Path(os.environ['SystemRoot']) / 'System32/cmd.exe'
    specs = [('Taskbar-35.cmd', '35', '--taskbar'), ('Start-35.cmd', '35', '--windowed'),
             ('Rollback-33.cmd', '33', '--windowed'), ('Start-35.cmd', '35', '--windowed')]
    rows = []
    for index, (launcher, version, flag) in enumerate(specs):
        native = {}
        with Run(out / ('native-' + str(index)), out / 'observer-profile', native) as session:
            session.env['HARBOR_TRIAL_QA_DIRECTORY'] = str(root)
            process, _ = session.spawn(ps, ['-NoProfile', '-NonInteractive', '-Command',
                'Set-Location -LiteralPath $env:HARBOR_TRIAL_QA_DIRECTORY; '
                '& $env:ComSpec /d /c ' + launcher + '; exit $LASTEXITCODE'])
            hwnd = session.window(TASKBAR if flag == '--taskbar' else DOCK, timeout=20)
            parent, product = inspect(session, s.pid(hwnd))
            shell_pid, inner = inspect(session, parent)
            outer, command = inspect(session, shell_pid)
            need(outer == process.pid and command.samefile(cmd) and inner.samefile(ps)
                 and product.samefile(root / version / 'HarborDock.exe'), 'wrong launcher lineage')
            session.adopt(hwnd, root / version / 'HarborDock.exe', parent, flag)
            if flag == '--taskbar':
                need(not taskbar_snapshot(session, hwnd)['contract_failures'], 'wrong taskbar panel')
                session.close(hwnd, via='button', close_id=7607)
            else:
                _, menu = session.menu(hwnd)
                verify_menu(menu, old=version == '33')
                session.close(hwnd)
            session.finish_process(process.pid)
            session.finish()
        need(native['input_desktop_unchanged'] and not native['forced_cleanup']
             and native['desktop_handle_released'], 'unclean extracted launcher exit')
        rows.append({'cmd': launcher, 'version': version, 'product_arguments': [flag],
            'system_cmd_and_powershell_lineage': True, 'actual_panel_or_menu_verified': True,
            'wrapper_and_product_exit0': True, 'job_empty': True})
    after = {path.relative_to(root).as_posix(): digest(path)
             for path in root.rglob('*') if path.is_file()}
    need(all(after.get(name) == value for name, value in before.items())
         and all(name.startswith('profile/') for name in after.keys() - before.keys()),
         'trial package file changed')
    result = {'schema': 1, 'kind': 'extracted35_33_gui_launchers',
        'zip_sha256': proof['zip_sha256'], 'current_sha256': proof['current_sha256'],
        'previous_sha256': proof['previous_sha256'], 'launches': rows,
        'physical_input_desktop_unchanged': True, 'all_package_bytes_preserved': True,
        'additional_trial_profile_files': len(after) - len(before), 'real_system_buttons_clicked': 0}
    with (out / 'verified.json').open('x', encoding='utf-8') as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)
        stream.write('\n')
    print(json.dumps(result, ensure_ascii=False))
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('zip', type=Path)
    parser.add_argument('proof', type=Path)
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    verify(args.zip.resolve(strict=True), args.proof.resolve(strict=True), args.out.resolve())
