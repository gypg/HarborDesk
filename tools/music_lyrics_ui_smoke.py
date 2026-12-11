"""Regress native desktop lyrics on private desktops and owned silent media.

Usage: python tools/music_lyrics_ui_smoke.py EXE --previous PREVIEW22_EXE
       [--snapshot NEW.png]
       python tools/music_lyrics_ui_smoke.py EXE --previous PREVIEW23_EXE
       --previous-has-lyrics
       python tools/music_lyrics_ui_smoke.py EXE --previous PREVIEW24_EXE
       --previous-has-lyrics --previous-preview 24

The defaults remain .23 -> .22 and, with --previous-has-lyrics, .24 -> .23.
--previous-preview N requires the actual N+1 -> N pair on the same release
line. For N >= 23, --previous-has-lyrics is required. Explicit pairs emit
version-neutral rollback checks; default pairs also retain their old receipts.

Only a successful run writes JSON to stdout. Each application uses a temporary
profile on an unactivated QA desktop. No keyboard or mouse input is injected
into the user's input desktop. Optional PNG capture targets only the paused
lyrics HWND on that private desktop.
"""

import argparse
import contextlib
import ctypes as c
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

# Reusing the existing probe modules must not create helper files in the tree.
sys.dont_write_bytecode = True

from field_weather_restart import caption, message
from music_import_smoke import QUEUE, import_audio, profile_env, silence
from music_panel_smoke import CLASS, LIST, MENU, NEXT, NOW_PLAYING, PAUSE, PLAY, STATUS, observe_cursor
from native_widget_probe import click, control, digest, from_menu, key, photograph, read, run_dock, stamp
from p1_window_smoke import CB, K, U, bind, enum, getclass, getpid, release, visible
from p2_actions_smoke import until


LYRICS_CLASS = 'HarborDesk.MusicLyricsWindow.v1'
LYRICS_BUTTON = 5813
CURRENT, NEXT_LINE, LYRICS_STATUS, LYRICS_CLOSE = range(6601, 6605)
WM_CLOSE = 0x0010
LB_GETCOUNT, LB_GETCURSEL = 0x018B, 0x0188
CUE_INTERVAL_SECONDS = 4
PAUSE_HOLD_SECONDS = CUE_INTERVAL_SECONDS + 1.2
LINES = ('本地回归 · 第一句', '本地回归 · 第二句', '本地回归 · 第三句', '本地回归 · 第四句')

IS_WINDOW = bind(U, 'IsWindow', w.BOOL, w.HWND)
GET_WINDOW = bind(U, 'GetWindow', w.HWND, w.HWND, w.UINT)
GET_CHILD = bind(U, 'GetDlgItem', w.HWND, w.HWND, c.c_int)
OPEN_EXCLUSIVE = bind(K, 'CreateFileW', w.HANDLE, w.LPCWSTR, w.DWORD, w.DWORD,
                      c.c_void_p, w.DWORD, w.DWORD, w.HANDLE)


def require(condition, invariant):
    if not condition:
        raise AssertionError(invariant)


def lyrics_windows(desk, pid, *, include_hidden=False):
    """Enumerate only this QA desktop and this music process, including owners."""
    result = []

    @CB
    def collect(hwnd, _):
        owner = w.DWORD()
        name = c.create_unicode_buffer(160)
        if (getpid(hwnd, c.byref(owner)) and owner.value == pid
                and getclass(hwnd, name, len(name)) and name.value == LYRICS_CLASS
                and (include_hidden or visible(hwnd))):
            result.append(hwnd)
        return True

    require(enum(desk, collect, 0), 'private desktop enumeration failed')
    return result


def lyric_text(hwnd):
    return tuple(caption(control(hwnd, ident)) for ident in (CURRENT, NEXT_LINE, LYRICS_STATUS))


def expect_text(hwnd, current, following, status):
    expected = (current, following, status)
    until(lambda: lyric_text(hwnd) == expected)
    return expected


