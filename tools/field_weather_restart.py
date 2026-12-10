"""Choose a namesake in one real weather process and check the native label in a second one.

Both windows use the Dock's normal menu, an unactivated desktop, and a temporary profile.
Only the bundled public test district is selected; the location button is never pressed.
"""
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import tempfile
from unittest.mock import patch

from p1_window_smoke import K, U, bind, exitcode, getpid, release, send, verify, wait
from p2_actions_smoke import until, window

CLASS = 'HarborDesk.WeatherPanel.v2'
child = bind(U, 'GetDlgItem', w.HWND, w.HWND, c.c_int)
open_process = bind(K, 'OpenProcess', w.HANDLE, w.DWORD, w.BOOL, w.DWORD)


def message(hwnd, code, wparam=0, lparam=0):
    result = c.c_size_t()
    if not hwnd or not send(hwnd, code, wparam, lparam, 2, 5000, c.byref(result)):
        raise RuntimeError(f'native message {code:#x} failed')
    return c.c_ssize_t(result.value).value


def caption(hwnd):
    buf = c.create_unicode_buffer(512)
    message(hwnd, 0x000D, len(buf), c.addressof(buf))
    return buf.value


def row(listbox, index):
    n = message(listbox, 0x018A, index)  # LB_GETTEXTLEN
    assert 0 < n < 2048
    buf = c.create_unicode_buffer(n + 1)
    assert message(listbox, 0x0189, index, c.addressof(buf)) > 0
    return buf.value


def check(exe):
    proof = {}
    with tempfile.TemporaryDirectory(prefix='HarborWeatherRestart-') as tmp, patch.dict(os.environ, LOCALAPPDATA=tmp):
        saved = Path(tmp) / 'HarborDesk' / 'weather-selection.json'

        def exercise(dock, desktop):
            ids = []; selection = None; serialized = None
            for step in (1, 2):
                message(dock, 0x0111, 151)
                panel = until(lambda: window(desktop, CLASS))
                pid = w.DWORD(); getpid(panel, c.byref(pid)); ids.append(pid.value)
                proc = open_process(0x101000, False, pid.value)  # QUERY_LIMITED_INFORMATION | SYNCHRONIZE
                assert proc
                try:
                    current = child(panel, 1007)
                    if step == 1:
                        assert caption(current) == '尚未选择地点' and not saved.exists()
                        query = c.create_unicode_buffer('朝阳区')
                        message(child(panel, 1001), 0x000C, 0, c.addressof(query))
                        message(child(panel, 1), 0x00F5)  # BM_CLICK: 查找候选
                        box = child(panel, 1002)
                        until(lambda: message(box, 0x018B) >= 2)
                        labels = [row(box, i) for i in range(message(box, 0x018B))]
                        assert all(any(parent in item for item in labels) for parent in ('北京', '吉林'))
                        assert message(box, 0x0188) == -1  # no default selection
                        index = next(i for i,s in enumerate(labels[1:], 1) if s.startswith('朝阳区') and s != labels[0])
                        assert message(box, 0x0186, index) == index
                        message(panel, 0x0111, (1 << 16) | 1002, box)  # LBN_SELCHANGE
                        assert not saved.exists()
                        message(child(panel, 1003), 0x00F5)  # 使用所选地点
                        until(saved.exists); serialized = saved.read_bytes()
                        choice = json.loads(serialized)['place']
                        selection = choice['name'] + ' · ' + choice['parent']
                        assert choice['id'] > 0 and choice['parent'] and selection in labels[index] and selection not in labels[0]
                        assert caption(current) == selection
                        proof.update(confirmed_nonfirst_namesake=True, fixture_geonames_id=choice['id'])
                    else:
                        assert ids[0] != ids[1] and caption(current) == selection and saved.read_bytes() == serialized
                        proof.update(distinct_processes=2, restored_native_label=True, saved_record_unchanged=True)
                finally:
                    try:
                        message(panel, 0x0010)
                        assert wait(proc, 10000) == 0
                        code = w.DWORD(); assert exitcode(proc, c.byref(code)) and code.value == 0
                    finally:
                        release(proc)
                until(lambda: not window(desktop, CLASS))

        verify(exe.resolve(strict=True), exercise, 'HarborDesk.IndependentDock.Interactive')
    print(json.dumps(proof))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    check(parser.parse_args().exe)
