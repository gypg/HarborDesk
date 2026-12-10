"""Exercise both native Refresh buttons. Only the status label is read, never network/device names."""
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time
from unittest.mock import patch

from p1_window_smoke import U, bind, send, verify
from p2_actions_smoke import until, window
from p2_frame_probe import msg

child = bind(U, "GetDlgItem", w.HWND, w.HWND, c.c_int)
problems = {
    "没有读取权限": "permission_denied", "未检测到适配器": "no_adapter",
    "无线功能已关闭": "disabled", "无线服务不可用": "service_unavailable",
    "适配器尚未就绪": "not_ready", "已有扫描在进行中": "scan_busy",
    "无法开始扫描": "scan_setup_failure", "扫描未完成": "scan_failure",
    "读取超时": "timeout", "读取线程已退出": "worker_stopped", "读取失败": "system_error",
}


def status(panel):
    # With another process's standard STATIC, WM_GETTEXT is marshalled by USER32.
    buf = c.create_unicode_buffer(120)
    result = c.c_size_t()
    assert send(child(panel, 32), 0xD, len(buf), c.addressof(buf), 2, 3000, c.byref(result))
    return buf.value.strip()


def observed(text):
    match = re.fullmatch(r"读取成功 · (\d+) 项", text)
    if match:
        count = int(match[1]); return {"category": "success" if count else "empty", "count": count}
    if text in problems:
        return {"category": problems[text], "count": None}
    return None


def check(exe):
    proof = {"windows_build": sys.getwindowsversion().build, "source": "explicit_refresh_buttons"}

    def exercise(dock, desktop):
        msg(dock, 0x111, 152)
        panel = until(lambda: window(desktop, "HarborDesk.ControlCenter.v1"))
        try:
            for name, tab in (("wifi", 12), ("classic_bluetooth", 13)):
                msg(child(panel, tab), 0xF5)  # BM_CLICK
                assert status(panel) == "尚未读取 · 点刷新后查询", "page did not start idle"
                msg(child(panel, 71), 0xF5)
                deadline = time.monotonic() + 12
                while time.monotonic() < deadline:
                    result = observed(status(panel))
                    if result is not None:
                        if result['category'] == 'worker_stopped':
                            raise RuntimeError(name + ': worker stopped')
                        proof[name] = result
                        break
                    time.sleep(.05)
                else:
                    raise RuntimeError(f"{name}: no classified native status after refresh")
        finally:
            msg(panel, 0x10)
            until(lambda: not window(desktop, "HarborDesk.ControlCenter.v1"))

    with tempfile.TemporaryDirectory(prefix="HarborRadioQA-") as tmp, patch.dict(os.environ, LOCALAPPDATA=tmp):
        verify(exe.resolve(strict=True), exercise, "HarborDesk.IndependentDock.Interactive")
    print(json.dumps(proof, ensure_ascii=True))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--refresh", action="store_true", required=True, help="request one real Wi-Fi and one classic Bluetooth refresh")
    check(parser.parse_args().exe)
