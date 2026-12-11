"""Wait for the physical cursor to leave *both* edge crops before starting one unmodified series."""

import argparse
import ctypes
import subprocess
import sys
import time
from ctypes import wintypes as w
from pathlib import Path


def crops(work, dpi):
    """Match the centered 860 x 144 edge layouts and 500 x 48 crops in p7_visible/run.py."""
    left, top, right, bottom = work
    result = []
    for percent in (100, 150):
        scale = round(dpi * percent / 100) / 96
        width, height = round(860 * scale), round(144 * scale)
        if width > right - left or height + round(8 * scale) > bottom - top:
            raise ValueError("work area cannot fit the two full edge layouts")
        x = (left + right - width) // 2 + round(width / 2 - 250 * scale)
        y = bottom - height - round(8 * scale) + round(64 * scale)
        result.append((x, y, x + round(500 * scale), y + round(48 * scale)))
    return result


def inside(point, rectangles):
    x, y = point
    return any(l <= x < r and t <= y < b for l, t, r, b in rectangles)


def cursor_ready(get_cursor, last_error, point):
    if get_cursor(ctypes.byref(point)):
        return True
    code = last_error()
    # GetCursorPos can return ERROR_ACCESS_DENIED while a fullscreen test or
    # the lock screen owns the input desktop. An unreadable position is not clear.
    if code == 5:
        return False
    raise ctypes.WinError(code)


def outside_sampler():
    user = ctypes.WinDLL('user32', use_last_error=True)
    user.SetThreadDpiAwarenessContext.argtypes = [ctypes.c_void_p]
    user.SetThreadDpiAwarenessContext.restype = ctypes.c_void_p
    if not user.SetThreadDpiAwarenessContext(ctypes.c_void_p(-4)):
        raise ctypes.WinError(ctypes.get_last_error())

    def sample():
        if user.GetSystemMetrics(80) != 1:
            raise RuntimeError('the matched protocol requires one physical monitor')
        p, rect = w.POINT(), w.RECT()
        if not cursor_ready(user.GetCursorPos, ctypes.get_last_error, p):
            return False
        if not user.SystemParametersInfoW(0x30, 0, ctypes.byref(rect), 0):
            raise ctypes.WinError(ctypes.get_last_error())
        dpi = user.GetDpiForSystem()
        if dpi <= 0:
            raise RuntimeError('unable to read the physical system DPI')
        return not inside((p.x, p.y), crops((rect.left, rect.top, rect.right, rect.bottom), dpi))

    return sample


def wait_clear(sample, timeout, *, clock=time.monotonic, sleep=time.sleep, settle=2.):
    deadline, clear_since = clock() + timeout, None
    while True:
        clear = sample()
        now = clock()
        if clear:
            if clear_since is None:
                clear_since = now
            if now - clear_since >= settle and now <= deadline:
                return True
        else:
            clear_since = None
        if now >= deadline:
            return False
        sleep(min(0.5, deadline - now))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for key in ('exe', 'helpers', 'new_output'):
        p.add_argument(key, type=Path)
    p.add_argument('--series', type=Path, default=Path(__file__).with_name('edge_visible_series.py'),
                   help='use the driver from the frozen source when testing a specific candidate')
    p.add_argument('--wait-seconds', type=int, default=600)
    a = p.parse_args()
    if not 2 <= a.wait_seconds <= 86400:
        p.error('--wait-seconds must be between 2 and 86400')
    exe, driver = a.exe.resolve(strict=True), a.series.resolve(strict=True)
    helpers = a.helpers.resolve(strict=True)
    if not (helpers / 'HarborPresentProbe.exe').is_file() or a.new_output.exists():
        p.error('supply the observer directory and a new measurement path')
    print('PREFLIGHT: waiting for both cursor-free sampling regions; no test window is open.', flush=True)
    if not wait_clear(outside_sampler(), a.wait_seconds):
        print('NOT MEASURED: no clear input desktop before timeout; no run or frame data was created.', flush=True)
        return 2
    print('PREFLIGHT CLEAR: starting the full six-run series. The observer still checks occlusion.', flush=True)
    return subprocess.run([sys.executable, '-B', '-X', 'utf8', driver, exe, helpers, a.new_output,
                           '--pairs', '3'], check=False).returncode


if __name__ == '__main__':
    raise SystemExit(main())
