"""Run native local-audio and adjacent rollback checks alongside the .20 regression suite."""

import argparse
from pathlib import Path

from qualify_subtasks import suite as subtasks_suite


def suite(exe, previous, out, *, previous_has_queue=False, additional=None):
    previous, out = previous.resolve(strict=True), out.resolve()
    flags = ('--previous-has-queue',) if previous_has_queue else ()
    extra = {
        'music_import': ('music_import_smoke.py', '--previous', previous, *flags),
        'music_scroll': ('music_scroll_smoke.py',),
        'music_panel': ('music_panel_smoke.py', '--previous', previous, '--snapshot', out / 'music.png', *flags),
    }
    if extra.keys() & (additional or {}).keys():
        raise ValueError('cannot replace a music case')
    return subtasks_suite(exe, previous, out, additional={**extra, **(additional or {})})


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('exe', 'previous', 'out'):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    raise SystemExit(0 if suite(args.exe, args.previous, args.out)['passed'] else 1)
