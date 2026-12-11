"""Qualify the music surface and media session against the actual adjacent desktop release."""

import argparse
from pathlib import Path

from qualify_desktop import suite


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    for key in ('exe', 'previous', 'out'):
        p.add_argument(key, type=Path)
    a = p.parse_args()
    old, out = a.previous.resolve(strict=True), a.out.resolve()
    cases = {
        'music_lyrics': ('music_lyrics_ui_smoke.py', '--previous', old, '--snapshot', out / 'lyrics.png'),
        'music_transport': ('music_transport_smoke.py',),
    }
    raise SystemExit(0 if suite(a.exe, old, out, previous_has_desktop=True, additional=cases)['passed'] else 1)
