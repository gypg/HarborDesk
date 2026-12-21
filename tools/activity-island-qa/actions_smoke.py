"""Exercise real music, task and island windows with an isolated profile."""
import argparse
import hashlib
import json
import os
import subprocess
import tempfile
import time
import wave
from pathlib import Path

import native_smoke as qa


def edit(window, ident, value):
    content = qa.c.create_unicode_buffer(value)
    qa.require(qa.message(qa.control(window, ident), 0x0c, 0, qa.c.addressof(content)), 'edit failed')


def import_tracks(exe, local):
    tracks = [local / name for name in ('Harbor A.wav', 'Harbor B.wav')]
    for path in tracks:
        with wave.open(str(path), 'wb') as track:
            track.setparams((1, 2, 16000, 0, 'NONE', 'not compressed'))
            track.writeframes(bytes(2 * 16000 * 120))
    subprocess.run([exe, '--music-add', *tracks], check=True, timeout=20,
                   env=dict(os.environ, LOCALAPPDATA=str(local)), creationflags=subprocess.CREATE_NO_WINDOW)


def probe(exe, output):
    output.mkdir(parents=True, exist_ok=False)
    before = qa.input_identity()
    with exe.open('rb') as stream:
        evidence = dict(executable_sha256=hashlib.file_digest(stream, 'sha256').hexdigest(), actions=[])
    desk = qa.Desktop()
    try:
        with tempfile.TemporaryDirectory() as directory:
            local = Path(directory)
            import_tracks(exe, local)
            with (qa.owned(exe, desk, local, ['--activity-island']) as island,
                  qa.owned(exe, desk, local, ['--music'], 'HarborDesk.MusicPanel.v1') as player,
                  qa.owned(exe, desk, local, ['--todo'], 'HarborDesk.Todo.v1') as todo):
                ih, ph, th = island.window(), player.window(), todo.window()
                evidence['pids'] = [island.proc.pid, player.proc.pid, todo.proc.pid]
                qa.command(ih, 7404)
                qa.command(th, 0x5110)
                edit(th, 0x5102, 'D10 原生提醒')
                edit(th, 0x5105, '1')
                qa.command(th, 0x5111)
                store = local / 'HarborDesk/Todo/tasks-v1.json'
                qa.until(store.exists, 'task was not saved')
                task = json.loads(store.read_bytes())['tasks'][0]
                evidence['task'] = task['id']
                qa.require(task['fields']['reminder_at_ms'] is not None, 'missing deadline')
                print('saved task', task['id'], flush=True)
                queue = qa.control(ph, 5801)
                qa.require(qa.message(queue, 0x0186, 0) == 0, 'first track missing')
                qa.message(ph, 0x0111, (1 << 16) | 5801, queue)
                qa.command(ph, 5805)
                title = lambda: qa.caption(qa.control(ih, 7403))
                for button, state, expected in [(None, '正在播放', 'Harbor A'), (7411, '已暂停', 'Harbor A'),
                                                (7411, '正在播放', 'Harbor A'), (7412, '正在播放', 'Harbor B'),
                                                (7410, '正在播放', 'Harbor A')]:
                    if button:
                        qa.require(qa.IS_VISIBLE(qa.control(ih, button)), 'media button not shown')
                        qa.command(ih, button)
                    qa.until(lambda: state in qa.status(ih) and title() == expected,
                             f'expected {expected} {state}', 15)
                    row = [button, qa.status(ih), title(), qa.caption(qa.control(ph, 5809))]
                    evidence['actions'].append(row)
                    print(row, flush=True)
                evidence['media_layout'] = qa.check_geometry(ih)
                qa.photograph(desk.handle, ih, output / 'music.png')
                qa.key(ih, 0x75)
                qa.until(lambda: qa.message(ih, qa.METRICS, 5) == 0, 'collapse failed')
                evidence['compact_layout'] = qa.check_geometry(ih)
                qa.photograph(desk.handle, ih, output / 'playing.png', min_height=39)
                qa.key(ih, 0x75)
                qa.until(lambda: qa.IS_VISIBLE(qa.control(ih, 7411)), 'expand failed')
                qa.until(lambda: title() == task['fields']['title'], 'scheduled task did not appear', 70)
                qa.until(lambda: any(row['acknowledged'] and row['key']['task_id'] == task['id']
                                     for row in json.loads(store.read_bytes())['deliveries']), 'missing durable ACK')
                qa.require(not json.loads(store.read_bytes())['tasks'][0]['completed'], 'ACK changed completion')
                qa.require(qa.IS_VISIBLE(qa.control(ih, 7413)) and not qa.IS_VISIBLE(qa.control(ih, 7411)),
                           'reminder did not take precedence')
                details = qa.caption(qa.control(ih, 7406))
                qa.require(task['id'] in details and 'once' not in details and
                           str(task['fields']['reminder_at_ms']) not in details, 'bad reminder details')
                evidence['reminder_layout'] = qa.check_geometry(ih)
                qa.photograph(desk.handle, ih, output / 'reminder.png')
                qa.command(ih, 7413)
                qa.until(lambda: title() == 'Harbor A' and qa.IS_VISIBLE(qa.control(ih, 7411)), 'music not restored')
                saved = json.loads(store.read_bytes())['tasks'][0]
                qa.require(saved['id'] == task['id'] and saved['completed'], 'wrong task or completion missing')
                evidence.update(ack_before_completion=True, completed=saved['id'], restored=title())
    finally:
        desk.shutdown()
    qa.require(qa.input_identity() == before, 'input desktop changed')
    evidence.update(passed=True, natural_exits=3, input_desktop_unchanged=True)
    with (output / 'verified.json').open('x', encoding='utf8') as stream:
        json.dump(evidence, stream, ensure_ascii=False, indent=2)
    print('verified', evidence['completed'], evidence['restored'])


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--exe', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    options = parser.parse_args()
    probe(options.exe.resolve(strict=True), options.out.resolve())
