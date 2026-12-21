""".29/.28 开发集成：私有未激活桌面、临时 profile、真实菜单与 GPU 绘制像素。

python -B -X utf8 tools/theme29-native/theme_smoke.py EXE PREVIOUS NEW_JSON
    --previous-proof FREEZE28 --candidate-proof FREEZE29 [--snapshots NEW_DIR]

仅接受准确的相邻开发冻结证明。成功 JSON 不含本地路径。
参考：Lume DockAppearance/dock_session 独立材质与几何；application_settings
的 uiTheme 两值。GlassBoard MenuTheme.Palette/Apply、DockWindow.ConfigureGlass
将配色用于实际底色。两者均没有 HarborDock 的相邻版本像素验收协议。
"""
from __future__ import annotations

import argparse
import contextlib
import ctypes as c
import hashlib
import json
import os
import re
import struct
import sys
import tempfile
import subprocess
import uuid
from unittest.mock import patch
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from settings_panel_smoke import (Native, Failure, require, file_state, read_json,
                                 sha256, DOCK)

CURRENT = "HarborDesk Dock 0.6.0-preview.29"
PREVIOUS = "HarborDesk Dock 0.6.0-preview.28"
CONFIG = Path("HarborDesk/Theme/dock-theme-v1.json")
LEGACY = (Path("HarborDesk/Appearance/dock-v1.json"), Path("HarborDesk/Dock/dock-startup-v1.json"))
IDS = (170, 171, 172)
CHECKS = frozenset({
    "frozen_adjacent_binaries", "native_theme_check", "inherited_self_check", "menu_ids",
    "empty_read_clear_no_write", "two_actual_plate_palettes", "same_value_no_rewrite",
    "unchanged_icon_pixels", "restart_preserves_render", "rollback28_preserves_sidecar",
    "rollback28_real_material_writes", "return29_preserves_theme_and_material",
    "edge_theme_geometry", "clear_restores_original_pixels", "invalid_records_preserved",
    "stale_window_conflict", "cli_explicit_set_clear", "deterministic_qa_ignores_profile",
    "original_matches28_gpu_pixels", "inherited_panels", "normal_close_no_residue",
    "foreground_unchanged", "binary_unchanged",
})


def proof_matches(proof, expected, digest):
    require(proof.get("version") == expected, "freeze_wrong_version")
    require(proof.get("proof_kind") == "development-freeze" and proof.get("frozen") is True
            and proof.get("released") is False, "explicit_development_freeze_required")
    require(proof.get("binary_sha256") == digest, "freeze_wrong_binary")
    require(isinstance(proof.get("source_manifest_sha256"), str)
            and re.fullmatch(r"[0-9a-f]{64}", proof["source_manifest_sha256"]), "source_manifest_binding_missing")


def complete(report):
    require(set(report["checks"]) == CHECKS and all(report["checks"].values()), "native_evidence_incomplete")
    report.update(passed=True, status="DEVELOPMENT_PASS", release_qualification=False)
    return report


class Pixels:
    def __init__(self, width, height, data):
        require(width > 0 and height > 0 and len(data) == width * height * 4, "pixel_dimensions_invalid")
        self.width, self.height, self.data = width, height, data

    def crop(self, box):
        l, t, r, b = box
        require(0 <= l < r <= self.width and 0 <= t < b <= self.height, "pixel_crop_invalid")
        return b"".join(self.data[(y * self.width + l) * 4:(y * self.width + r) * 4] for y in range(t, b))

    def dip(self, box):
        scale = min(self.width / 860, self.height / 330)
        ox, oy = (self.width - 860 * scale) / 2, (self.height - 330 * scale) / 2
        return self.crop(tuple(round(value * scale + (ox if i % 2 == 0 else oy)) for i, value in enumerate(box)))

    def canvas(self):
        return self.dip((0, 0, 860, 260))

    def save(self, path):
        header = struct.pack("<2sIHHI", b"BM", 54 + len(self.data), 0, 0, 54)
        dib = struct.pack("<IiiHHIIiiII", 40, self.width, -self.height, 1, 32, 0, len(self.data), 0, 0, 0, 0)
        with path.open("xb") as stream:
            stream.write(header + dib + self.data)


def changed_pixels(first, second):
    require(len(first) == len(second) and len(first) % 4 == 0, "pixel_compare_size_mismatch")
    return sum(first[i:i+3] != second[i:i+3] for i in range(0, len(first), 4))


