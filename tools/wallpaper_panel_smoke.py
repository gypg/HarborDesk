"""Visit the real wallpaper window without applying a wallpaper. Use independent profiles and the actual rollback EXE."""

import argparse
import json
import os
import tempfile
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from field_weather_restart import caption, message
from music_import_smoke import profile_env
from native_widget_probe import (ITEM_COUNT, control, digest, from_edge_panel, from_menu, get_menu,
                                 get_menu_item_id, get_submenu, photograph, run_dock, stamp)
from p1_window_smoke import U, bind
from todo_placement_smoke import via_cli

MENU, CLASS = 163, 'HarborDesk.WallpaperPanel.v1'
STATUS, IMAGE, CHOOSE, APPLY, RESTORE, CLOSE = range(5901, 5907)
JOURNAL = Path('HarborDesk/WallpaperPanel/wallpaper-wal-v1.json')
enabled = bind(U, 'IsWindowEnabled', w.BOOL, w.HWND)


def check(exe, previous, shot=None, previous_has_wallpaper=False):
    exe, previous = exe.resolve(strict=True), previous.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix='HarborStaticWallpaper-') as tmp:
        root = Path(tmp).resolve()
        a, b = root / 'fresh', root / 'future'
        journal = b / JOURNAL
        journal.parent.mkdir(parents=True)
        journal.write_bytes(b'{"version":999,"owned_test":"keep me"}')
        original = stamp(journal)

        def fresh(h):
            assert '选择本机图片' in caption(control(h, STATUS))
            assert enabled(control(h, CHOOSE)) and enabled(control(h, CLOSE))
            assert not enabled(control(h, APPLY)) and not enabled(control(h, RESTORE))

        def exercise(dock, desk):
            with from_menu(dock, desk, MENU, CLASS) as (h, pid):
                fresh(h)
                with via_cli(exe, desk, b, ('--wallpaper',), CLASS) as (other, pid2):
                    assert pid2 != pid and '损坏或版本较新' in caption(control(other, STATUS))
                    assert not any(enabled(control(other, ident)) for ident in (CHOOSE, APPLY, RESTORE))
                    assert enabled(control(other, CLOSE)) and stamp(journal) == original
                if shot:
                    photograph(desk, h, shot)
            message(dock, 0x100, 0x77, 1)  # F8, edge mode
            with from_edge_panel(dock, desk, MENU, CLASS) as (edge, _):
                fresh(edge)

        def old(dock, desk):
            menu = get_submenu(get_menu(dock), 2)
            ids = [get_menu_item_id(menu, i) for i in range(ITEM_COUNT(menu))]
            assert 162 in ids and (MENU in ids) == previous_has_wallpaper, ids
            if previous_has_wallpaper:
                with from_menu(dock, desk, MENU, CLASS) as (h, _):
                    assert '损坏或版本较新' in caption(control(h, STATUS))
                    assert not any(enabled(control(h, ident)) for ident in (CHOOSE, APPLY, RESTORE))

        with patch.dict(os.environ, profile_env(a)):
            run_dock(exe, a, exercise)
            run_dock(previous, b, old)
            assert not (a / JOURNAL).exists() and stamp(journal) == original
        return dict(exe_sha256=digest(exe), previous_sha256=digest(previous),
                    normal_menu_and_edge_popup=True, two_simultaneous_profiles=True,
                    future_journal_preserved=True, old_version_preserved_journal=True,
                    fresh_profile_no_journal=True, apply_or_restore_requested=False,
                    previous_has_wallpaper=previous_has_wallpaper)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('exe', type=Path)
    p.add_argument('--previous', type=Path, required=True)
    p.add_argument('--snapshot', type=Path)
    p.add_argument('--previous-has-wallpaper', action='store_true')
    a = p.parse_args()
    print(json.dumps(check(a.exe, a.previous, a.snapshot, a.previous_has_wallpaper), indent=2))