def held_for(seconds, invariant):
    """Sample for the full real-time interval, failing on any transient change."""
    start = time.monotonic()
    while True:
        require(invariant(), 'state changed during steady-state interval')
        elapsed = time.monotonic() - start
        if elapsed >= seconds:
            return elapsed
        time.sleep(min(0.08, seconds - elapsed))


def exclusive_read_available(path):
    # ShareMode=0 detects decoder/read handles even if they allow delete sharing.
    handle = OPEN_EXCLUSIVE(str(path), 0x80000000, 0, None, 3, 0x80, None)
    if handle == c.c_void_p(-1).value:
        code = c.get_last_error()
        if code in (5, 32, 33):
            return False
        raise c.WinError(code)
    require(release(handle), 'exclusive fixture handle did not close')
    return True


def version(exe, env=None):
    """Return only the version token; never include process output in evidence."""
    result = subprocess.run([str(exe), '--version'], capture_output=True, timeout=12,
                            env=env, creationflags=subprocess.CREATE_NO_WINDOW)
    require(result.returncode == 0, 'version probe failed')
    found = re.fullmatch(r'HarborDesk Dock (\d+\.\d+\.\d+-preview\.\d+)',
                         result.stdout.decode('utf-8-sig').strip())
    require(found is not None, 'unexpected version response')
    return found.group(1)


def previous_preview_number(*, previous_has_lyrics=False, previous_preview=None):
    if previous_preview is None:
        return 23 if previous_has_lyrics else 22
    require(type(previous_preview) is int and previous_preview >= 22,
            'previous preview must be an integer >= 22')
    require(previous_has_lyrics == (previous_preview >= 23),
            'preview 23 and later require --previous-has-lyrics; preview 22 has no lyrics')
    return previous_preview


def validate_versions(candidate, previous, *, previous_has_lyrics=False, previous_preview=None):
    """Validate both actual version tokens against the explicitly selected pair."""
    expected = previous_preview_number(previous_has_lyrics=previous_has_lyrics,
                                       previous_preview=previous_preview)
    pattern = r'([0-9]+\.[0-9]+\.[0-9]+)-preview\.([0-9]+)'
    current, old = re.fullmatch(pattern, candidate), re.fullmatch(pattern, previous)
    require(current is not None and old is not None, 'unexpected version token')
    require(current.group(1) == old.group(1),
            'candidate and rollback versions are from different release lines')
    require(int(old.group(2)) == expected, f'previous is not preview.{expected}')
    require(int(current.group(2)) == expected + 1,
            f'lyrics rollback mode requires a preview.{expected + 1} candidate')
    return expected + 1, expected


def add_legacy_receipts(proof):
    """Keep default-mode consumers working, using checks observed on the old EXE."""
    # This historical name was emitted by both original default modes.
    proof['previous_22_restored_cursor'] = proof['previous_restored_cursor']
    if proof['previous_has_lyrics']:
        aliases = {
            'preview23_lyrics_empty_state': 'previous_empty_lyrics_open',
            'preview23_owner_shutdown_destroyed_lyrics': 'previous_owner_shutdown_destroyed_lyrics',
            'preview23_lyrics_exit_preserved_queue': 'previous_exit_preserved_queue_bytes_and_metadata',
            'preview23_lyrics_exit_preserved_original_files': 'previous_exit_preserved_original_media_and_lrc',
            'previous_23_5813_present': 'previous_5813_present',
            'previous_23_empty_lyrics_open': 'previous_empty_lyrics_open',
            'previous_23_exit_preserved_queue_bytes_and_metadata': 'previous_exit_preserved_queue_bytes_and_metadata',
            'previous_23_exit_preserved_original_media_and_lrc': 'previous_exit_preserved_original_media_and_lrc',
        }
        proof.update((alias, proof[source]) for alias, source in aliases.items())
    else:
        proof['previous_22_5813_absent'] = proof['previous_5813_absent']


