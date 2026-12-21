"""Verify the product's GDI capture and real Save As dialog on a disposable Win10 desktop.

The private desktop contains a known four-colour window covering the monitor. Check the
rendered preview before saving, compare every exported pixel, and retain only a receipt.
This is a separate, opt-in single-monitor test, not the hidden capture-backend check.
"""
import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import secrets
import sys
import tempfile
import threading
import time

import edge_fullscreen_smoke as win
import capture_panel_smoke as ui
from capture_pixel_receipt import decoded_png, verify


def palette(token):
    raw = hashlib.sha256(bytes.fromhex(token)).digest()
    return [tuple(raw[i:i+3]) for i in (0, 3, 6, 9)]


def regions(width, height):
    return [(l, t, r, b) for t, b in ((0, height//2), (height//2, height))
            for l, r in ((0, width//2), (width//2, width))]


def check(condition, reason):
    if not condition:
        raise ValueError(reason)


def colourref(rgb):
    return int.from_bytes(bytes(rgb), 'little')


SAMPLE = 0x8000 + 79


def enter_native_filename(edit, path):
    # The modern common dialog can keep its original internal filename after
    # WM_SETTEXT changes the visible Edit. Character messages use the Edit's
    # normal change notifications. They target only this owned control.
    ui.message(edit, 0xb1, 0, -1)  # EM_SETSEL, replace the initial name
    units = str(path).encode('utf-16-le')
    for i in range(0, len(units), 2):
        ui.message(edit, 0x102, int.from_bytes(units[i:i+2], 'little'), 1)
    check(ui.text(edit) == str(path), 'native filename not set')


def fixture(token):
    """No personal windows or wallpaper: four opaque native child windows."""
    user, gdi = win.U, c.WinDLL('gdi32')
    win.bind(user, 'SetThreadDpiAwarenessContext', c.c_void_p, c.c_void_p)(c.c_void_p(-4))
    # This paint-only fixture never accepts text. Avoid starting the private
    # desktop's TSF monitor when its last window is destroyed (see .26).
    check(win.bind(c.WinDLL('imm32'), 'ImmDisableIME', w.BOOL, w.DWORD)(ui.CURRENT_THREAD()), 'fixture IME isolation')
    size = user.GetSystemMetrics(0), user.GetSystemMetrics(1)
    desktop_of = win.bind(user, 'GetThreadDesktop', w.HANDLE, w.DWORD)
    desktop = win.user_object_name(desktop_of(ui.CURRENT_THREAD()))
    check(desktop.startswith('HarborCaptureQA-'), 'fixture needs a disposable desktop')
    get_dc = win.bind(user, 'GetDC', w.HDC, w.HWND)
    release_dc = win.bind(user, 'ReleaseDC', c.c_int, w.HWND, w.HDC)
    pixel = win.bind(gdi, 'GetPixel', w.DWORD, w.HDC, c.c_int, c.c_int)
    expected = list(map(colourref, palette(token)))
    module = win.get_module(None)
    root = None
    brushes = []
    classes = []

    @win.WNDPROC
    def proc(hwnd, msg, wp, lp):
        if msg == SAMPLE and hwnd == root:
            # Sample on this window's existing message thread. Spinning up a
            # keyboard/IME queue for each pixel read needlessly waits for TSF.
            try:
                if active_name() != desktop: return 0
                width, height = size
                if wp:
                    if wp != root and (ui.class_name(wp) != 'HarborDesk.CapturePanel.Canvas.v1'
                            or win.user_object_name(desktop_of(win.get_window_pid(wp, None))) != desktop):
                        return 0
                    rc = w.RECT(); check(ui.GET_CLIENT(wp, c.byref(rc)), 'no client area')
                    width, height = rc.right, rc.bottom
                dc = get_dc(wp); check(dc, 'no private DC')
                try:
                    samples = [pixel(dc, width*x//8, height*y//8)
                               for scale in ((3, 5), (1, 7)) for y in scale for x in scale]
                    tags = [expected.index(v)+1 if v in expected else 5 if v == 0xffffffff else
                            6 if v == 0 else 7 if v == 0xffffff else 8 for v in samples]
                    return sum(v << (4*i) for i, v in enumerate(tags))
                finally:
                    release_dc(wp, dc)
            except (OSError, RuntimeError, ValueError, AssertionError):
                return 0
        if msg == 2 and hwnd == root:
            user.PostQuitMessage(0)
        return win.def_window_proc(hwnd, msg, wp, lp)

    brush = win.bind(gdi, 'CreateSolidBrush', w.HANDLE, w.DWORD)
    delete = win.bind(gdi, 'DeleteObject', w.BOOL, w.HANDLE)
    getmsg = win.bind(user, 'GetMessageW', c.c_int, c.POINTER(win.MSG), w.HWND, w.UINT, w.UINT)
    def cls(name, rgb):
        wc = win.WNDCLASSW()
        wc.hInstance, wc.lpszClassName, wc.lpfnWndProc = module, name, proc
        wc.hbrBackground = brush(colourref(rgb)); brushes.append(wc.hbrBackground)
        check(wc.hbrBackground and win.register_class(c.byref(wc)), 'fixture class registration')
        classes.append(name)
        return name

    try:
        root = win.create_window(0x08000080, cls('HarborPixels.'+token, (0, 0, 0)), '',
                                 0x80000000, 0, 0, *size, 0, 0, module, None)
        check(root, 'fixture root creation')
        for i, ((l, t, r, b), rgb) in enumerate(zip(regions(*size), palette(token))):
            check(win.create_window(0, cls('HarborPixelTile.'+str(i), rgb), '', 0x50000000,
                                    l, t, r-l, b-t, root, i+1, module, None), 'fixture tile creation')
        win.show_window(root, 4)
        message = win.MSG()
        while (code := getmsg(c.byref(message), None, 0, 0)) > 0:
            user.TranslateMessage(c.byref(message)); user.DispatchMessageW(c.byref(message))
        check(code == 0, 'fixture message loop')
    finally:
        if root and win.is_window(root):
            win.destroy_window(root)
        for name in reversed(classes):
            win.unregister_class(name, module)
        for handle in brushes:
            delete(handle)


def active_name():
    h = win.open_input_desktop(0, False, 1)
    if not h:
        return None
    try:
        return win.user_object_name(h)
    finally:
        win.close_desktop(h)


def _exercise(exe, proof, root, *, measure_hide=False, disable_transitions=False):
    version = win.build_record(exe)['version_probe']
    check(version.get('exit_code') == 0 and version['stdout'] == 'HarborDesk Dock 0.6.0-preview.27', 'expected .27')
    proof.update(exe_sha256=ui.sha256(exe), version=version['stdout'], windows_build=sys.getwindowsversion().build,
                 script_sha256=ui.sha256(Path(__file__)))
    check(win.U.GetSystemMetrics(80) == 1, 'requires one physical monitor')
    token = secrets.token_hex(16)
    colours = palette(token)
    children = win.bind(win.U, 'EnumChildWindows', w.BOOL, w.HWND, ui.CB, w.LPARAM)

    with ui.PrivateDesktop() as s:
        env = ui.profile_environment(root/'profile'); dest = root/'现场色卡.png'
        back = win.open_input_desktop(0, False, 0x141)
        check(back, 'original input desktop unavailable')
        original = win.user_object_name(back); foreground = win.get_foreground()
        switched = False
        expired = threading.Event()
        def restore_if_ours():
            if active_name() == s.name:
                check(win.switch_desktop(back), 'cannot restore original desktop')
        def watchdog():
            expired.set(); restore_if_ours()
        guard = threading.Timer(40, watchdog); guard.daemon = True
        try:
            check(original.casefold() == 'default' and foreground, 'original desktop not interactive')
            art = s.spawn(sys.executable, ('-B', Path(__file__).resolve(), '--fixture', token), env)
            top = ui.wait_for(lambda: s.windows('HarborPixels.'+token, art.pid, visible_only=True), 'no fixture')[0]
            rect = w.RECT(); check(ui.GET_RECT(top, c.byref(rect)), 'fixture has no bounds')
            size = rect.right, rect.bottom
            check((rect.left, rect.top) == (0, 0) and size == (win.U.GetSystemMetrics(0), win.U.GetSystemMetrics(1)), 'fixture does not cover the monitor')
            # Create the editor while the owned desktop is still noninput so
            # its registered test thread can isolate TSF before the first HWND.
            # Keep the colour card above it until composed pixels are checked;
            # the editor itself is never warmed up with an extra hide/show.
            set_pos = win.bind(win.U, 'SetWindowPos', w.BOOL, w.HWND, w.HWND,
                               c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
            check(set_pos(top, -1, 0, 0, 0, 0, 0x13), 'cannot cover the editor with the fixture')
            editor = s.spawn(exe, ('--capture',), env)
            panel = ui.wait_for(lambda: s.windows(ui.PANEL_CLASS, editor.pid, visible_only=True), 'editor not visible')[0]
            ui.snapshot_controls(panel)
            proof['test_ime_policy'] = 'registered_noninput_start_then_owned_desktop_activation'
            check(win.switch_desktop(s.desktop), 'cannot activate fixture desktop'); switched = True; guard.start()
            def owned():
                check(not expired.is_set() and active_name() == s.name, 'private desktop is no longer active')
            def observe(hwnd, label):
                owned()
                value = ui.message(top, SAMPLE, hwnd or 0)
                check(value, 'private fixture rejected sample')
                tags = [((value >> (i*4)) & 15) for i in range(8)]
                proof.setdefault('sample_checks', {})[label] = dict(centre=tags[:4], outer=tags[4:])
                return tags == [1, 2, 3, 4]*2
            ui.wait_for(lambda: observe(top, 'fixture_window') and observe(0, 'composed_fixture'), 'fixture not visible on screen'); proof['fixture_covered_monitor'] = True
            check(set_pos(top, -2, 0, 0, 0, 0, 0x13), 'cannot release fixture topmost position')
            check(set_pos(panel, 0, 0, 0, 0, 0, 0x13), 'cannot raise the owned editor')
            check(win.set_foreground(panel), 'cannot activate the owned editor')
            allowed = {art.pid, editor.pid}
            check(all(ui.pid(h) in allowed for h in s.windows(visible_only=True)), 'unowned visible window on the test desktop')
            def editor_composed():
                observe(0, 'composed_editor_before_capture')
                sample = proof['sample_checks']['composed_editor_before_capture']
                return (all(tag != tile for tile, tag in enumerate(sample['centre'], 1))
                        and sample['outer'] == [1, 2, 3, 4])
            ui.wait_for(editor_composed, 'editor never composed over the fixture')
            proof['editor_occluded_fixture'] = True
            if disable_transitions:
                # Only the test-owned editor HWND on the disposable desktop. Unlike
                # changing a system animation setting this flag dies with the HWND.
                dwm = c.WinDLL('dwmapi')
                setter = win.bind(dwm, 'DwmSetWindowAttribute', c.c_long, w.HWND, w.DWORD, c.c_void_p, w.DWORD)
                getter = win.bind(dwm, 'DwmGetWindowAttribute', c.c_long, w.HWND, w.DWORD, c.c_void_p, w.DWORD)
                value, actual = w.BOOL(1), w.BOOL(0)
                check(ui.pid(panel) == editor.pid and setter(panel, 3, c.byref(value), c.sizeof(value)) == 0,
                      'DWM did not accept the editor-only transition diagnostic')
                # Some Windows builds support setting but not querying this attribute.
                hr = getter(panel, 3, c.byref(actual), c.sizeof(actual))
                proof['transition_diagnostic'] = {'set_succeeded': True, 'readable': hr == 0,
                                                  'enabled': bool(actual.value) if hr == 0 else None}
                check(hr != 0 or actual.value != 0, 'DWM did not retain the diagnostic setting')
            if measure_hide:
                # Diagnostic only: measure ordinary SW_HIDE against the composed
                # private screen. Do not feed a warmed-up window into acceptance.
                show_async = win.bind(win.U, 'ShowWindowAsync', w.BOOL, w.HWND, c.c_int)
                ui.wait_for(lambda: not observe(0, 'fixture_occluded'), 'editor never covered the colour samples')
                start = time.monotonic(); check(show_async(panel, 0), 'hide request failed')
                ui.wait_for(lambda: not ui.VISIBLE(panel), 'hide not processed')
                ui.wait_for(lambda: observe(0, 'fixture_after_plain_hide'), 'fixture did not return after SW_HIDE', 4)
                proof['hide_to_fixture_ms'] = round((time.monotonic()-start)*1000, 1)
                check(ui.POST(panel, 0x10, 0, 0), 'cannot close hidden editor'); s.finished(editor, 'editor close')
                check(ui.POST(top, 0x10, 0, 0), 'cannot close fixture'); s.finished(art, 'fixture close')
                return
            owned(); ui.message(ui.GET_CHILD(panel, ui.CAPTURE), 0xf5)  # BM_CLICK
            ui.wait_for(lambda: not ui.VISIBLE(panel), 'capture never hid editor', 1)
            observe(0, 'composed_while_hiding')
            ui.wait_for(lambda: ui.VISIBLE(panel) and ui.ENABLED(ui.GET_CHILD(panel, ui.SAVE)), 'capture not returned')
            ui.wait_for(lambda: observe(ui.GET_CHILD(panel, ui.CANVAS), 'returned_preview'), 'preview did not show the fixture')
            proof['real_capture_preview_matched'] = True
            check(not dest.exists(), 'file before Save As'); owned()
            check(ui.POST(ui.GET_CHILD(panel, ui.SAVE), 0xf5, 0, 0), 'cannot open Save As')
            dlg = ui.wait_for(lambda: next((h for h in s.windows('#32770', editor.pid, visible_only=True)
                                           if ui.text(h) == '另存 PNG（须使用新文件名）'), None), 'native Save As absent')
            def filename_control():
                edits, observed = [], []
                @ui.CB
                def visit(h, _):
                    if ui.class_name(h).casefold() == 'edit':
                        # With file extensions hidden the shell presents the stem.
                        # Do not record contents of search boxes or folder paths.
                        value = ui.text(h)
                        match = value.casefold() in ('harbordesk-capture', 'harbordesk-capture.png')
                        observed.append(dict(control_id=ui.GET_ID(h), matches_initial_name=match, empty=not value,
                                             visible=bool(ui.VISIBLE(h)), enabled=bool(ui.ENABLED(h))))
                        if match and ui.VISIBLE(h) and ui.ENABLED(h): edits.append(h)
                    return True
                children(dlg, visit, 0)
                proof['dialog_edit_controls'] = observed
                return edits[0] if len(edits) == 1 else None
            edit = ui.wait_for(filename_control, 'native PNG filename edit not identified')
            enter_native_filename(edit, dest)
            owned()
            save_button = ui.GET_CHILD(dlg, 1)
            check(save_button and ui.pid(save_button) == editor.pid
                  and ui.class_name(save_button).casefold() == 'button' and ui.ENABLED(save_button),
                  'native Save As button unavailable')
            proof['save_confirmation'] = 'native_idok_button_bm_click'
            check(ui.POST(save_button, 0xf5, 0, 0), 'cannot confirm Save As')
            try:
                ui.wait_for(lambda: dest.exists() and not ui.IS_WINDOW(dlg), 'PNG was not saved', 9)
            except ui.Failure:
                proof['save_timeout'] = dict(
                    dialog_exists=bool(ui.IS_WINDOW(dlg)),
                    destination_exists=dest.exists(),
                    filename_matches=bool(ui.IS_WINDOW(edit) and ui.text(edit) == str(dest)),
                    dialog_is_foreground=win.get_foreground() == dlg,
                    panel_status=ui.text(ui.GET_CHILD(panel, ui.STATUS)),
                    owned_dialog_titles=[ui.text(h) for h in s.windows('#32770', editor.pid, visible_only=True)],
                )
                raise
            # The no-clobber exporter publishes an already-closed complete file.
            decoded = decoded_png(dest, size, colours)
            proof.update(real_save_as=True, unicode_filename=True, pixels_compared=size[0]*size[1],
                         monitor_pixels=list(size), synthetic_palette_rgb=colours, decoded_rgba_sha256=decoded,
                         entire_png_matches_fixture=True, fixture_png_sha256=ui.sha256(dest))
            check(ui.POST(panel, 0x10, 0, 0), 'cannot close editor'); s.finished(editor, 'editor close')
            check(ui.POST(top, 0x10, 0, 0), 'cannot close fixture'); s.finished(art, 'fixture close')
            s.empty_job()
            proof['job_active_after_close'] = s.active_processes()
            check(proof['job_active_after_close'] == 0, 'test child processes remained'); proof['normal_exit'] = True
        finally:
            guard.cancel()
            if switched:
                guard.join(); restore_if_ours()
                proof['input_desktop_restored'] = active_name() == original
                if proof['input_desktop_restored'] and win.get_foreground() != foreground and win.is_window(foreground):
                    win.set_foreground(foreground)
                    deadline = time.monotonic() + 1
                    while win.get_foreground() != foreground and time.monotonic() < deadline:
                        time.sleep(.025)
                proof['foreground_restored'] = win.get_foreground() == foreground
            win.close_desktop(back)
        check(not expired.is_set() and proof['input_desktop_restored'] and proof['foreground_restored'], 'desktop/foreground restoration')
def exercise(exe, proof, *, measure_hide=False, disable_transitions=False):
    temporary = tempfile.TemporaryDirectory(prefix='HarborCaptureReal-')
    root = Path(temporary.name)
    original_hash = ui.sha256(exe)
    try:
        _exercise(exe, proof, root, measure_hide=measure_hide, disable_transitions=disable_transitions)
    finally:
        temporary.cleanup()
        proof.update(temporary_profile_removed=not root.exists(), export_file_removed=not (root/'现场色卡.png').exists(),
                     binary_unchanged=ui.sha256(exe)==original_hash)
    check(proof['temporary_profile_removed'] and proof['binary_unchanged'], 'temporary profile or executable changed')


if __name__ == '__main__':
    if len(sys.argv) == 3 and sys.argv[1] == '--fixture':
        fixture(sys.argv[2]); sys.exit(0)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path); parser.add_argument('new_report', type=Path)
    parser.add_argument('--activate-fixture-desktop', action='store_true', required=True)
    diag = parser.add_mutually_exclusive_group()
    diag.add_argument('--diagnose-hide-only', action='store_true')
    diag.add_argument('--diagnose-editor-transitions', action='store_true', help='disable DWM hide/show transitions only on this test editor')
    args = parser.parse_args(); report = {'passed': False, 'kind': 'hide_diagnostic' if args.diagnose_hide_only else
        'editor_transition_diagnostic' if args.diagnose_editor_transitions else 'real_capture_and_export'}
    win.bind(win.U, 'SetThreadDpiAwarenessContext', c.c_void_p, c.c_void_p)(c.c_void_p(-4))
    with args.new_report.open('x', encoding='utf8') as stream:
        try:
            exercise(args.exe.resolve(strict=True), report, measure_hide=args.diagnose_hide_only,
                     disable_transitions=args.diagnose_editor_transitions)
            check(report.get('input_desktop_restored') and report.get('foreground_restored'), 'desktop restoration')
            if report['kind']=='real_capture_and_export':
                verify(dict(report, passed=True), report['exe_sha256'])
            report['passed'] = True
        except Exception as error:
            report['failure'] = dict(type=type(error).__name__, reason=str(error))
            raise
        finally:
            json.dump(report, stream, indent=2); stream.write('\n')
    print(json.dumps(report))
