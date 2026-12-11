"""Qualify Edge history, Shell documents and opt-in wallpaper against the real .21 rollback."""

import argparse
from pathlib import Path

from qualify_music import suite


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    for key in ('exe', 'previous', 'out'):
        p.add_argument(key, type=Path)
    a = p.parse_args()
    out, old = a.out.resolve(), a.previous.resolve(strict=True)
    extra = {
        'edge_history': ('edge_history_ui_smoke.py', '--previous', old),
        'edge_documents': ('edge_documents_smoke.py', '--snapshot', out / 'documents.png'),
        'wallpaper_panel': ('wallpaper_panel_smoke.py', '--previous', old, '--snapshot', out / 'wallpaper.png'),
    }
    raise SystemExit(0 if suite(a.exe, old, out, previous_has_queue=True, additional=extra)['passed'] else 1)
