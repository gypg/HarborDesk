"""Exercise both production entry points on an inactive desktop."""
import argparse
import hashlib
import json
import re
import tempfile
import time
from pathlib import Path

import native_smoke as qa


INFO = 0x8000 + 0x4D2
PANEL = 'HarborDesk.PerformancePanel.v1'
SHOW = qa.bind(qa.U, 'ShowWindowAsync', qa.w.BOOL, qa.w.HWND, qa.c.c_int)
GUI_RESOURCES = qa.bind(qa.U, 'GetGuiResources', qa.w.DWORD, qa.w.HANDLE, qa.w.DWORD)


def snapshot(hwnd):
    return [qa.message(hwnd, INFO, field) for field in range(5)]


def pair_frame(panel, island, pid, after=0):
    identity = snapshot(panel)
    if identity[0] != pid or identity[3] <= after or identity != snapshot(island):
        return None
    values = [qa.caption(qa.control(panel, ident)) for ident in (4101, 4102, 4105, 4106, 4107)]
    usage, network = [qa.caption(qa.control(island, ident)) for ident in (7408, 7409)]
    if identity != snapshot(panel) or identity != snapshot(island):
        return None
    qa.require(all(value > 0 for value in identity), 'missing sampler identity')
    qa.require(values[0] in usage and values[2] in usage and '内存' in usage, 'inconsistent system readings')
    memory = re.fullmatch(r'([\d.]+) / ([\d.]+) GB', values[1])
    if memory:
        used, total = map(float, memory.groups())
        percent = re.search(r'内存 · (\d+)%', usage)
        qa.require(percent and total > 0 and abs(float(percent[1]) - used * 100 / total) <= 0.5 + 10 / total,
                   'inconsistent memory usage')
    else:
        qa.require('内存 · 不可用' in usage, 'missing memory displayed as a value')
    qa.require(values[3].replace('下载', '↓') in network and values[4].replace('上传', '↑') in network,
               'inconsistent network rates')
    return dict(identity=identity, panel=values, island=[usage, network])


def geometry(window):
    measured = []
    for index, scale in enumerate((75, 100, 125, 150, 200)):
        qa.message(window, 0x111, 7440 + index)
        qa.require(qa.message(window, qa.METRICS, 6) == scale, 'scale command failed')
        qa.check_scale_menu(window, index)
        dimensions = qa.check_geometry(window)
        previous = qa.rect(qa.control(window, 7404), qa.GET_RECT)
        for ident in (7408, 7409, 7406):
            control = qa.control(window, ident)
            bounds = qa.rect(control, qa.GET_RECT)
            qa.require(qa.IS_VISIBLE(control) and previous[3] <= bounds[1], 'overlapping metrics')
            qa.require(bounds[3] - bounds[1] >= qa.font_height(control) + 2, 'text height clipped')
            previous = bounds
        measured.append(dict(scale=scale, **dimensions))
    qa.message(window, 0x111, 7441)
    return measured


def cycles(island, window):
    measurements = []
    for index in range(8):
        qa.key(window, 0x75)
        qa.until(lambda: snapshot(window)[0] == island.proc.pid, 'cannot restart island')
        qa.message(window, 0x111, 7440 + index % 5)
        qa.check_geometry(window)
        if index % 2 == 0:
            qa.require(SHOW(window, 0), 'cannot hide the island')
            qa.until(lambda: snapshot(window) == [0] * 5, 'hidden island still sampling')
            qa.require(SHOW(window, 4), 'cannot restore the island')
            qa.until(lambda: snapshot(window)[0] == island.proc.pid, 'restored island not sampling')
        qa.key(window, 0x75)
        qa.until(lambda: snapshot(window) == [0] * 5, 'collapsed island still sampling')
        qa.message(window, 0x111, 7441)
        qa.check_geometry(window)
        time.sleep(0.15)
        row = dict(handles=qa.handles(island.proc), gdi=GUI_RESOURCES(island.proc.hProcess, 0),
                   user=GUI_RESOURCES(island.proc.hProcess, 1))
        qa.require(all(row.values()), 'resource query failed')
        measurements.append(row)
    print('island resources', measurements, flush=True)
    qa.assert_stable_resources(measurements)
    return measurements


def probe(exe, output):
    output.mkdir(parents=True, exist_ok=False)
    with exe.open('rb') as stream:
        digest = hashlib.file_digest(stream, 'sha256').hexdigest()
    before = qa.input_identity()
    desk = qa.Desktop()
    result = dict(executable_sha256=digest, samples=[])
    try:
        with tempfile.TemporaryDirectory() as local, qa.owned(exe, desk, local, ['--performance'], PANEL) as panel:
            ph = panel.window()
            qa.until(lambda: snapshot(ph)[3] >= 2, 'panel did not sample')
            with qa.owned(exe, desk, local, ['--activity-island']) as island:
                ih = island.window()
                result['pids'] = [panel.proc.pid, island.proc.pid]
                qa.require(snapshot(ih) == [0] * 5, 'collapsed island subscribed')
                qa.key(ih, 0x75)
                last = 1
                for _ in range(3):
                    row = qa.until(lambda: pair_frame(ph, ih, panel.proc.pid, last), 'shared snapshot missing')
                    result['samples'].append(row)
                    last = row['identity'][3]
                result['geometry'] = geometry(ih)
                qa.photograph(desk.handle, ih, output / 'expanded.png')
                qa.require(SHOW(ph, 6), 'minimize failed')
                qa.until(lambda: snapshot(ph) == [0] * 5 and snapshot(ih)[0] == island.proc.pid,
                         'island did not take over')
                result['takeover'] = snapshot(ih)
                qa.require(SHOW(ph, 4), 'restore failed')
                result['rejoin'] = qa.until(lambda: pair_frame(ph, ih, island.proc.pid, 1), 'panel did not rejoin')
                qa.require(SHOW(ph, 0), 'hide failed')
                qa.until(lambda: snapshot(ph) == [0] * 5, 'hidden panel subscribed')
                qa.command(ih, 7404)
                qa.until(lambda: snapshot(ih) == [0] * 5, 'collapsed island still subscribed')
                result['idle'] = qa.idle_measure(island, ih)
                result['compact'] = qa.check_geometry(ih)
                qa.photograph(desk.handle, ih, output / 'compact.png', min_height=39)
                result['resource_cycles'] = cycles(island, ih)
                qa.command(ih, 7404)
                qa.until(lambda: snapshot(ih)[3] == 1, 'missing fresh baseline')
                result['baseline'] = [qa.caption(qa.control(ih, ident)) for ident in (7408, 7409)]
                qa.require('CPU · 采样中' in result['baseline'][0], 'stale CPU rate')
                qa.require('B/s' not in result['baseline'][1], 'stale interface rate')
                qa.require(SHOW(ph, 4), 'show failed')
                qa.until(lambda: pair_frame(ph, ih, island.proc.pid, 1), 'reopened panel did not rejoin')
            qa.until(lambda: snapshot(ph)[0] == panel.proc.pid, 'panel did not recover after island exit')
            result['after_exit'] = snapshot(ph)
    finally:
        desk.shutdown()
    qa.require(qa.input_identity() == before, 'input desktop changed')
    result.update(passed=True, natural_exits=2, input_desktop_unchanged=True)
    with (output / 'verified.json').open('x', encoding='utf8') as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)
    print(json.dumps(result, ensure_ascii=False))


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--exe', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    options = parser.parse_args()
    probe(options.exe.resolve(strict=True), options.out.resolve())