def check(exe, previous, snapshot=None, *, previous_has_lyrics=False, previous_preview=None,
          progress=None):
    """Return path-free evidence or raise. Every launch uses owned profile data."""
    def stage(name):
        if progress is not None:
            progress['stage'] = name

    stage('arguments')
    require(__debug__, 'Python -O disables the shared probes; run without -O')
    previous_preview_number(previous_has_lyrics=previous_has_lyrics, previous_preview=previous_preview)
    exe, previous = Path(exe).resolve(strict=True), Path(previous).resolve(strict=True)
    require(exe.is_file() and previous.is_file(), 'expected two executable files')
    proof = dict(exe_sha256=digest(exe), previous_sha256=digest(previous))
    require(proof['exe_sha256'] != proof['previous_sha256'], 'candidate equals previous build')
    if snapshot is not None:
        snapshot = Path(snapshot).resolve()
        require(not snapshot.exists(), 'snapshot output already exists')

    with tempfile.TemporaryDirectory(prefix='HarborMusicLyricsUI-') as tmp:
        root = Path(tmp).resolve()
        local = root / '隔离 profile'
        transient = root / 'process-temp'
        transient.mkdir()
        sidecar = local / QUEUE
        env = dict(profile_env(local), TEMP=str(transient), TMP=str(transient))

        with patch.dict(os.environ, env):
            stage('versions')
            proof['candidate_version'] = version(exe, env)
            proof['previous_version'] = version(previous, env)
            candidate_number, previous_number = validate_versions(
                proof['candidate_version'], proof['previous_version'],
                previous_has_lyrics=previous_has_lyrics, previous_preview=previous_preview)
            proof.update(candidate_preview=candidate_number, previous_preview=previous_number,
                         adjacent_versions=True, previous_has_lyrics=previous_has_lyrics)
            previous_label = f'preview.{previous_number}'
            stage('fixture_import')
            # Same names in different directories: the second track must not find
            # the first track's sidecar through a directory scan or title lookup.
            first = silence(root / '本地媒体' / '带歌词甲' / '同名静音.wav', 48)
            second = silence(root / '本地媒体' / '无歌词乙' / '同名静音.wav', 32)
            lrc = first.with_suffix('.lrc')
            missing_lrc = second.with_suffix('.lrc')
            lrc.write_text(''.join(f'[00:{i * CUE_INTERVAL_SECONDS:02d}.000]{line}\n'
                                   for i, line in enumerate(LINES)), encoding='utf-8-sig')
            fixtures = (first, second, lrc)
            originals = tuple(stamp(path) for path in fixtures)
            import_audio(exe, local, [first, second])
            initial_queue = read(sidecar)
            require(initial_queue['version'] == 1 and len(initial_queue['tracks']) == 2,
                    'fixture import did not retain the v1 queue')
            ids = [track['id'] for track in initial_queue['tracks']]
            require(initial_queue['cursor'] == ids[0] and len(set(ids)) == 2,
                    'fixture cursor or identities are invalid')
            for item, expected in zip(initial_queue['tracks'], (first, second), strict=True):
                require(os.path.samefile(item['path'], expected), 'fixture import order changed')
            imported = stamp(sidecar)
            handles = []

            def exercise(dock, desk):
                stage('native_music_panel')
                with from_menu(dock, desk, MENU, CLASS) as (music, pid):
                    queue, state = control(music, LIST), control(music, STATUS)
                    button = control(music, LYRICS_BUTTON)
                    require('桌面歌词' in caption(button), '5813 is not the labelled lyrics button')
                    require(message(queue, LB_GETCOUNT) == 2, 'native queue count changed')
                    require(not lyrics_windows(desk, pid, include_hidden=True),
                            'lyrics were created before an explicit user action')

                    stage('manual_idle_open')
                    click(button)
                    lyric = until(lambda: next(iter(lyrics_windows(desk, pid)), 0))
                    handles.append(lyric)
                    require(GET_WINDOW(lyric, 4) == music, 'lyrics owner is not the music panel')
                    expect_text(lyric, '请先播放曲目', '—', '当前曲目没有歌词')
                    key(lyric, 0x1B)
                    until(lambda: not visible(lyric))
                    require(IS_WINDOW(music), 'dismissing lyrics closed the music panel')

                    stage('current_and_next_cues')
                    click(control(music, PLAY))
                    until(lambda: '正在播放' in caption(state))
                    require(not visible(lyric), 'playback implicitly reopened dismissed lyrics')
                    click(button)
                    until(lambda: visible(lyric))
                    expect_text(lyric, LINES[0], LINES[1], '播放中')
                    expect_text(lyric, LINES[1], LINES[2], '播放中')

                    stage('pause_keeps_current_and_next')
                    click(control(music, PAUSE))
                    paused = expect_text(lyric, LINES[1], LINES[2], '已暂停')
                    until(lambda: '已暂停' in caption(state))
                    require(stamp(sidecar) == imported, 'lyrics or pause rewrote the queue')
                    elapsed = held_for(PAUSE_HOLD_SECONDS,
                                       lambda: lyric_text(lyric) == paused and '已暂停' in caption(state))
                    require(stamp(sidecar) == imported, 'paused lyrics rewrote the queue')
                    proof['pause_hold_ms'] = round(elapsed * 1000)
                    proof['cue_interval_ms'] = CUE_INTERVAL_SECONDS * 1000
                    if snapshot is not None:
                        stage('isolated_paused_snapshot')
                        snapshot.parent.mkdir(parents=True, exist_ok=True)
                        proof['paused_window_px'] = photograph(desk, lyric, snapshot)
                        proof['snapshot_sha256'] = digest(snapshot)

                    stage('button_keyboard_and_close')
                    for vk in (0x0D, 0x20):  # Enter and Space through the real host message pump.
                        key(button, vk)
                        until(lambda: not visible(lyric))
                        click(button)
                        until(lambda: visible(lyric))
                        expect_text(lyric, *paused)
                    require(lyrics_windows(desk, pid, include_hidden=True) == [lyric],
                            'toggling lyrics duplicated the native window')
                    click(control(lyric, LYRICS_CLOSE))
                    until(lambda: not visible(lyric))
                    click(button)
                    until(lambda: visible(lyric))
                    expect_text(lyric, *paused)

                    stage('resume_uses_media_clock')
                    click(control(music, PAUSE))
                    expect_text(lyric, LINES[2], LINES[3], '播放中')
                    require(stamp(sidecar) == imported, 'lyric lifecycle rewrote the queue')

                    stage('track_change_closes_lyrics')
                    click(control(music, NEXT))
                    until(lambda: not visible(lyric))
                    until(lambda: observe_cursor(sidecar) == ids[1] and '正在播放' in caption(state))
                    held_for(0.4, lambda: not visible(lyric))
                    changed_queue = read(sidecar)
                    require(changed_queue == dict(initial_queue, cursor=ids[1]),
                            'track navigation changed more than the v1 cursor')

                    stage('explicit_no_lyrics_open')
                    click(button)
                    until(lambda: visible(lyric))
                    expect_text(lyric, '未找到同名 .lrc 歌词', '—', '当前曲目没有歌词')
                    require(not missing_lrc.exists(), 'missing-sidecar state created a file')
                    require('正在播放' in caption(state), 'missing LRC stopped audio playback')
                    held_for(0.4, lambda: visible(lyric) and lyric_text(lyric)[0] == '未找到同名 .lrc 歌词')
                    # Closing the owner while the lyrics surface is still visible
                    # must destroy both the surface and all of its child HWNDs.
                    handles.extend(control(lyric, ident)
                                   for ident in (CURRENT, NEXT_LINE, LYRICS_STATUS, LYRICS_CLOSE))
                    require(caption(control(music, NOW_PLAYING)) != '暂无播放', 'second track is not active')

                stage('owner_shutdown_release')
                require(not lyrics_windows(desk, pid, include_hidden=True), 'owner left a lyrics window behind')
                require(all(not IS_WINDOW(handle) for handle in handles), 'lyrics controls survived owner shutdown')

            run_dock(exe, local, exercise)
            require(tuple(stamp(path) for path in fixtures) == originals, 'candidate changed media or LRC')
            rollback_queue = stamp(sidecar)
            rollback_bytes = sidecar.read_bytes()
            rollback_media = tuple(stamp(path) for path in fixtures)

            def legacy(dock, desk):
                stage(f'real_preview{previous_number}_rollback')
                previous_handles = []
                with from_menu(dock, desk, MENU, CLASS) as (music, pid):
                    queue = control(music, LIST)
                    require(message(queue, LB_GETCOUNT) == 2,
                            f'{previous_label} did not restore both tracks')
                    index = message(queue, LB_GETCURSEL)
                    require(0 <= index < 2 and initial_queue['tracks'][index]['id'] == ids[1],
                            f'{previous_label} did not restore the last cursor')
                    proof['previous_restored_cursor'] = True
                    require(caption(control(music, NOW_PLAYING)) == '暂无播放', 'rollback started playback')
                    button = GET_CHILD(music, LYRICS_BUTTON)
                    if previous_has_lyrics:
                        require(button, f'{previous_label} is missing native lyrics control 5813')
                        require('桌面歌词' in caption(button), f'{previous_label} control 5813 has the wrong label')
                        proof['previous_5813_present'] = True
                        require(not lyrics_windows(desk, pid, include_hidden=True),
                                f'{previous_label} opened lyrics before explicit selection')
                        click(button)
                        lyric = until(lambda: next(iter(lyrics_windows(desk, pid)), 0))
                        previous_handles.extend([lyric, *(control(lyric, ident) for ident in
                                                         (CURRENT, NEXT_LINE, LYRICS_STATUS, LYRICS_CLOSE))])
                        require(GET_WINDOW(lyric, 4) == music,
                                f'{previous_label} lyrics owner is not the music panel')
                        proof['previous_lyrics_owner_is_music_panel'] = True
                        expect_text(lyric, '请先播放曲目', '—', '当前曲目没有歌词')
                        require(stamp(sidecar) == rollback_queue and sidecar.read_bytes() == rollback_bytes,
                                f'{previous_label} empty lyrics changed queue bytes or metadata')
                        require(tuple(stamp(path) for path in fixtures) == rollback_media,
                                f'{previous_label} empty lyrics changed an original media/LRC file')
                        proof['previous_empty_lyrics_open'] = True
                        key(lyric, 0x1B)
                        until(lambda: not visible(lyric))
                        require(IS_WINDOW(music),
                                f'closing {previous_label} empty lyrics also closed the music panel')
                        require(stamp(sidecar) == rollback_queue and sidecar.read_bytes() == rollback_bytes,
                                f'closing {previous_label} lyrics changed queue bytes or metadata')
                        proof['previous_lyrics_escape_kept_music_alive'] = True
                        click(button)
                        until(lambda: visible(lyric))
                        expect_text(lyric, '请先播放曲目', '—', '当前曲目没有歌词')
                        require(lyrics_windows(desk, pid, include_hidden=True) == [lyric],
                                f'{previous_label} reopening duplicated the lyrics window')
                        proof['previous_lyrics_reopen_reused_window'] = True
                    else:
                        require(not button, 'preview.22 unexpectedly has native lyrics control 5813')
                        require(not lyrics_windows(desk, pid, include_hidden=True), 'rollback opened lyrics')
                        proof['previous_5813_absent'] = True
                    require(stamp(sidecar) == rollback_queue, 'rollback opening rewrote the queue')
                if previous_has_lyrics:
                    require(not lyrics_windows(desk, pid, include_hidden=True),
                            f'{previous_label} left lyrics HWNDs after music-owner shutdown')
                    require(all(not IS_WINDOW(handle) for handle in previous_handles),
                            f'{previous_label} lyrics controls survived music-owner shutdown')
                    proof.update(previous_owner_shutdown_destroyed_lyrics=True,
                                 previous_owner_destroyed_lyrics_controls=True)

            run_dock(previous, local, legacy)
            stage('rollback_preserves_files')
            require(stamp(sidecar) == rollback_queue and sidecar.read_bytes() == rollback_bytes,
                    f'{previous_label} changed queue bytes or metadata')
            require(tuple(stamp(path) for path in fixtures) == originals,
                    f'{previous_label} changed media or LRC')
            require(not missing_lrc.exists(), 'rollback created a sidecar for the no-lyrics track')
            proof.update(previous_exit_preserved_queue_bytes_and_metadata=True,
                         previous_exit_preserved_original_media_and_lrc=True)

            def reopened(dock, desk):
                stage('candidate_reopen_after_rollback')
                with from_menu(dock, desk, MENU, CLASS) as (music, pid):
                    require(message(control(music, LIST), LB_GETCOUNT) == 2, 'candidate lost tracks after rollback')
                    require(observe_cursor(sidecar) == ids[1], 'candidate lost restored cursor')
                    require(not lyrics_windows(desk, pid, include_hidden=True), 'reopen restored lyrics without consent')
                    require(caption(control(music, NOW_PLAYING)) == '暂无播放', 'reopen started playback')

            run_dock(exe, local, reopened)
            require(stamp(sidecar) == rollback_queue, 'reopen changed queue metadata')

            stage('closed_files_are_exclusively_available')
            for path in (*fixtures, sidecar):
                until(lambda path=path: exclusive_read_available(path))
                moved = path.with_name(path.name + '.released')
                path.rename(moved)
                moved.rename(path)
            require(tuple(stamp(path) for path in fixtures) == originals, 'release check changed media or LRC')
            require(stamp(sidecar) == rollback_queue, 'release check changed queue metadata')

        proof.update(ok=True, private_desktop=True, temporary_profile=True, silent_wav_tracks=2,
                     manual_button_5813=True, idle_open_and_escape=True, current_and_next_cues=True,
                     pause_past_next_cue_kept_both_lines=True, enter_and_space_toggle=True,
                     close_button_kept_music_alive=True, resume_advanced_cue=True,
                     track_change_closed_lyrics=True, explicit_missing_lrc_state=True,
                     lyrics_did_not_rewrite_queue=True,
                     rollback_preserved_queue_bytes_and_mtime=True, rollback_preserved_media_and_lrc=True,
                     reopen_did_not_start_audio_or_lyrics=True, owner_destroyed_lyrics_controls=True,
                     shutdown_released_files=True)
        if previous_preview is None:
            add_legacy_receipts(proof)
    stage('complete')
    return proof


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    parser.add_argument('--previous', required=True, type=Path)
    parser.add_argument('--snapshot', type=Path)
    parser.add_argument('--previous-has-lyrics', action='store_true',
                        help='require rollback lyrics control 5813 and its lifecycle; default pair is .24 -> .23')
    parser.add_argument('--previous-preview', type=int, metavar='N',
                        help='require actual preview N+1 -> N on the same release line; N >= 23 needs --previous-has-lyrics')
    args = parser.parse_args(argv)
    try:
        previous_preview_number(previous_has_lyrics=args.previous_has_lyrics,
                                previous_preview=args.previous_preview)
    except AssertionError as error:
        parser.error(str(error))
    return args


def main(argv=None):
    args = parse_args(argv)
    progress = {'stage': 'startup'}
    try:
        # Existing probes emit their own successful startup messages. Keep the
        # public command's stdout limited to its one path-free JSON document.
        with contextlib.redirect_stdout(io.StringIO()):
            result = check(args.exe, args.previous, args.snapshot,
                           previous_has_lyrics=args.previous_has_lyrics,
                           previous_preview=args.previous_preview, progress=progress)
    except Exception as error:
        # Paths and native labels can appear in Python/OSError messages. Emit
        # a stable stage and exception type rather than copying those messages.
        failure = dict(ok=False, stage=progress['stage'], error=type(error).__name__)
        if isinstance(error, OSError) and error.winerror is not None:
            failure['winerror'] = error.winerror
        print(json.dumps(failure, ensure_ascii=True), file=sys.stderr)
        return 1
    print(json.dumps(result, ensure_ascii=True, indent=2))
    return 0


if __name__ == '__main__':
    sys.exit(main())
