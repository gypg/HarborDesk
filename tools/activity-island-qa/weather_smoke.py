"""Confirm an explicit public place and observe the production island."""
import argparse
import hashlib
import json
import tempfile
import time
from pathlib import Path

import native_smoke as qa


def probe(exe, output):
    output.mkdir(parents=True, exist_ok=False)
    before = qa.input_identity()
    with exe.open('rb') as stream:
        evidence = dict(executable_sha256=hashlib.file_digest(stream, 'sha256').hexdigest())
    desktop = qa.Desktop()
    try:
        with tempfile.TemporaryDirectory() as directory:
            local = Path(directory)
            selection = local / 'HarborDesk/weather-selection.json'
            summary = local / 'HarborDesk/weather-summary-v1.json'
            with (qa.owned(exe, desktop, local, ['--activity-island']) as island,
                  qa.owned(exe, desktop, local, ['--weather'], 'HarborDesk.WeatherPanel.v2') as panel):
                ih, wh = island.window(), panel.window()
                evidence['pids'] = [island.proc.pid, panel.proc.pid]
                hint = lambda: qa.caption(qa.control(ih, 7407))
                qa.until(lambda: '月' in hint() and '°' not in hint(), 'unexpected initial weather')
                query = qa.c.create_unicode_buffer('朝阳区')
                qa.message(qa.control(wh, 1001), 0x000C, 0, qa.c.addressof(query))
                qa.message(qa.control(wh, 1), 0x00F5)
                choices = qa.control(wh, 1002)
                qa.until(lambda: qa.message(choices, 0x018B) >= 2, 'weather search unavailable', 20)
                qa.require(qa.message(choices, 0x0186, 1) == 1, 'could not select public place')
                qa.message(wh, 0x0111, (1 << 16) | 1002, choices)
                qa.require(not selection.exists(), 'unconfirmed selection persisted')
                qa.message(qa.control(wh, 1003), 0x00F5)
                qa.until(selection.exists, 'confirmation failed')
                evidence['selected'] = qa.caption(qa.control(wh, 1007))
                try:
                    qa.until(summary.exists, 'no live forecast received', 35)
                    started = time.monotonic()
                    data = json.loads(summary.read_bytes())
                    qa.require(data['selection'] == hashlib.sha256(selection.read_bytes()).hexdigest(),
                               'summary for another location')
                    evidence['weather'] = data
                    qa.until(lambda: f"{data['temperature']:.0f}°" in hint(), 'stale island after forecast', 4)
                    evidence['arrival_ms'] = round((time.monotonic() - started) * 1000)
                    evidence['hint'] = hint()
                    qa.photograph(desktop.handle, ih, output / 'weather.png', min_height=39)
                    qa.message(qa.control(wh, 1006), 0x00F5)
                    qa.until(lambda: not selection.exists() and not summary.exists(), 'forgotten weather persisted')
                    started = time.monotonic()
                    qa.until(lambda: '月' in hint() and '°' not in hint(), 'stale island after forget', 4)
                    evidence['forget_ms'] = round((time.monotonic() - started) * 1000)
                except AssertionError as error:
                    qa.photograph(desktop.handle, wh, output / 'provider.png')
                    evidence.update(reason=str(error), hint=hint(), selection_retained=selection.exists())
                    with (output / 'failed.json').open('x', encoding='utf8') as stream:
                        json.dump(evidence, stream, ensure_ascii=False, indent=2)
                    raise
    finally:
        desktop.shutdown()
    qa.require(qa.input_identity() == before, 'input desktop changed')
    evidence.update(passed=True, natural_exits=2, input_desktop_unchanged=True)
    with (output / 'verified.json').open('x', encoding='utf8') as stream:
        json.dump(evidence, stream, ensure_ascii=False, indent=2)
    print(json.dumps(evidence, ensure_ascii=False))


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--exe', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    options = parser.parse_args()
    probe(options.exe.resolve(strict=True), options.out.resolve())
