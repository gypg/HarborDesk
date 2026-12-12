"""Bounded own-Job/file-output wrapper for external .43 delivery evidence."""
import argparse
import json
from pathlib import Path
import sys
import traceback
from config import Q, NEW_SHA, OLD_SHA, sha, write_json
from owned_controls import Run, session_ok


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('new_output', type=Path)
    p.add_argument('--timeout', type=int, default=300)
    p.add_argument('--native-stage', action='store_true')
    p.add_argument('command', nargs=argparse.REMAINDER)
    a = p.parse_args()
    out = a.new_output.resolve()
    if not out.is_relative_to(Q / 'd43') or out.exists():
        raise ValueError('fresh owned Q/d43 output required')
    out.mkdir()
    command = a.command[1:] if a.command[:1] == ['--'] else a.command
    if not command:
        raise ValueError('actual command required')
    native = {}
    result = dict(schema=1, passed=False, command=command, native=native)
    try:
        with Run(out / 'n', out / 'p', native) as run:
            if a.native_stage:
                (out / 's').mkdir()
                run.env['HARBOR_BATCH_STAGE_DIRECTORY'] = str(out / 's')
            rec, streams = run.capture(Path(command[0]).resolve(strict=True), command[1:], a.timeout)
            result.update(exit_code=rec['exit_code'], natural_exit=rec['natural_exit'], stdout_sha256=sha(out / 'n/process-01.stdout.log'),
                          stderr_sha256=sha(out / 'n/process-01.stderr.log'))
            print(streams[0], end='', flush=True)
            if streams[1]:
                print(streams[1], file=sys.stderr, end='', flush=True)
            run.finish()
        if not session_ok(native):
            raise ValueError('stage cleanup failed')
        result.update(passed=True, forced_cleanup=False, job_active_before_close=0, desktop_closed=True)
    except Exception as error:
        result.update(error_type=type(error).__name__, error=str(error))
        (out / 'failure.local.txt').write_text(traceback.format_exc(), encoding='utf-8')
    result['frozen_product_bytes_preserved'] = sha(Q / 'product43-1/HarborDock.exe') == NEW_SHA and sha(Q / 'product42-1/HarborDock.exe') == OLD_SHA
    result['passed'] = result['passed'] and result['frozen_product_bytes_preserved']
    write_json(out / 'receipt.json', result)
    print(json.dumps({k: v for k, v in result.items() if k != 'native'}, ensure_ascii=False), flush=True)
    return 0 if result['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
