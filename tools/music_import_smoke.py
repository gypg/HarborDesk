"""Drive explicit CLI imports and visit the preceding Dock on a private desktop.

The 257-input case uses short count-only tokens and requires the exact product
count error. It must reach --music-add validation even with a deep TEMP path.
Real media cases still use separate absolute Unicode/space-containing paths.
Lume's mpv_process_controller.cpp likewise checks the quoted UTF-16 command
length before CreateProcessW. GlassBoard preserves launch arguments separately
in LaunchInfoService.cs; neither reference has this count-limit smoke contract.
"""

import argparse
import ctypes as c
import json
import os
import subprocess
import tempfile
import uuid
import wave
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from edge_startup_disable_smoke import popup_menu_items
from native_widget_probe import digest, key, read, run_dock, stamp
from p2_actions_smoke import until, window
from p2_frame_probe import post
from upgrade_pins import DEFAULT, SCREEN, _lp, slot_point

QUEUE = Path('HarborDesk/Music/music-queue-v1.json')
SELECTION_ERROR = '--music-add 需要 1 至 256 个本地音频文件路径。'


def command_utf16_units(argv):
    """CreateProcessW's command-line limit includes its terminating NUL."""
    return len(subprocess.list2cmdline([os.fspath(arg) for arg in argv]).encode('utf-16-le')) // 2 + 1


def silence(path, seconds=1):
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), 'wb') as media:
        media.setparams((1, 2, 8000, 0, 'NONE', 'not compressed'))
        media.writeframes(b'\x00\x00' * round(8000 * seconds))
    return path


def profile_env(local):
    return dict(LOCALAPPDATA=str(local), APPDATA=str(local / 'roaming'), PROGRAMDATA=str(local / 'common'))


def import_audio(exe, local, paths, *, success=True, expected_error=None):
    argv = [os.fspath(exe), '--music-add', *(os.fspath(path) for path in paths)]
    units = command_utf16_units(argv)
    assert units <= 32767, f'fixture command line exceeds CreateProcessW limit: {units} UTF-16 units'
    completed = subprocess.run(argv, env=dict(os.environ, **profile_env(local)),
                               capture_output=True, timeout=15, creationflags=subprocess.CREATE_NO_WINDOW)
    assert (completed.returncode == 0) == success, f'unexpected import exit {completed.returncode}'
    if expected_error is not None:
        assert not success and completed.stderr.decode('utf-8').strip() == expected_error, \
            'selection-limit fixture did not reach the exact product count error'
    return completed.stdout.decode('utf-8').strip()


def check_selection_limit(exe, local):
    # Count validation precedes path validation and profile I/O. Relative tokens
    # make this case independent of TEMP depth; a wrong rejection reason fails.
    paths = ['selection-limit.wav'] * 257
    import_audio(exe, local, paths, success=False, expected_error=SELECTION_ERROR)
    return dict(input_count=len(paths), exact_product_error=True,
                command_utf16_units_including_null=command_utf16_units([exe, '--music-add', *paths]))


def music_popup(dock, desk):
    p = w.POINT(*slot_point(dock, DEFAULT, 'music'))
    assert SCREEN(dock, c.byref(p)) and post(dock, 0x007B, dock, _lp((p.x, p.y)))
    popup = until(lambda: window(desk, '#32768'))
    try:
        _, rows = popup_menu_items(popup)
        return {r['id']: r['label'] for r in rows}
    finally:
        key(dock, 0x1B)
        until(lambda: not window(desk, '#32768'))


def check(exe, previous, previous_has_queue=False):
    exe, previous = exe.resolve(strict=True), previous.resolve(strict=True)
    proof = {'exe_sha256': digest(exe), 'previous_sha256': digest(previous)}
    assert proof['exe_sha256'] != proof['previous_sha256']
    with tempfile.TemporaryDirectory(prefix='HarborMusicImport-') as tmp:
        root = Path(tmp).resolve()
        a, b = root / '配置 A', root / 'B'
        first, second = [silence(root / 'media' / album / '同 名.wav') for album in ('甲', '乙')]
        note = root / 'media' / '非音频.txt'
        note.write_text('owned fixture', encoding='utf8')
        original = [stamp(x) for x in (first, second, note)]

        import_audio(exe, a, [], success=False)
        import_audio(exe, a, [note, root / 'missing.mp3'], success=False)
        assert not (a / QUEUE).exists()
        result = import_audio(exe, a, [second, note, second, 'relative.wav', first])
        assert result == '新增 2 首，已在队列 1 首，其他跳过 2 项。', result
        queue = read(a / QUEUE)
        ids = [t['id'] for t in queue['tracks']]
        assert len(ids) == len(set(ids)) == 2 and all(uuid.UUID(i).version == 4 for i in ids)
        assert queue['cursor'] == ids[0]
        assert all(os.path.samefile(t['path'], p) for t, p in zip(queue['tracks'], [second, first], strict=True))
        saved = stamp(a / QUEUE)
        assert import_audio(exe, a, [first, second]) == '新增 0 首，已在队列 2 首，其他跳过 0 项。'
        selection_limit = check_selection_limit(exe, a)
        import_audio(exe, b, [first])
        assert stamp(a / QUEUE) == saved and read(b / QUEUE)['tracks'][0]['id'] not in ids

        def legacy(dock, desk):
            choices = music_popup(dock, desk)
            if previous_has_queue:
                assert choices.get(201) == '打开本地音乐队列' and choices.get(207) == '打开音乐文件夹', choices
            else:
                assert choices.get(201) == '打开音乐文件夹' and 207 not in choices, choices

        with patch.dict(os.environ, profile_env(a)):
            run_dock(previous, a, legacy)
        assert stamp(a / QUEUE) == saved
        import_audio(exe, a, [first])
        assert stamp(a / QUEUE) == saved and [stamp(x) for x in (first, second, note)] == original

        damaged = root / 'future'
        side = damaged / QUEUE
        side.parent.mkdir(parents=True)
        for raw in (b'{damaged', b'{"version":2,"tracks":[],"cursor":null}'):
            side.write_bytes(raw)
            before = stamp(side)
            import_audio(exe, damaged, [second], success=False)
            assert stamp(side) == before
    return dict(proof, selected_in_order=2, distinct_same_names=2, profiles=2,
                duplicate_only_no_rewrite=True, invalid_selection_no_configuration=True,
                bounded_cli=True, selection_limit=selection_limit, damaged_and_future_preserved=True,
                previous_has_queue=previous_has_queue, previous_music_folder_menu_observed=True, adjacent_queue_roundtrip=True,
                media_unchanged=True)


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('exe', type=Path)
    cli.add_argument('--previous', required=True, type=Path)
    cli.add_argument('--previous-has-queue', action='store_true')
    args = cli.parse_args()
    print(json.dumps(check(args.exe, args.previous, args.previous_has_queue), indent=2))
