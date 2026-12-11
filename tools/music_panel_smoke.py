"""Exercise the actual Dock music button, decoder lifecycle, profile isolation and adjacent rollback."""

import argparse
import ctypes as c
import json
import msvcrt
import os
import tempfile
import time
from pathlib import Path
from ctypes import wintypes as w
from unittest.mock import patch

from field_weather_restart import caption, message, row
from music_import_smoke import QUEUE, import_audio, music_popup, profile_env, silence
from native_widget_probe import click, control, digest, from_edge_panel, from_menu, opened, photograph, read, run_dock, stamp
from p1_window_smoke import K, bind
from p2_actions_smoke import until
from todo_placement_smoke import via_cli
from upgrade_pins import DEFAULT, _lp, slot_point


CLASS, MENU = 'HarborDesk.MusicPanel.v1', 162
LIST, REFRESH, ADD, REMOVE, PLAY, PAUSE, PREVIOUS, NEXT, STATUS, NOW_PLAYING = range(5801, 5811)


def observe_cursor(path):
    # Never block the application's atomic replacement by holding a read handle without DELETE sharing.
    open_shared = bind(K, 'CreateFileW', w.HANDLE, w.LPCWSTR, w.DWORD, w.DWORD, c.c_void_p, w.DWORD, w.DWORD, w.HANDLE)
    handle = open_shared(str(path), 0x80000000, 7, None, 3, 0x80, None)
    if handle == c.c_void_p(-1).value:
        code = c.get_last_error()
        if code in (5, 32, 33):
            return None  # the bounded wait will sample again
        raise c.WinError(code)
    with os.fdopen(msvcrt.open_osfhandle(handle, os.O_RDONLY | os.O_BINARY), 'rb') as stream:
        return json.load(stream)['cursor']


