"""Run native local-audio and adjacent rollback checks alongside the .20 regression suite."""

import argparse
from pathlib import Path

from qualify_subtasks import suite


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('exe', 'previous', 'out'):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    previous, out = args.previous.resolve(strict=True), args.out.resolve()
    extra = {
        'music_import': ('music_import_smoke.py', '--previous', previous),
        'music_scroll': ('music_scroll_smoke.py',),
        'music_panel': ('music_panel_smoke.py', '--previous', previous, '--snapshot', out / 'music.png'),
    }
    raise SystemExit(0 if suite(args.exe, previous, out, additional=extra)['passed'] else 1)
