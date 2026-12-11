"""Qualify Edge history, Shell documents and opt-in wallpaper against the real .21 rollback."""

import argparse
from pathlib import Path

from qualify_music import suite as music_suite


def suite(exe, previous, out, *, previous_has_desktop=False, previous_edge_menu=None,
          candidate_edge_menu=None, additional=None):
    out, old = out.resolve(), previous.resolve(strict=True)
    if candidate_edge_menu is not None and previous_edge_menu is None:
        raise ValueError('candidate_edge_menu requires an explicit previous_edge_menu')
    history = (('--previous-edge-menu', previous_edge_menu) if previous_edge_menu is not None
               else ('--previous-has-history',) if previous_has_desktop else ())
    wallpaper = ('--previous-has-wallpaper',) if previous_has_desktop else ()
    candidate = ('--candidate-edge-menu', candidate_edge_menu) if candidate_edge_menu is not None else ()
    extra = {
        'edge_history': (('edge_history_ui_smoke.py' if previous_edge_menu is not None else 'edge_history_legacy_pair.py'),
                         '--previous', old, *candidate, *history),
        'edge_documents': ('edge_documents_smoke.py', '--snapshot', out / 'documents.png'),
        'wallpaper_panel': ('wallpaper_panel_smoke.py', '--previous', old, '--snapshot', out / 'wallpaper.png', *wallpaper),
    }
    if extra.keys() & (additional or {}).keys():
        raise ValueError('cannot replace a desktop case')
    return music_suite(exe, old, out, previous_has_queue=True, additional={**extra, **(additional or {})})


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    for key in ('exe', 'previous', 'out'):
        p.add_argument(key, type=Path)
    a = p.parse_args()
    raise SystemExit(0 if suite(a.exe, a.previous, a.out)['passed'] else 1)