class ThemeNative(Native):
    def __init__(self):
        super().__init__()
        w, b = self.w, self.a.bind
        g = c.WinDLL("gdi32", use_last_error=True)
        self.client = b(self.a.U, "GetClientRect", w.BOOL, w.HWND, c.c_void_p)
        self.frames = {}
        self.serial = 0
        self.deleteobject = b(g, "DeleteObject", w.BOOL, w.HANDLE)
        self.region = b(g, "CreateRectRgn", w.HANDLE, c.c_int, c.c_int, c.c_int, c.c_int)
        self.windowregion = b(self.a.U, "GetWindowRgn", c.c_int, w.HWND, w.HANDLE)
        self.regiondata = b(g, "GetRegionData", w.DWORD, w.HANDLE, w.DWORD, c.c_void_p)

    @contextlib.contextmanager
    def launched(self, exe, local, args, cls, **_):
        a = self.a
        name = "HarborThemeQA-" + uuid.uuid4().hex
        desktop = a.create(name, None, None, 0, 0x10000000, None)
        require(desktop, "theme_private_desktop_creation_failed")
        proc, hwnd = a.Proc(), 0
        try:
            startup = a.Startup()
            startup.cb, startup.lpDesktop = c.sizeof(startup), name
            startup.dwFlags, startup.wShowWindow = 1, 4
            command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *args]))
            environment = dict(self.environment(local), HARBOR_THEME_QA_DESKTOP=name)
            with patch.dict(os.environ, environment):
                require(a.launch(str(exe), command, None, None, False, 0, None, str(exe.parent),
                                 c.byref(startup), c.byref(proc)), "owned_process_launch_failed")
            from settings_panel_smoke import wait_for
            hwnd = wait_for(lambda: next(iter(self.windows(desktop, cls, proc.pid)), 0), "owned_window_missing", 20)
            wait_for(lambda: a.visible(hwnd), "owned_window_not_visible")
            self.ready(hwnd, proc.hProcess, cls)
            self.frames[hwnd] = local / "temp/theme29-frames"
            try:
                yield hwnd, desktop, proc.pid
            finally:
                self.frames.pop(hwnd, None)
                self.close_process(hwnd, proc.hProcess, desktop, cls, proc.pid)
        finally:
            if proc.hProcess:
                if a.wait(proc.hProcess, 0) == 258:
                    a.terminate(proc.hProcess, 1)
                    a.wait(proc.hProcess, 5000)
                if proc.hThread: a.release(proc.hThread)
                a.release(proc.hProcess)
            a.close(desktop)

    def pixels(self, hwnd):
        require(hwnd in self.frames, "pixel_window_not_owned")
        self.serial += 1
        path = self.frames[hwnd] / f"frame-{self.serial}.bmp"
        require(not path.exists(), "pixel_output_must_be_new")
        # Read back the same Live::draw buffer used by this real interactive HWND.
        # No foreign memory HDC and no screen/window capture on the input desktop.
        require(self.msg(hwnd, 0x825A, self.serial) == 1, "owned_gpu_capture_failed")
        raw = path.read_bytes()
        require(len(raw) >= 54 and raw[:2] == b"BM", "owned_frame_invalid_bmp")
        offset = struct.unpack_from("<I", raw, 10)[0]
        width, height, planes, bits = struct.unpack_from("<iiHH", raw, 18)
        require(offset == 54 and height < 0 and planes == 1 and bits == 32, "owned_frame_invalid_format")
        data = raw[offset:]
        require(len(set(data)) > 64, "current_client_black_or_empty")
        return Pixels(width, -height, data)

    def shape(self, hwnd):
        handle = self.region(0, 0, 0, 0)
        require(handle, "owned_region_create_failed")
        try:
            require(self.windowregion(hwnd, handle) > 1, "edge_region_missing")
            size = self.regiondata(handle, 0, None)
            require(0 < size <= 1024 * 1024, "edge_region_size_invalid")
            data = c.create_string_buffer(size)
            require(self.regiondata(handle, size, data) == size, "edge_region_read_failed")
            return bytes(data)
        finally:
            self.deleteobject(handle)


def set_theme(n, hwnd, ident):
    require(ident in IDS, "theme_command_invalid")
    n.msg(hwnd, 0x111, ident)


def check_selected(n, hwnd, ident):
    rows = {key: flags for key, _, flags in n.menu_rows(n.menu(hwnd, 1))}
    require(all(key in rows for key in IDS), "theme_native_menu_missing")
    require(all(bool(rows[key] & 8) == (key == ident) for key in IDS), "theme_native_checks_wrong")


def cli(n, exe, local, *args):
    result = n.cli(exe, local, args, timeout=90)
    require(result.code == 0, "owned_cli_failed")
    return result.stdout


def validate_bmps(root):
    files = sorted(root.glob("*.bmp"))
    require(len(files) == 12, "gpu_frame_inventory_incomplete")
    return {path.name: sha256(path) for path in files}


