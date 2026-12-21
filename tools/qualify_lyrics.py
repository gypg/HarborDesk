"""Qualify native lyrics with an explicit adjacent rollback contract."""

import argparse
from pathlib import Path

from qualify_desktop import suite as desktop_suite


def suite(exe, previous, out, *, previous_has_lyrics=False, additional=None):
    """Run the inherited desktop checklist and lyrics-specific regression.

    The default remains the .23 -> .22 contract: music_lyrics_ui_smoke.py
    requires preview.22 and rejects a rollback that exposes native ID 5813.
    --previous-has-lyrics explicitly selects .24 -> .23 and adds the appearance
    startup-preference rollback to the inherited checklist.
    """
    old, out = previous.resolve(strict=True), out.resolve()
    version_args = ('--previous-has-lyrics',) if previous_has_lyrics else ()
    cases = {
        'music_lyrics': ('music_lyrics_ui_smoke.py', '--previous', old, *version_args,
                         '--snapshot', out / 'lyrics.png'),
        'music_transport': ('music_transport_smoke.py',),
    }
    if previous_has_lyrics:
        cases['dock_appearance'] = ('dock_appearance_smoke.py', '--previous', old,
                                    '--report', out / 'dock-appearance-proof.json')
    if cases.keys() & (additional or {}).keys():
        raise ValueError('cannot replace lyrics qualification cases')
    return desktop_suite(exe, old, out, previous_has_desktop=True,
                         additional={**cases, **(additional or {})})


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('exe', 'previous', 'out'):
        parser.add_argument(name, type=Path)
    parser.add_argument('--previous-has-lyrics', action='store_true',
                        help='select the .24 -> .23 contract; default remains .23 -> .22 with strict 5813 absence')
    args = parser.parse_args()
    raise SystemExit(0 if suite(args.exe, args.previous, args.out,
                                previous_has_lyrics=args.previous_has_lyrics)['passed'] else 1)
