"""Driver checks and an owned Win32 caption experiment: self_test.py new_output."""
from __future__ import annotations

import argparse
import concurrent.futures
import ctypes as c
from ctypes import wintypes as w
import os
from pathlib import Path
import unittest
from unittest.mock import patch
import uuid

from driver import fingerprint, compare_files, verify_menu, write_new, now
from native import s, need, environment, exact_environment_block, input_name


def title_experiment():
    """Same CreateWindowEx title, differing only in WM_NCCREATE delegation."""
    proc_type = c.WINFUNCTYPE(c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
    class WndClass(c.Structure):
        _fields_ = [("style", w.UINT), ("proc", proc_type), ("class_extra", c.c_int),
                    ("window_extra", c.c_int), ("instance", w.HINSTANCE), ("icon", w.HICON),
                    ("cursor", w.HANDLE), ("background", w.HBRUSH),
                    ("menu", w.LPCWSTR), ("name", w.LPCWSTR)]
    default = s.bind(s.U, "DefWindowProcW", c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
    module = s.bind(s.K, "GetModuleHandleW", w.HMODULE, w.LPCWSTR)
    register = s.bind(s.U, "RegisterClassW", w.ATOM, c.POINTER(WndClass))
    unregister = s.bind(s.U, "UnregisterClassW", w.BOOL, w.LPCWSTR, w.HINSTANCE)
    create = s.bind(s.U, "CreateWindowExW", w.HWND, w.DWORD, w.LPCWSTR, w.LPCWSTR,
                    w.DWORD, c.c_int, c.c_int, c.c_int, c.c_int, w.HWND, w.HMENU,
                    w.HINSTANCE, c.c_void_p)
    destroy = s.bind(s.U, "DestroyWindow", w.BOOL, w.HWND)
    get_text = s.bind(s.U, "GetWindowTextW", c.c_int, w.HWND, w.LPWSTR, c.c_int)
    set_desktop = s.bind(s.U, "SetThreadDesktop", w.BOOL, w.HANDLE)
    before = input_name()
    expected = "HarborDock · 任务栏"
    with s.PrivateDesktop() as sandbox:
        def execute():
            need(set_desktop(sandbox.desktop), "caption_fixture_desktop_failed")
            result = {}
            for delegate in (False, True):
                @proc_type
                def callback(hwnd, msg, wp, lp):
                    if msg == 0x81 and not delegate:
                        return 1
                    return default(hwnd, msg, wp, lp)
                name = "HarborTaskbarCaptionFixture-" + uuid.uuid4().hex
                wc = WndClass()
                wc.name, wc.instance, wc.proc = name, module(None), callback
                need(register(c.byref(wc)), "caption_fixture_register_failed")
                hwnd = None
                try:
                    hwnd = create(0, name, expected, 0x00CF0000, 0, 0, 300, 200,
                                  None, None, wc.instance, None)
                    need(hwnd, "caption_fixture_create_failed")
                    buf = c.create_unicode_buffer(256)
                    get_text(hwnd, buf, len(buf))
                    result["delegate_default" if delegate else "return_one"] = buf.value
                finally:
                    if hwnd:
                        need(destroy(hwnd), "caption_fixture_destroy_failed")
                    need(unregister(name, wc.instance), "caption_fixture_unregister_failed")
            return result
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
            value = pool.submit(execute).result(timeout=10)
    need(value == dict(return_one="", delegate_default=expected), "caption_cause_not_reproduced")
    need(input_name() == before, "caption_fixture_changed_input_desktop")
    return dict(expected=expected, observed=value, private_desktop=True, activated=False,
                physical_input=False, product_modified=False,
                conclusion="WM_NCCREATE returning 1 without DefWindowProc loses the creation caption")


class DriverChecks(unittest.TestCase):
    root = None

    def test_menu_rejects_future_entry_in33_and_duplicates(self):
        old = [dict(id=175, label="桌面图标管理", disabled=False)]
        new = old + [dict(id=176, label="任务栏", disabled=False)]
        verify_menu(old, old=True)
        verify_menu(new, old=False)
        with self.assertRaises(s.Failure):
            verify_menu(new, old=True)
        with self.assertRaises(s.Failure):
            verify_menu(new + new[-1:], old=False)

    def test_fingerprint_detects_metadata_changes_with_same_bytes(self):
        path = self.root / "protected.bin"
        path.write_bytes(b"owned\0legacy")
        before = fingerprint(path)
        os.utime(path, ns=(path.stat().st_atime_ns, before["mtime_ns"] + 10_000_000))
        after = fingerprint(path)
        self.assertEqual(before["sha256"], after["sha256"])
        diff = compare_files({"protected.bin": before}, {"protected.bin": after})
        self.assertEqual(diff["changed"], ["protected.bin"])

    def test_environment_does_not_restore_inherited_ports(self):
        with patch.dict(os.environ, {"HaRbOr_TASKBAR_QA_FIXTURE": "foreign",
                                     "localappdata": "foreign", "PATH": "test"}, clear=True):
            env = environment(self.root / "profile")
            block = exact_environment_block(env)
            raw = c.wstring_at(c.addressof(block), len(block))
            self.assertNotIn("foreign", raw)
            self.assertNotIn("FIXTURE", raw)
            self.assertEqual([k for k in env if k.upper() == "LOCALAPPDATA"], ["LOCALAPPDATA"])

    def test_existing_receipt_cannot_be_overwritten(self):
        path = self.root / "immutable.json"
        write_new(path, {"first": True})
        saved = path.read_bytes()
        with self.assertRaises(FileExistsError):
            write_new(path, {"replaced": True})
        self.assertEqual(path.read_bytes(), saved)

    def test_commandline_parser_retains_argument_identity(self):
        from native import argv
        self.assertEqual(argv('"X:\\a b\\HarborDock.exe" --taskbar'),
                         ["X:\\a b\\HarborDock.exe", "--taskbar"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("new_output", type=Path)
    args = parser.parse_args()
    out = args.new_output.resolve()
    out.mkdir(exist_ok=False)
    DriverChecks.root = out
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(DriverChecks)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    caption = title_experiment()
    value = dict(schema=1, completed_at=now(), kind="harness_checks_and_private_caption_experiment",
                 tests_run=result.testsRun, failures=len(result.failures), errors=len(result.errors),
                 caption_experiment=caption, passed=result.wasSuccessful())
    write_new(out / "receipt.json", value)
    raise SystemExit(0 if value["passed"] else 1)