def verify(args):
    exe, previous = args.exe.resolve(strict=True), args.previous.resolve(strict=True)
    start = (sha256(exe), sha256(previous))
    proof_matches(read_json(args.candidate_proof), CURRENT, start[0])
    proof_matches(read_json(args.previous_proof), PREVIOUS, start[1])
    if args.snapshots:
        args.snapshots.mkdir(parents=True, exist_ok=False)
    report = {"schema_version": 1, "mode": "development-freeze", "passed": False,
              "release_qualification": False, "candidate_sha256": start[0], "previous_sha256": start[1],
              "candidate_proof_sha256": sha256(args.candidate_proof),
              "previous_proof_sha256": sha256(args.previous_proof),
              "checks": {"frozen_adjacent_binaries": True}}
    global LAST_REPORT
    LAST_REPORT = report
    n, checks = ThemeNative(), report["checks"]
    foreground = n.foreground()
    with tempfile.TemporaryDirectory(prefix="harbor-theme-native-") as temp:
        root, local = Path(temp), Path(temp) / "profile"
        require(cli(n, exe, local, "--version") == CURRENT and cli(n, previous, local, "--version") == PREVIOUS,
                "actual_adjacent_versions_wrong")
        require("PASS" in cli(n, exe, local, "--theme-check"), "hidden_theme_check_not_passed")
        checks["native_theme_check"] = True
        require("PASS" in cli(n, exe, local, "--self-check"), "inherited_self_check_failed")
        checks["inherited_self_check"] = True
        path = local / CONFIG
        require(cli(n, exe, local, "--theme") == "original" and not path.exists(), "theme_read_created_file")
        with n.launched(exe, local, ("--windowed",), DOCK) as (h, _, _):
            rows = n.menu_rows(n.menu(h, 1))
            require([key for key, _, _ in rows if key in IDS] == list(IDS), "theme_menu_not_unique")
            checks["menu_ids"] = True
            panels = n.menu_rows(n.menu(h, 2))
            require({*range(151, 166), 168, 169} <= {key for key, _, _ in panels}, "inherited_panels_lost")
            checks["inherited_panels"] = True
            original = n.pixels(h)
            set_theme(n, h, 172)
            require(not path.exists(), "empty_clear_created_file")
            checks["empty_read_clear_no_write"] = True
            set_theme(n, h, 170)
            check_selected(n, h, 170)
            dark = n.pixels(h)
            before = file_state(path)
            set_theme(n, h, 170)
            require(file_state(path) == before, "same_theme_rewrote_file")
            checks["same_value_no_rewrite"] = True
            set_theme(n, h, 171)
            light = n.pixels(h)
            roi = (245, 145, 610, 150)
            count = changed_pixels(dark.dip(roi), light.dip(roi))
            require(count > len(dark.dip(roi)) // 8, "actual_plate_palettes_not_distinct")
            require(dark.dip((245, 115, 250, 120)) == light.dip((245, 115, 250, 120)),
                    "opaque_icon_pixels_changed")
            checks["two_actual_plate_palettes"] = checks["unchanged_icon_pixels"] = True
            set_theme(n, h, 170)
            if args.snapshots:
                for name, pixels in (("original", original), ("dark-violet", dark), ("light-blue", light)):
                    pixels.save(args.snapshots / f"{name}.bmp")
        saved = file_state(path)
        with n.launched(exe, local, ("--windowed",), DOCK) as (h, _, _):
            check_selected(n, h, 170)
            require(n.pixels(h).canvas() == dark.canvas(), "restart_render_lost_palette")
        require(file_state(path) == saved, "restart_rewrote_theme")
        checks["restart_preserves_render"] = True
        with n.launched(previous, local, ("--windowed",), DOCK) as (h, _, _):
            require(not ({key for key, _, _ in n.menu_rows(n.menu(h, 1))} & set(IDS)), "previous_has_theme_menu")
            n.msg(h, 0x111, 102)
            n.msg(h, 0x111, 166)
            require(read_json(local / LEGACY[0]) == {"version": 1, "preset": "frosted"}, "previous_real_save_failed")
        require(file_state(path) == saved, "rollback28_changed_theme")
        checks["rollback28_preserves_sidecar"] = checks["rollback28_real_material_writes"] = True
        legacy = tuple(file_state(local / p) for p in LEGACY)
        with n.launched(exe, local, ("--windowed",), DOCK) as (h, _, _):
            check_selected(n, h, 170)
            require(n.menustate(n.menu(h, 0), 102, 0) & 8, "return29_did_not_read28_material")
            checks["return29_preserves_theme_and_material"] = True
            n.msg(h, 0x111, 113)
            shape = n.shape(h)
            edge_dark = n.pixels(h)
            set_theme(n, h, 171)
            require(n.shape(h) == shape, "theme_changed_edge_hit_region")
            edge_light = n.pixels(h)
            require(changed_pixels(edge_dark.data, edge_light.data) > 1000, "edge_palette_not_drawn")
            if args.snapshots:
                edge_dark.save(args.snapshots / "edge-dark-violet.bmp")
                edge_light.save(args.snapshots / "edge-light-blue.bmp")
            set_theme(n, h, 170)
            require(n.shape(h) == shape, "theme_changed_edge_geometry")
            n.msg(h, 0x111, 113)
            checks["edge_theme_geometry"] = True
            set_theme(n, h, 172)
            n.msg(h, 0x111, 103)
            require(n.pixels(h).canvas() == original.canvas(), "clear_did_not_restore_original_pixels")
            checks["clear_restores_original_pixels"] = True
        require(tuple(file_state(local / p) for p in LEGACY) == legacy, "theme_changed_legacy_preferences")

        for index, data in enumerate((b"{broken", b'{"version":0,"theme":null}',
                                     b'{"version":2,"future":true}', b'{"version":1,"theme":"unknown"}')):
            guard = root / f"guard{index}"
            target = guard / CONFIG
            target.parent.mkdir(parents=True)
            target.write_bytes(data)
            before = file_state(target)
            result = n.cli(exe, guard, ("--theme", "light-blue"))
            require(result.code != 0, "invalid_theme_cli_succeeded")
            with n.launched(exe, guard, ("--windowed",), DOCK) as (h, _, _):
                rows = {ident: flags for ident, _, flags in n.menu_rows(n.menu(h, 1))}
                require(all(rows[ident] & 1 for ident in IDS), "invalid_theme_menu_writable")
                require(n.pixels(h).canvas() == original.canvas(), "invalid_theme_did_not_use_original_pixels")
                for ident in IDS: set_theme(n, h, ident)
            require(file_state(target) == before, "invalid_theme_bytes_overwritten")
        checks["invalid_records_preserved"] = True

        cli(n, exe, local, "--theme", "dark-violet")
        with n.launched(exe, local, ("--windowed",), DOCK) as (h, _, _):
            cli(n, exe, local, "--theme", "light-blue")
            external = file_state(path)
            set_theme(n, h, 170)
            require(file_state(path) == external, "stale_window_overwrote_external_theme")
            check_selected(n, h, 171)
            require(any("并发冲突" in label for _, label, _ in n.menu_rows(n.menu(h, 1))),
                    "stale_conflict_feedback_not_visible")
        checks["stale_window_conflict"] = True
        require(cli(n, exe, local, "--theme", "original") == "original", "cli_clear_failed")
        require(cli(n, exe, local, "--theme", "dark-violet") == "dark-violet", "cli_set_failed")
        checks["cli_explicit_set_clear"] = True
        before = file_state(path)
        with n.launched(exe, local, ("--windowed",), DOCK) as (h, _, _):
            check_selected(n, h, 170)
        require(file_state(path) == before, "reopen_after_cli_rewrote_theme")

        cli(n, previous, local, "--gpu-frames", str(root / "gpu28"))
        cli(n, exe, local, "--gpu-frames", str(root / "gpu29"))
        frames28, frames29 = validate_bmps(root / "gpu28"), validate_bmps(root / "gpu29")
        require(frames28 == frames29, "original29_gpu_differs28")
        report["equal_original_frame_sha256"] = frames28
        checks["original_matches28_gpu_pixels"] = checks["deterministic_qa_ignores_profile"] = True
    require(n.foreground() == foreground, "foreground_changed")
    checks["foreground_unchanged"] = True
    checks["normal_close_no_residue"] = n.clean_exits >= 10
    require((sha256(exe), sha256(previous)) == start, "frozen_binary_changed")
    require(sha256(args.candidate_proof) == report["candidate_proof_sha256"]
            and sha256(args.previous_proof) == report["previous_proof_sha256"], "frozen_proof_changed")
    checks["binary_unchanged"] = True
    report.update(normal_process_exits=n.clean_exits, real_plate_changed_pixels=count)
    return complete(report)


def parser():
    result = argparse.ArgumentParser(description=__doc__)
    result.add_argument("exe", type=Path)
    result.add_argument("previous", type=Path)
    result.add_argument("report", type=Path)
    result.add_argument("--previous-proof", type=Path, required=True)
    result.add_argument("--candidate-proof", type=Path, required=True)
    result.add_argument("--snapshots", type=Path)
    return result


def main():
    args = parser().parse_args()
    require(not args.report.exists(), "report_must_be_new")
    try:
        report = verify(args)
    except Exception as error:
        if not isinstance(error, Failure):
            import traceback
            traceback.print_exc()
        report = dict(globals().get("LAST_REPORT", {}), **{"passed": False, "status": "FAIL", "release_qualification": False,
                  "error": str(error) if isinstance(error, Failure) else type(error).__name__})
    with args.report.open("x", encoding="utf-8") as stream:
        json.dump(report, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
    print(json.dumps(report, ensure_ascii=False))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