def check(exe, previous, snapshot=None, previous_has_queue=False):
    exe, previous = exe.resolve(strict=True), previous.resolve(strict=True)
    proof = {'exe_sha256': digest(exe), 'previous_sha256': digest(previous)}
    assert proof['exe_sha256'] != proof['previous_sha256']
    with tempfile.TemporaryDirectory(prefix='HarborMusicPanel-') as tmp:
        root = Path(tmp).resolve()
        a, b = root / 'profile A', root / '配置 B'
        bad = root / 'bad.wav'
        bad.write_bytes(b'owned non-audio fixture')
        short = silence(root / '甲' / '同名静音.wav', 3)
        long = silence(root / '乙' / '同名静音.wav', 24)
        later = silence(root / '更多' / '第四首.wav', 2)
        media = [bad, short, long, later]
        original = [stamp(p) for p in media]
        import_audio(exe, a, [bad, short, long])
        import_audio(exe, b, [bad])
        ids = [item['id'] for item in read(a / QUEUE)['tracks']]
        cursor = lambda: observe_cursor(a / QUEUE)

        def exercise(dock, desk):
            choices = music_popup(dock, desk)
            assert choices.get(201) == '打开本地音乐队列' and choices.get(207) == '打开音乐文件夹', choices

            def slot_click():
                pt = _lp(slot_point(dock, DEFAULT, 'music'))
                message(dock, 0x201, 1, pt)
                message(dock, 0x202, 0, pt)

            with opened(desk, CLASS, slot_click) as (h, pid):
                listing, state = control(h, LIST), control(h, STATUS)
                count = lambda: message(listing, 0x18B)
                assert count() == 3 and cursor() == ids[0]
                labels = [row(listing, i) for i in range(3)]
                assert labels[1] != labels[2] and all('同名静音' in v for v in labels[1:]), labels
                click(control(h, PLAY))
                until(lambda: cursor() == ids[1] and '正在播放' in caption(state))
                click(control(h, PAUSE))
                until(lambda: '已暂停' in caption(state))
                at_pause = stamp(a / QUEUE)
                time.sleep(3.2)
                assert stamp(a / QUEUE) == at_pause and '已暂停' in caption(state)
                click(control(h, PAUSE))
                until(lambda: cursor() == ids[2] and '正在播放' in caption(state))
                click(control(h, PAUSE))
                until(lambda: '已暂停' in caption(state))
                assert caption(control(h, 5812)) == '当前曲目：' and caption(control(h, NOW_PLAYING)) == labels[2]
                if snapshot:
                    proof['paused_window_px'] = photograph(desk, h, snapshot)

                with via_cli(exe, desk, b, ('--music',), CLASS) as (other, pid2):
                    assert pid != pid2 and message(control(other, LIST), 0x18B) == 1
                    click(control(other, PLAY))
                    text = until(lambda: (s if ('尝试完毕' in s or '没有可播放' in s or '没有其他未尝试' in s) else None)
                                 if (s := caption(control(other, STATUS))) else None)
                    b_stamp = stamp(b / QUEUE)
                    time.sleep(1)
                    assert caption(control(other, STATUS)) == text and stamp(b / QUEUE) == b_stamp
                    assert cursor() == ids[2] and '已暂停' in caption(state)

                import_audio(exe, a, [later])
                click(control(h, REFRESH))
                until(lambda: count() == 4)
                click(control(h, PREVIOUS))
                until(lambda: cursor() == ids[1] and '正在播放' in caption(state))
                click(control(h, NEXT))
                until(lambda: cursor() == ids[2] and '正在播放' in caption(state))
                click(control(h, REMOVE))
                until(lambda: count() == 3)
                assert ids[2] not in [item['id'] for item in read(a / QUEUE)['tracks']]
            assert [stamp(p) for p in media] == original

        with patch.dict(os.environ, profile_env(a)):
            run_dock(exe, a, exercise)
            saved = stamp(a / QUEUE)

            def legacy(dock, desk):
                choices = music_popup(dock, desk)
                if previous_has_queue:
                    assert choices.get(201) == '打开本地音乐队列' and choices.get(207) == '打开音乐文件夹'
                    with from_menu(dock, desk, MENU, CLASS) as (h, _):
                        assert message(control(h, LIST), 0x18B) == 3
                        assert caption(control(h, NOW_PLAYING)) == '暂无播放'
                else:
                    assert choices.get(201) == '打开音乐文件夹'

            run_dock(previous, a, legacy)
            assert stamp(a / QUEUE) == saved

            def reopened(dock, desk):
                with from_menu(dock, desk, MENU, CLASS) as (h, _):
                    assert message(control(h, LIST), 0x18B) == 3
                    index = message(control(h, LIST), 0x188)
                    queue = read(a / QUEUE)
                    assert 0 <= index < 3 and queue['tracks'][index]['id'] == queue['cursor']
                message(dock, 0x100, 0x77, 1)  # F8
                with from_edge_panel(dock, desk, MENU, CLASS) as (h, _):
                    assert message(control(h, LIST), 0x18B) == 3

            run_dock(exe, a, reopened)
            assert stamp(a / QUEUE) == saved
        # The test owns these files. An outstanding non-delete-sharing decoder handle breaks rename.
        for p, expected in zip(media, original, strict=True):
            changed = p.with_suffix('.closed')
            p.rename(changed)
            changed.rename(p)
            assert stamp(p) == expected
        proof.update(dock_primary_click=True, folder_context_retained=True, menu_and_edge_routes=True,
                     profiles=2, namesakes_distinguishable=True, bad_file_skipped=True,
                     all_bad_queue_stopped=True, pause_across_track_duration=True, natural_next=True,
                     external_add_refresh=True, next_and_previous=True, remove_preserved_media=True,
                     shutdown_released_files=True, previous_has_queue=previous_has_queue, adjacent_rollback_preserved_queue=True)
    return proof


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('exe', type=Path)
    cli.add_argument('--previous', required=True, type=Path)
    cli.add_argument('--snapshot', type=Path)
    cli.add_argument('--previous-has-queue', action='store_true')
    args = cli.parse_args()
    print(json.dumps(check(args.exe, args.previous, args.snapshot, args.previous_has_queue), indent=2))
