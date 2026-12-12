"""Package and exercise the .35/.33 local trial on both PowerShell hosts."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / 'taskbar34'))
import trial

VERSION = '0.6.0-preview.35'
OLD_VERSION = '0.6.0-preview.33'
OLD_SHA = 'ee9b8b6f1b16c908047230d7da000b361a8399df70bb59dc98363dde1a2379a1'


def sha(data):
    return hashlib.sha256(data).hexdigest()


def members(product, old):
    receipt = json.loads((product / 'verified.json').read_text('utf-8'))
    current, previous = (product / 'HarborDock.exe').read_bytes(), old.read_bytes()
    if not receipt['passed'] or receipt['version'] != 'HarborDesk Dock ' + VERSION:
        raise ValueError('The .35 product has not passed its complete verification.')
    if sha(current) != receipt['exe_sha256'] or sha(previous) != OLD_SHA:
        raise ValueError('Trial executable identity mismatch.')
    notes = ('HarborDock .35 / .33 本机配对试用\r\n\r\n'
        '完整解压后双击 Start-35.cmd 打开 Dock；Taskbar-35.cmd 直达任务栏面板。\r\n'
        '关闭面板和 Dock 后运行 Rollback-33.cmd 回退，再用 Start-35.cmd 返回。\r\n'
        'Check-35.cmd 运行隔离自检。试用配置保存在解压目录的 profile 内。\r\n'
        '.35 修复外观配置的并发读取与替换，包含 .34 的任务栏入口和音乐退出修复。\r\n'
        '试用任务栏面板只读；日常候选保持 .25。\r\n')
    original = trial.members(current, previous, sha(current), OLD_SHA, notes, VERSION,
        evidence={'version': VERSION, 'source_tree': receipt['tree'],
                  'product_verification_sha256': sha((product / 'verified.json').read_bytes()),
                  'workspace': receipt['stages']['workspace'],
                  'doctests': receipt['stages']['doctests']})
    result = {}
    for name, data in original.items():
        if name == 'SHA256SUMS':
            continue
        name = name.replace('34/', '35/').replace('-34.cmd', '-35.cmd')
        if name == 'Start-Trial.ps1':
            data = data.decode('utf-8-sig').replace("'34'", "'35'").encode('utf-8-sig')
        elif name.endswith('.cmd'):
            data = data.replace(b"'34'", b"'35'")
        result[name] = data
    result['SHA256SUMS'] = ''.join(f'{sha(data)}  {name}\n'
        for name, data in sorted(result.items())).encode('utf-8')
    return result


def verify(archive, expected, out):
    out.mkdir(parents=True, exist_ok=False)
    rows = []
    for tag, command in (('WindowsPowerShell51', 'powershell.exe'), ('pwsh', 'pwsh.exe')):
        host = shutil.which(command)
        if not host:
            raise ValueError('Missing PowerShell host: ' + command)
        root = out / ('实际解压 [33-35] & ' + tag)
        root.mkdir()
        with zipfile.ZipFile(archive) as package:
            if set(package.namelist()) != set(expected) or len(package.namelist()) != len(expected):
                raise ValueError('Unexpected trial ZIP members.')
            for name, data in expected.items():
                if package.read(name) != data:
                    raise ValueError('Different trial member: ' + name)
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                with path.open('xb') as stream:
                    stream.write(data)
        script = root / 'Start-Trial.ps1'
        checks = []
        for version, flag, want in (('35', '-VersionOnly', 'HarborDesk Dock ' + VERSION),
                ('35', '-TaskbarCheck', trial.r.MESSAGE),
                ('33', '-VersionOnly', 'HarborDesk Dock ' + OLD_VERSION),
                ('35', '-VersionOnly', 'HarborDesk Dock ' + VERSION)):
            args = trial.shell_args(host, script, root, version, '-VersionOnly')
            args[-1] = args[-1].replace('-VersionOnly', flag)
            process = subprocess.run(args, capture_output=True, timeout=40,
                                     creationflags=subprocess.CREATE_NO_WINDOW)
            if process.returncode or process.stdout.decode('ascii').strip() != want:
                raise ValueError(tag + ' ' + flag + ': ' + process.stderr.decode(errors='replace')[-600:])
            checks.append(want)
        wrapper = subprocess.run(['cmd.exe', '/d', '/c', 'Check-35.cmd'], cwd=root,
            capture_output=True, timeout=40, creationflags=subprocess.CREATE_NO_WINDOW)
        if wrapper.returncode or wrapper.stdout.decode('ascii').strip() != trial.r.MESSAGE:
            raise ValueError('Packaged CMD check failed.')
        path = root / '35/HarborDock.exe'
        path.write_bytes(b'not the registered executable')
        try:
            process = subprocess.run(trial.shell_args(host, script, root, '35', '-VersionOnly'),
                capture_output=True, timeout=25, creationflags=subprocess.CREATE_NO_WINDOW)
            wrapper = subprocess.run(['cmd.exe', '/d', '/c', 'Check-35.cmd'], cwd=root,
                capture_output=True, timeout=25, creationflags=subprocess.CREATE_NO_WINDOW)
            if (process.returncode == 0 or wrapper.returncode == 0
                    or b'unexpected_trial_executable' not in process.stderr
                    or b'unexpected_trial_executable' not in wrapper.stderr):
                raise ValueError('Changed executable was not rejected before launch.')
        finally:
            path.write_bytes(expected['35/HarborDock.exe'])
        after = {path.relative_to(root).as_posix(): path.read_bytes()
                 for path in root.rglob('*') if path.is_file()}
        if after != expected:
            raise ValueError('Trial changed package files outside the self-check.')
        version = subprocess.check_output([host, '-NoLogo', '-NoProfile', '-Command',
            '$PSVersionTable.PSVersion.ToString()'], timeout=20).decode('ascii').strip()
        if (tag == 'WindowsPowerShell51' and not version.startswith('5.1.')) or (
                tag == 'pwsh' and int(version.split('.')[0]) < 7):
            raise ValueError('Unexpected PowerShell version: ' + version)
        rows.append({'host': tag, 'version': version, 'checks': checks,
            'cmd_check_passed': True, 'modified_executable_rejected': True,
            'cmd_propagated_rejection': True, 'all_member_bytes_preserved': True})
    receipt = {'schema': 1, 'kind': 'extracted35_33_dual_host_trial',
        'zip_sha256': sha(archive.read_bytes()), 'zip_bytes': archive.stat().st_size,
        'members': len(expected), 'current_sha256': sha(expected['35/HarborDock.exe']),
        'previous_sha256': OLD_SHA, 'hosts': rows, 'passed': len(rows) == 2}
    with (out / 'verified.json').open('x', encoding='utf-8') as stream:
        json.dump(receipt, stream, ensure_ascii=False, indent=2)
        stream.write('\n')
    print(json.dumps(receipt, ensure_ascii=False))
    return receipt


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('product', type=Path)
    parser.add_argument('old33', type=Path)
    parser.add_argument('new_zip', type=Path)
    parser.add_argument('verification', type=Path)
    args = parser.parse_args()
    contents = members(args.product.resolve(strict=True), args.old33.resolve(strict=True))
    trial.write_zip(contents, args.new_zip)
    verify(args.new_zip, contents, args.verification.resolve())
