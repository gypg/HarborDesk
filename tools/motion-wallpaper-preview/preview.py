"""Build the independent preview; --qa uses only a never-activated desktop."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import os

HERE = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--qa', action='store_true', help='Use only the generated AVI on a private desktop.')
    parser.add_argument('--label', default='acceptance-1', help='New receipt directory under --out.')
    args = parser.parse_args()
    if os.name != 'nt' or sys.maxsize <= 2**32:
        parser.error('Use Windows x64 and 64-bit Python.')
    if not args.label or any(c not in 'abcdefghijklmnopqrstuvwxyz0123456789-' for c in args.label):
        parser.error('--label must contain lowercase letters, digits, and hyphens.')
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    run = out / args.label
    if args.qa and run.exists():
        parser.error('QA label exists; select a new --label to preserve the receipt.')
    target = out / 'target'
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_BUILD_JOBS='2')
    command = ['cargo', 'build', '--offline', '--locked', '--manifest-path', str(HERE / 'Cargo.toml'), '-j2']
    if args.qa:
        run.mkdir()
        with (run / 'build.log').open('xb') as log:
            result = subprocess.run(command, env=env, stdout=log, stderr=log)
        if result.returncode:
            return result.returncode
    else:
        subprocess.run(command, env=env, check=True)
    exe = target / 'debug/harbor-motion-preview.exe'
    if not args.qa:
        # Interactive launch is always a developer action; the program opens with no media selected.
        return subprocess.run([str(exe)], cwd=HERE).returncode
    from private_desktop import run as private_run
    fixture = run / 'synthetic-colors.avi'
    shutil.copyfile(HERE / 'fixtures/synthetic-colors.avi', fixture)
    check = run / 'preview-checks.json'
    started = datetime.now(timezone.utc).isoformat()
    result = private_run(HERE, target, run, 60, [exe, '--qa', fixture, check])
    acceptance = json.loads(check.read_text('utf-8')) if check.exists() else {
        'passed': False, 'failure': 'Preview exited without an acceptance receipt.'}
    sha = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()
    receipt = {
        'schema': 1, 'scope': 'local_video_window_preview', 'started_utc': started,
        'finished_utc': datetime.now(timezone.utc).isoformat(),
        'reused_modules': ['harbor-moments-media', 'harbor-moments-playback'],
        'fixture_sha256': sha(fixture), 'executable_sha256': sha(exe),
        'source_sha256': sha(HERE / 'src/main.rs'), 'lock_sha256': sha(HERE / 'Cargo.lock'),
        **result, 'acceptance': acceptance,
        'passed': bool(result['test_command_passed'] and result['isolation_checks_passed'] and acceptance['passed']),
    }
    with (run / 'receipt.json').open('x', encoding='utf-8') as stream:
        json.dump(receipt, stream, ensure_ascii=False, indent=2)
        stream.write('\n')
    print(json.dumps(receipt, ensure_ascii=False), flush=True)
    return 0 if receipt['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
