"""Dock 启动材质黑盒回归：私有桌面、临时 LOCALAPPDATA、真实原生菜单。

运行候选件：
  python -B -X utf8 tools/dock_appearance_smoke.py <.24 EXE> --previous <.23 EXE>
      --report <新 JSON> [--snapshot <新 PNG>]
  python -B -X utf8 tools/dock_appearance_smoke.py <.25 EXE> --previous <真实 .24 EXE>
      --previous-has-appearance --report <新 JSON> [--snapshot <新 PNG>]
  python -B -X utf8 tools/dock_appearance_smoke.py <.26 EXE> --previous <真实 .25 EXE>
      --previous-has-appearance --previous-preview 25 --report <新 JSON>
  python -B -X utf8 tools/dock_appearance_smoke.py <.27 EXE> --previous <真实 .26 EXE>
       --previous-has-appearance --previous-preview 26 --report <新 JSON>
独立验证脚本（不执行产品 EXE）：
  python -B -X utf8 tools/dock_appearance_smoke.py --self-test --report <新 JSON>

101/102/103 来自 dock-preview/src/window.rs 和 window/input.rs：透明/磨砂/液态。
166/167 是 .24 起的保存/清除契约。v1 结构来自 dock-appearance/README.md；
清除保存写入 preset:null，下次启动恢复产品默认液态。
--previous-has-appearance 选择严格的 .25→.24 相邻版本读写契约；
省略时保留 .24→.23 的 24 场景，新模式增加旧版真实保存后新版读回。
"""

from __future__ import annotations

import argparse
import concurrent.futures
import contextlib
import ctypes as c
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import unittest
import uuid
from ctypes import wintypes as w
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path


CONFIG = Path("HarborDesk/Appearance/dock-v1.json")
MATERIALS = {101: ("transparent", "透明"), 102: ("frosted", "磨砂"), 103: ("liquid", "液态")}
MATERIAL_IDS = {preset: ident for ident, (preset, _) in MATERIALS.items()}
DEFAULT = "liquid"
SAVE, CLEAR = 166, 167
PREFERENCE_LABELS = {SAVE: "将当前材质用于下次启动", CLEAR: "清除启动材质"}
MF_CHECKED, MF_DISABLED, MF_HILITE = 8, 3, 0x80
WM_KEYDOWN, WM_KEYUP, WM_CANCELMODE = 0x100, 0x101, 0x1F
WM_CONTEXTMENU, WM_SYSCOMMAND, SC_KEYMENU = 0x7B, 0x112, 0xF100
VK_DOWN, VK_RETURN, VK_F8 = 0x28, 0x0D, 0x77


class GuiThreadInfo(c.Structure):
    _fields_ = [("size", w.DWORD), ("flags", w.DWORD)] + [
        (name, w.HWND) for name in ("active", "focus", "capture", "menu", "move", "caret")
    ] + [("caret_rect", w.RECT)]


def require(condition, description: str):
    if not condition:
        raise AssertionError(description)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for part in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(part)
    return digest.hexdigest()


@dataclass(frozen=True)
class FileState:
    data: bytes
    mtime_ns: int
    size: int
    identity: tuple[int, int]

    def evidence(self) -> dict:
        return {"sha256": hashlib.sha256(self.data).hexdigest(), "size": self.size,
                "mtime_ns": self.mtime_ns, "file_identity": list(self.identity)}


def file_state(path: Path) -> FileState | None:
    try:
        stat = path.stat()
    except FileNotFoundError:
        return None
    return FileState(path.read_bytes(), stat.st_mtime_ns, stat.st_size, (stat.st_dev, stat.st_ino))


def unchanged(path: Path, before: FileState | None, reason: str):
    require(file_state(path) == before, f"{reason}：配置字节/mtime/长度/文件身份改变")


def parse_preset(raw: bytes) -> str | None:
    def unique(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError("重复 JSON 字段")
            result[key] = value
        return result

    value = json.loads(raw.decode("utf-8"), object_pairs_hook=unique)
    if not isinstance(value, dict) or set(value) != {"version", "preset"}:
        raise ValueError("外观配置须包含且仅包含 version/preset")
    if type(value["version"]) is not int or value["version"] != 1:
        raise ValueError("外观配置不是 v1")
    preset = value["preset"]
    if preset is not None and (not isinstance(preset, str) or preset not in MATERIAL_IDS):
        raise ValueError("外观预设无效")
    return preset


def saved_preset(path: Path) -> str | None:
    return parse_preset(path.read_bytes())


def checked_material(items: list[dict]) -> str:
    for ident, (_, label) in MATERIALS.items():
        matches = [item for item in items if item["id"] == ident]
        require(len(matches) == 1, f"材质菜单缺失或重复 ID {ident}")
        require(matches[0]["label"].split("\t")[0].replace("&", "") == label,
                f"材质菜单 ID {ident} 标签与源码契约不符")
    checked = [item["id"] for item in items if item["id"] in MATERIALS and item["state"] & MF_CHECKED]
    require(len(checked) == 1, f"材质菜单须恰有一个选中项，实际 {checked}")
    return MATERIALS[checked[0]][0]


def preference_items(items: list[dict], has_appearance: bool, *, strict_labels=False) -> list[dict]:
    found = [item for item in items if item["id"] in (SAVE, CLEAR)]
    if has_appearance:
        require(sorted(item["id"] for item in found) == [SAVE, CLEAR], "缺少或重复外观菜单 166/167")
        require(all(item["label"].strip() for item in found), "外观保存/清除菜单标签为空")
        if strict_labels:
            for item in found:
                label = item["label"].split("\t")[0].replace("&", "")
                base = PREFERENCE_LABELS[item["id"]]
                valid = label == base
                if item.get("state", 0) & MF_DISABLED:
                    valid = label.startswith(base + "（不可用：") and label.endswith("）")
                elif item["id"] == CLEAR:
                    valid |= label == base + "（尚未保存）"
                require(valid, "外观保存/清除菜单标签与 .26/.25 契约不符")
    else:
        require(not found, "无外观偏好能力的回退件意外包含 166/167")
    return found


class NativeDock:
    """仅对 helper 启动的 Dock 和其同进程菜单发送普通 USER32 消息。"""

    def __init__(self):
        if os.name != "nt":
            raise RuntimeError("原生黑盒回归需要 Windows")
        import edge_startup_smoke as helper
        self.h = helper
        bind, user = helper.bind, helper.U
        self.post = bind(user, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
        self.set_desktop = bind(user, "SetThreadDesktop", w.BOOL, w.HANDLE)
        self.gui_info = bind(user, "GetGUIThreadInfo", w.BOOL, w.DWORD, c.POINTER(GuiThreadInfo))

    def run(self, exe, local, exercise, *, args=()):
        def on_private_desktop(dock, desktop):
            def work():
                require(self.set_desktop(desktop), "自测工作线程连接私有桌面失败")
                return exercise(dock, desktop)

            # 只连接本次新建桌面的工作线程；不切换用户的输入桌面。
            with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                return pool.submit(work).result()

        return self.h.run_dock(exe, local, args, on_private_desktop)

    def _version_output(self, exe, local, args=("--version",)):
        import msvcrt

        h = self.h
        name = "HarborAppearanceVersion-" + uuid.uuid4().hex
        desktop = h.create_desktop(name, None, None, 0, 0x10000000, None)
        require(desktop, "创建版本探针私有桌面失败")
        proc = h.Proc()
        try:
            with tempfile.TemporaryFile() as output, tempfile.TemporaryFile() as errors, open(os.devnull, "rb") as source:
                handles = [msvcrt.get_osfhandle(stream.fileno()) for stream in (source, output, errors)]
                for handle in handles:
                    os.set_handle_inheritable(handle, True)
                startup = h.Startup()
                startup.cb, startup.lpDesktop = c.sizeof(startup), name
                startup.dwFlags, startup.wShowWindow = 0x100 | 1, 0
                startup.hStdInput, startup.hStdOutput, startup.hStdError = handles
                env = dict(os.environ, LOCALAPPDATA=str(local.resolve()))
                environment = c.create_unicode_buffer("\0".join(
                    f"{key}={value}" for key, value in sorted(env.items(), key=lambda item: item[0].casefold())
                ) + "\0")
                command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *args]))
                try:
                    if not h.create_process(str(exe), command, None, None, True, 0x08000400,
                                            environment, str(exe.parent), c.byref(startup), c.byref(proc)):
                        raise c.WinError(c.get_last_error())
                finally:
                    for handle in handles:
                        os.set_handle_inheritable(handle, False)
                require(h.wait(proc.hProcess, 15_000) == 0, "私有桌面 --version 子进程超时")
                code = w.DWORD()
                require(h.exitcode(proc.hProcess, c.byref(code)), "读取 --version 退出码失败")
                output.seek(0)
                errors.seek(0)
                stderr = errors.read(4096).decode("utf-8", errors="replace").strip()
                require(code.value == 0, f"--version 子进程退出 {code.value}：{stderr}")
                return output.read(4096).decode("utf-8", errors="strict").strip()
        finally:
            if proc.hProcess:
                if h.wait(proc.hProcess, 0) == h.WAIT_TIMEOUT:
                    h.terminate(proc.hProcess, 1)
                    h.wait(proc.hProcess, 5000)
                if proc.hThread:
                    h.release(proc.hThread)
                h.release(proc.hProcess)
            h.close_desktop(desktop)

    def version(self, exe, local):
        version = self._version_output(exe, local)
        require(re.fullmatch(r"HarborDesk Dock \d+\.\d+\.\d+-preview\.\d+", version) is not None,
                "--version 返回值不符合 Dock 版本格式")
        return version

    def key(self, dock, key):
        self.h.message(dock, WM_KEYDOWN, key, 1)
        self.h.message(dock, WM_KEYUP, key, 0xC0000001)

    def edge(self, dock):
        return self.h.is_edge(dock)

    def shape(self, dock):
        rect, style, exstyle, menu = self.h.window_shape(dock)
        return {"rect": list(rect), "style": style, "exstyle": exstyle, "has_menu": bool(menu)}

    def f8(self, dock, expected_edge):
        self.key(dock, VK_F8)
        self.h.wait_for(lambda: self.edge(dock) if expected_edge else self.h.is_normal(dock),
                        "F8 切换贴边/普通窗口")

    def _post(self, dock, message, wp=0, lp=0):
        if not self.post(dock, message, wp, lp):
            raise c.WinError(c.get_last_error())

    def _in_menu(self, dock):
        info = GuiThreadInfo()
        info.size = c.sizeof(info)
        thread = self.h.getpid(dock, None)
        require(thread and self.gui_info(thread, c.byref(info)), "读取自测 GUI 线程状态失败")
        return bool(info.flags & (4 | 8 | 16))

    def _wait_menu_closed(self, dock, desktop):
        # popup 消失可以先于菜单循环退出；下一次按键须等两者均结束。
        self.h.wait_for(lambda: not self._popups(desktop, dock) and not self._in_menu(dock),
                        "原生菜单循环退出")

    def _popups(self, desktop, dock):
        pid = w.DWORD()
        require(self.h.getpid(dock, c.byref(pid)), "读取自测 Dock PID 失败")
        found = []

        @self.h.CB
        def visit(hwnd, _):
            other = w.DWORD()
            name = c.create_unicode_buffer(128)
            if (self.h.visible(hwnd) and self.h.getpid(hwnd, c.byref(other))
                    and other.value == pid.value
                    and self.h.getclass(hwnd, name, len(name)) and name.value == "#32768"):
                found.append(int(hwnd))
            return True

        require(self.h.enum(desktop, visit, 0), "枚举私有桌面菜单失败")
        return found

    def _items(self, menu):
        count = self.h.get_menu_item_count(menu)
        require(0 < count < 256, "原生菜单项数无效")
        items = []
        for index in range(count):
            label = c.create_unicode_buffer(512)
            self.h.get_menu_string(menu, index, label, len(label), 0x400)
            state = int(self.h.get_menu_state(menu, index, 0x400))
            require(state != 0xFFFFFFFF, "读取原生菜单状态失败")
            items.append({"index": index, "id": int(self.h.get_menu_item_id(menu, index)),
                          "label": label.value, "state": state})
        return items

    @contextlib.contextmanager
    def _menu(self, dock, desktop, section):
        self._wait_menu_closed(dock, desktop)
        expected = None
        if self.edge(dock):
            # 新 profile 的贴边默认锚点是外观图标；后续菜单操作保持该选择。
            # WM_MOUSELEAVE 清除合成悬停，不移动真实鼠标。
            self.h.message(dock, 0x2A3)
            self._post(dock, WM_CONTEXTMENU, dock, -1)
            source = "edge-context:appearance"
        else:
            root = self.h.get_menu(dock)
            require(root, "普通 Dock 缺少原生菜单栏")
            matches = [item for item in self._items(root) if section in item["label"]]
            require(len(matches) == 1, f"菜单栏缺少唯一的 {section} 菜单")
            target = matches[0]
            mnemonic = re.search(r"&([A-Za-z])", target["label"])
            require(mnemonic is not None, f"{section} 菜单缺少原生快捷字母")
            expected = self.h.get_submenu(root, target["index"])
            self._post(dock, WM_SYSCOMMAND, SC_KEYMENU, ord(mnemonic[1].lower()))
            source = f"menubar:{section}"
        try:
            popups = self.h.wait_for(lambda: self._popups(desktop, dock), "打开真实原生菜单")
            require(len(popups) == 1, "出现多个自测原生菜单")
            menu = self.h.message(popups[0], 0x1E1)  # MN_GETHMENU
            require(menu and (expected is None or menu == expected), "打开的 HMENU 与请求不符")
            yield menu, self._items(menu), source
        finally:
            if self._popups(desktop, dock) or self._in_menu(dock):
                # WM_CANCELMODE 只关闭菜单，避免 Dock 的 Esc=退出快捷键。
                self.h.message(dock, WM_CANCELMODE)
                self._wait_menu_closed(dock, desktop)

    def observe(self, dock, desktop, has_appearance=True):
        edge = self.edge(dock)
        with self._menu(dock, desktop, "材质") as (_, items, source):
            material = checked_material(items)
            controls = preference_items(items, has_appearance) if edge else None
            material_menu = [item for item in items if item["id"] in MATERIALS]
        if not edge:
            with self._menu(dock, desktop, "选项") as (_, items, _):
                controls = preference_items(items, has_appearance)
        return {"material": material, "edge": edge, "source": source,
                "material_menu": material_menu, "preference_menu": controls}

    def choose(self, dock, desktop, ident, *, disabled_ok=False):
        section = "材质" if ident in MATERIALS else "选项"
        with self._menu(dock, desktop, section) as (menu, items, source):
            matches = [item for item in items if item["id"] == ident]
            require(len(matches) == 1, f"原生菜单缺少唯一命令 {ident}")
            target = matches[0]
            record = {"command_id": ident, "label": target["label"], "source": source,
                      "index": target["index"], "state": target["state"]}
            if target["state"] & MF_DISABLED:
                require(disabled_ok, f"原生菜单命令 {ident} 已禁用")
                return dict(record, disabled=True, selected_from_live_menu=False)
            highlighted = []
            for _ in range(len(items) + 2):
                state = int(self.h.get_menu_state(menu, target["index"], 0x400))
                if state & MF_HILITE:
                    break
                before = [item["index"] for item in self._items(menu) if item["state"] & MF_HILITE]
                self._post(dock, WM_KEYDOWN, VK_DOWN, 1)
                def moved():
                    now = [item["index"] for item in self._items(menu) if item["state"] & MF_HILITE]
                    return now if now and now != before else None
                self.h.wait_for(moved, "真实菜单键盘高亮移动")
                highlighted.extend(item["id"] for item in self._items(menu) if item["state"] & MF_HILITE)
            require(self.h.get_menu_state(menu, target["index"], 0x400) & MF_HILITE,
                    f"原生菜单未高亮目标 {ident}，已观察高亮 {highlighted}")
            self._post(dock, WM_KEYDOWN, VK_RETURN, 1)
            self._wait_menu_closed(dock, desktop)
            return dict(record, disabled=False, selected_from_live_menu=True,
                        observed_highlight_ids=highlighted)

    def capture(self, dock, desktop, snapshot):
        from native_widget_probe import photograph
        return photograph(desktop, dock, snapshot)


class Scenario:
    def __init__(self, ui, exe, previous, root, proof, snapshot=None, *, previous_has_appearance=False,
                 strict_preference_labels=False):
        self.ui, self.exe, self.previous = ui, exe, previous
        self.root, self.proof, self.snapshot = root, proof, snapshot
        self.previous_has_appearance = previous_has_appearance
        self.strict_preference_labels = strict_preference_labels
        self.a, self.b = root / "profile-a", root / "profile-b"
        self.ca, self.cb = self.a / CONFIG, self.b / CONFIG

    def session(self, name, local, exercise, *, old=False):
        row = {"status": "running", "executable": "previous" if old else "candidate", "observations": []}
        self.proof["checks"][name] = row
        start = time.monotonic()
        try:
            result = self.ui.run(self.previous if old else self.exe, local,
                                 lambda dock, desk: exercise(dock, desk, row))
            row["status"] = "PASS"
            return result
        except Exception as error:
            row["status"], row["error_type"] = "FAIL", type(error).__name__
            raise
        finally:
            row["elapsed_seconds"] = round(time.monotonic() - start, 3)

    def observe(self, dock, desk, row, expected=None, *, old=False):
        observed = self.ui.observe(dock, desk, not old or self.previous_has_appearance)
        row["observations"].append(observed)
        if self.strict_preference_labels:
            preference_items(observed["preference_menu"], True, strict_labels=True)
        if expected is not None:
            require(observed["material"] == expected,
                    f"预期 {expected} 材质菜单选中，实际 {observed['material']}")
        return observed["material"]

    def select(self, dock, desk, row, ident, **kwargs):
        result = self.ui.choose(dock, desk, ident, **kwargs)
        row.setdefault("selections", []).append(result)
        return result

    def expect_saved(self, path, preset):
        deadline = time.monotonic() + 5
        while True:
            try:
                if saved_preset(path) == preset:
                    return
            except (OSError, ValueError):
                pass
            require(time.monotonic() < deadline, f"菜单操作未保存预期的 {preset!r} 预设")
            time.sleep(0.025)

    def reopen(self, name, local, expected, before, *, old=False, snapshot=False):
        cfg = local / CONFIG

        def exercise(dock, desk, row):
            require(not self.ui.edge(dock), "隔离 profile 的无参启动不是普通窗口")
            self.observe(dock, desk, row, expected, old=old)
            unchanged(cfg, before, name)
            shape = self.ui.shape(dock)
            self.ui.f8(dock, True)
            self.observe(dock, desk, row, expected, old=old)
            unchanged(cfg, before, "F8 不写外观偏好")
            self.ui.f8(dock, False)
            require(self.ui.shape(dock) == shape, "F8 未恢复原窗口边界/样式/菜单")
            self.observe(dock, desk, row, expected, old=old)
            if snapshot and self.snapshot is not None:
                row["snapshot"] = {"file": self.snapshot.name,
                                   "size_px": self.ui.capture(dock, desk, self.snapshot)}
            unchanged(cfg, before, "重开/观察/F8 不写外观偏好")

        self.session(name, local, exercise, old=old)
        unchanged(cfg, before, f"{name} 进程退出")

    def run(self):
        # 所有启动由 helper 新建从不激活的桌面；只对各自 HWND 操作。
        def transient(dock, desk, row):
            require(not self.ui.edge(dock), "初始 Dock 不是普通窗口")
            self.observe(dock, desk, row, DEFAULT)
            initial_shape = self.ui.shape(dock)
            for edge in (False, True):
                if edge:
                    self.ui.f8(dock, True)
                for ident, (preset, _) in MATERIALS.items():
                    self.select(dock, desk, row, ident)
                    self.observe(dock, desk, row, preset)
                    unchanged(self.ca, None, "材质菜单切换不隐式保存")
                for number, (preset, _) in enumerate(MATERIALS.values(), 1):
                    self.ui.key(dock, ord(str(number)))
                    self.observe(dock, desk, row, preset)
                    unchanged(self.ca, None, "1/2/3 不隐式保存")
            self.ui.f8(dock, False)
            require(self.ui.shape(dock) == initial_shape, "F8 不能恢复初始普通窗口")
            self.observe(dock, desk, row, DEFAULT)

        self.session("initial_and_transient_materials", self.a, transient)
        unchanged(self.ca, None, "新窗口退出不创建外观配置")
        require(not self.ca.parent.exists(), "瞬时材质操作创建了外观目录/锁")

        current = DEFAULT
        for ident, (preset, _) in MATERIALS.items():
            before = file_state(self.ca)

            def save_normal(dock, desk, row, ident=ident, preset=preset, before=before):
                self.observe(dock, desk, row, current)
                self.select(dock, desk, row, ident)
                unchanged(self.ca, before, "选择材质只改变当前会话")
                self.select(dock, desk, row, SAVE)
                self.expect_saved(self.ca, preset)
                self.observe(dock, desk, row, preset)
                first = file_state(self.ca)
                self.select(dock, desk, row, SAVE)
                unchanged(self.ca, first, "重复保存相同材质")
                row["saved_file"] = first.evidence()

            self.session(f"normal_save_{preset}", self.a, save_normal)
            current = preset
            self.reopen(f"restart_{preset}", self.a, preset, file_state(self.ca))

        before = file_state(self.ca)

        def save_edge(dock, desk, row):
            self.observe(dock, desk, row, current)
            shape = self.ui.shape(dock)
            self.ui.f8(dock, True)
            self.select(dock, desk, row, MATERIAL_IDS["frosted"])
            unchanged(self.ca, before, "贴边选择材质不隐式保存")
            self.select(dock, desk, row, SAVE)
            self.expect_saved(self.ca, "frosted")
            self.observe(dock, desk, row, "frosted")
            require(self.ui.edge(dock), "保存材质改变了贴边模式")
            self.ui.f8(dock, False)
            require(self.ui.shape(dock) == shape, "贴边保存后 F8 未恢复普通窗口")
            self.observe(dock, desk, row, "frosted")

        self.session("edge_context_save", self.a, save_edge)
        a_saved = file_state(self.ca)
        self.reopen("restart_edge_saved_material", self.a, "frosted", a_saved, snapshot=True)
        self.reopen("profile_b_initial_default", self.b, DEFAULT, None)

        def save_b(dock, desk, row):
            self.observe(dock, desk, row, DEFAULT)
            self.select(dock, desk, row, MATERIAL_IDS["transparent"])
            self.select(dock, desk, row, SAVE)
            self.expect_saved(self.cb, "transparent")
            unchanged(self.ca, a_saved, "profile B 保存影响 profile A")

        self.session("profile_b_save_independent_material", self.b, save_b)
        b_saved = file_state(self.cb)
        self.reopen("profile_b_restart", self.b, "transparent", b_saved)

        def rollback(dock, desk, row):
            expected = "frosted" if self.previous_has_appearance else DEFAULT
            row["expected_saved_material"] = expected
            self.observe(dock, desk, row, expected, old=True)
            for edge in (False, True):
                if edge:
                    self.ui.f8(dock, True)
                    self.observe(dock, desk, row, "transparent", old=True)
                self.select(dock, desk, row, MATERIAL_IDS["transparent"])
                self.observe(dock, desk, row, "transparent", old=True)
                unchanged(self.ca, a_saved, "回退读取/瞬时切换不得改写候选件保存的外观配置")
            self.ui.f8(dock, False)

        self.session("actual_previous_rollback", self.a, rollback, old=True)
        unchanged(self.ca, a_saved, "回退进程退出")
        shared_material = "frosted"
        if self.previous_has_appearance:
            def previous_save(dock, desk, row):
                self.observe(dock, desk, row, "frosted", old=True)
                row["file_before"] = a_saved.evidence()
                # 普通窗口和贴边都从真实 166 保存；最终透明不同于候选件原保存值和产品默认。
                for edge, preset in ((False, "liquid"), (True, "transparent")):
                    before = file_state(self.ca)
                    if edge:
                        self.ui.f8(dock, True)
                    self.select(dock, desk, row, MATERIAL_IDS[preset])
                    self.observe(dock, desk, row, preset, old=True)
                    unchanged(self.ca, before, "旧版选择材质仍不隐式保存")
                    selection = self.select(dock, desk, row, SAVE)
                    require(selection["selected_from_live_menu"] and not selection["disabled"],
                            "旧版 166 必须从真实可用菜单执行")
                    self.expect_saved(self.ca, preset)
                    saved = file_state(self.ca)
                    require(saved.data != before.data, "旧版真实保存未更改偏好字节")
                    row.setdefault("saved_files", []).append({"preset": preset, **saved.evidence()})
                    self.select(dock, desk, row, SAVE)
                    unchanged(self.ca, saved, "旧版同值保存不得重写")
                self.ui.f8(dock, False)
                self.observe(dock, desk, row, "transparent", old=True)

            self.session("previous_save_shared_preference", self.a, previous_save, old=True)
            a_saved, shared_material = file_state(self.ca), "transparent"
            require(saved_preset(self.ca) == shared_material, "旧版退出后未保留真实保存的偏好")
        self.reopen("return_to_candidate", self.a, shared_material, a_saved)
        unchanged(self.cb, b_saved, "回退与返回新版影响 profile B")

        for local, expected, edge in ((self.a, shared_material, True), (self.b, "transparent", False)):
            cfg = local / CONFIG
            name = "edge" if edge else "normal"

            def clear(dock, desk, row, local=local, expected=expected, edge=edge, cfg=cfg):
                self.observe(dock, desk, row, expected)
                if edge:
                    self.ui.f8(dock, True)
                self.select(dock, desk, row, CLEAR)
                self.expect_saved(cfg, None)
                row["live_material_after_clear"] = self.observe(dock, desk, row)
                require(self.ui.edge(dock) == edge, "清除外观保存改变了窗口模式")

            self.session(f"{name}_clear_saved_preference", local, clear)
            cleared = file_state(cfg)
            self.reopen(f"{name}_clear_restart_default", local, DEFAULT, cleared)
            unchanged(cfg, cleared, "已清除配置在重开后被隐式改写")

        for name, raw in (("corrupt", b'{"version":1,"preset":'),
                          ("future", b'{"version":2,"preset":"frosted"}\n')):
            local = self.root / name
            cfg = local / CONFIG
            cfg.parent.mkdir(parents=True)
            cfg.write_bytes(raw)
            before = file_state(cfg)

            def invalid(dock, desk, row, cfg=cfg, before=before, *, old=False):
                row["protected_file"] = before.evidence()
                self.observe(dock, desk, row, DEFAULT, old=old)
                for edge in (False, True):
                    if edge:
                        self.ui.f8(dock, True)
                    for ident, (preset, _) in MATERIALS.items():
                        self.select(dock, desk, row, ident)
                        self.observe(dock, desk, row, preset, old=old)
                    for ident in (SAVE, CLEAR):
                        self.select(dock, desk, row, ident, disabled_ok=True)
                        unchanged(cfg, before, "坏/未来偏好保存和清除须保留原文件")
                self.ui.f8(dock, False)

            self.session(f"{name}_read_only_current_materials_work", local, invalid)
            unchanged(cfg, before, "坏/未来偏好退出")
            if self.previous_has_appearance:
                self.session(f"{name}_rollback_previous", local,
                             lambda dock, desk, row: invalid(dock, desk, row, old=True), old=True)
                unchanged(cfg, before, "支持外观偏好的回退件不得改写坏/未来文件")
            else:
                self.reopen(f"{name}_rollback_previous", local, DEFAULT, before, old=True)
            self.reopen(f"{name}_return_and_restart", local, DEFAULT, before)


def expected_pair(*, previous_has_appearance=False, previous_preview=None):
    if previous_preview is None:
        return ("25", "24") if previous_has_appearance else ("24", "23")
    require(type(previous_preview) is int and previous_preview in (24, 25, 26) and previous_has_appearance,
            "--previous-preview 须为 24、25 或 26，并声明 --previous-has-appearance")
    return str(previous_preview + 1), str(previous_preview)


def validate_versions(candidate: str, previous: str, *, previous_has_appearance=False, previous_preview=None):
    pattern = r"HarborDesk Dock (\d+\.\d+\.\d+)-preview\.(\d+)"
    current, old = re.fullmatch(pattern, candidate), re.fullmatch(pattern, previous)
    pair = expected_pair(previous_has_appearance=previous_has_appearance, previous_preview=previous_preview)
    description = (f"要求同主版本的 .{pair[0]}→真实 .{pair[1]}" if previous_preview is not None else
                   "--previous-has-appearance 要求同主版本的 .25→真实 .24；省略时要求 .24→真实 .23")
    require(current is not None and old is not None
            and current[1] == old[1] and (current[2], old[2]) == pair,
            description)
    if previous_preview in (25, 26):
        require(current[1] == "0.6.0", f".{pair[0]}→.{pair[1]} 要求实际 0.6.0 发行版本")


def redact(error: Exception, paths=()) -> str:
    text = str(error)
    for path in sorted((str(path) for path in paths if path), key=len, reverse=True):
        text = re.sub(re.escape(path), "<local-path>", text, flags=re.IGNORECASE)
    text = re.sub(r"(?i)\b[A-Z]:[\\/][^\r\n\"']*", "<local-path>", text)
    return text[:2000]


def check(exe: Path, previous: Path, snapshot: Path | None = None, *, previous_has_appearance=False,
          previous_preview=None) -> dict:
    proof = {"status": "running", "execution_kind": "candidate_black_box",
             "config_relative_path": CONFIG.as_posix(), "expected_default": DEFAULT,
             "material_commands": {str(ident): preset for ident, (preset, _) in MATERIALS.items()},
             "preference_commands": {"save": SAVE, "clear": CLEAR},
             "previous_has_appearance": previous_has_appearance,
             "script_sha256": sha256(Path(__file__)),
             "desktop_mode": "fresh private Win32 desktop; never switched to input desktop",
             "checks": {}}
    started = datetime.now(timezone.utc)
    private_root = None
    try:
        pair = expected_pair(previous_has_appearance=previous_has_appearance, previous_preview=previous_preview)
        if previous_preview is not None:
            proof.update(candidate_preview=int(pair[0]), previous_preview=previous_preview)
        exe, previous = exe.resolve(strict=True), previous.resolve(strict=True)
        proof["exe_sha256"], proof["previous_sha256"] = sha256(exe), sha256(previous)
        require(proof["exe_sha256"] != proof["previous_sha256"], "候选件和回退件不能是同一 EXE")
        if snapshot is not None:
            snapshot = snapshot.resolve()
            require(not snapshot.exists(), "--snapshot 必须是新文件")
            require(snapshot.parent.is_dir(), "--snapshot 的父目录须已存在")
        ui = NativeDock()
        proof["windows_build"] = sys.getwindowsversion().build
        with tempfile.TemporaryDirectory(prefix="HarborDockAppearance-") as temporary:
            private_root = Path(temporary).resolve()
            proof["exe_version"] = ui.version(exe, private_root / "version-candidate")
            proof["previous_version"] = ui.version(previous, private_root / "version-previous")
            validate_versions(proof["exe_version"], proof["previous_version"],
                              previous_has_appearance=previous_has_appearance, previous_preview=previous_preview)
            Scenario(ui, exe, previous, private_root, proof, snapshot,
                     previous_has_appearance=previous_has_appearance,
                     strict_preference_labels=previous_preview in (25, 26)).run()
        proof["scenario_count"] = len(proof["checks"])
        require(proof["scenario_count"] == (25 if previous_has_appearance else 24), "材质场景缺失或重复")
        proof["status"] = "PASS"
    except Exception as error:
        proof.update(status="FAIL", error_type=type(error).__name__,
                     error=redact(error, (exe, previous, private_root, snapshot)))
    proof["started_at"] = started.isoformat()
    proof["finished_at"] = datetime.now(timezone.utc).isoformat()
    return proof


class FakeDock:
    """独立测试的菜单/进程模型；不执行候选件，不充当产品验收。"""

    def __init__(self, *, write_on_read=False, ignore_saved=False, previous_has_appearance=False):
        self.write_on_read, self.ignore_saved = write_on_read, ignore_saved
        self.previous_has_appearance = previous_has_appearance
        self.calls = []

    def run(self, exe, local, exercise):
        self.old, self.local = exe.name == "previous.exe", local
        self.has_appearance = not self.old or self.previous_has_appearance
        self.in_edge = False
        self.material = DEFAULT
        self.mode = "writable"
        path = local / CONFIG
        if path.exists() and self.has_appearance:
            try:
                preset = saved_preset(path)
                if not self.ignore_saved:
                    self.material = preset or DEFAULT
            except ValueError:
                self.mode = "readonly"
        self.calls.append(("run", self.old))
        return exercise(1, 2)

    def observe(self, dock, desktop, has_appearance=True):
        if self.write_on_read:
            self._write(self.material)
        material_menu = [{"id": ident, "index": index, "label": label,
                          "state": MF_CHECKED if self.material == preset else 0}
                         for index, (ident, (preset, label)) in enumerate(MATERIALS.items())]
        controls = [
            {"id": SAVE, "label": "保存当前材质用于下次启动", "state": MF_DISABLED if self.mode == "readonly" else 0},
            {"id": CLEAR, "label": "清除保存", "state": MF_DISABLED if self.mode == "readonly" else 0},
        ] if self.has_appearance else []
        preference_items(controls, has_appearance)
        return {"material": checked_material(material_menu), "edge": self.in_edge,
                "source": "fake-menu", "material_menu": material_menu, "preference_menu": controls}

    def _write(self, preset):
        path = self.local / CONFIG
        if path.exists():
            try:
                if saved_preset(path) == preset:
                    return
            except ValueError:
                return
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"version": 1, "preset": preset}) + "\n", encoding="utf-8")

    def choose(self, dock, desktop, ident, *, disabled_ok=False):
        self.calls.append(("select", ident, self.in_edge, self.old))
        if ident in MATERIALS:
            self.material = MATERIALS[ident][0]
        elif self.mode == "readonly":
            require(disabled_ok, "只读菜单被请求强制选择")
            return {"command_id": ident, "disabled": True, "selected_from_live_menu": False}
        elif self.has_appearance:
            self._write(self.material if ident == SAVE else None)
        return {"command_id": ident, "disabled": False, "selected_from_live_menu": True}

    def edge(self, dock):
        return self.in_edge

    def shape(self, dock):
        return {"edge": self.in_edge, "rect": [0, 0, 860, 330]}

    def f8(self, dock, expected_edge):
        self.in_edge = not self.in_edge
        require(self.in_edge == expected_edge, "F8 模型状态错误")

    def key(self, dock, key):
        self.material = MATERIALS[key - ord("1") + 101][0]


class HarnessTests(unittest.TestCase):
    def test_schema_presets_null_and_invalid_documents(self):
        for preset in (*MATERIAL_IDS, None):
            self.assertEqual(parse_preset(json.dumps({"version": 1, "preset": preset}).encode()), preset)
        for raw in (b'{"version":2,"preset":"frosted"}', b'{"version":1}',
                    b'{"version":true,"preset":null}', b'{"version":1,"preset":"unknown"}',
                    b'{"version":1,"preset":null,"extra":0}',
                    b'{"version":1,"preset":null,"preset":"frosted"}', b'{broken'):
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                parse_preset(raw)

    def test_fingerprint_detects_bytes_metadata_and_identity_without_writing(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / CONFIG
            self.assertIsNone(file_state(path))
            self.assertFalse(path.parent.exists())
            path.parent.mkdir(parents=True)
            path.write_bytes(b"same")
            before = file_state(path)
            unchanged(path, before, "read")
            os.utime(path, ns=(before.mtime_ns + 1_000_000, before.mtime_ns + 1_000_000))
            with self.assertRaises(AssertionError):
                unchanged(path, before, "mtime")
            path.write_bytes(b"else")
            with self.assertRaises(AssertionError):
                unchanged(path, before, "bytes")
            self.assertNotEqual(before, FileState(before.data, before.mtime_ns, before.size, (-1, -1)))
            self.assertNotIn(str(path), json.dumps(before.evidence()))

    def test_menu_requires_one_checked_material_and_real_ids(self):
        items = [{"id": ident, "label": label, "state": MF_CHECKED if ident == 102 else 0}
                 for ident, (_, label) in MATERIALS.items()]
        self.assertEqual(checked_material(items), "frosted")
        for variant in (items[:-1], [dict(item, state=0) for item in items],
                        [dict(item, state=MF_CHECKED) for item in items],
                        [dict(item, label="错误标签") for item in items]):
            with self.assertRaises(AssertionError):
                checked_material(variant)
        with self.assertRaises(AssertionError):
            preference_items([], True)
        with self.assertRaises(AssertionError):
            preference_items([{"id": SAVE, "label": "保存"}], False)

    def test_complete_scenario_covers_modes_profiles_rollback_and_readonly(self):
        with tempfile.TemporaryDirectory() as temporary:
            ui, proof = FakeDock(), {"checks": {}}
            root = Path(temporary)
            Scenario(ui, Path("candidate.exe"), Path("previous.exe"), root, proof).run()
            self.assertEqual(len(proof["checks"]), 24)
            self.assertTrue(all(row["status"] == "PASS" for row in proof["checks"].values()))
            for ident in (*MATERIALS, SAVE, CLEAR):
                for edge in (False, True):
                    self.assertTrue(any(call[:3] == ("select", ident, edge) for call in ui.calls))
            self.assertTrue(any(call == ("run", True) for call in ui.calls))
            self.assertIsNone(saved_preset(root / "profile-a" / CONFIG))
            self.assertIsNone(saved_preset(root / "profile-b" / CONFIG))
            self.assertEqual((root / "future" / CONFIG).read_bytes(), b'{"version":2,"preset":"frosted"}\n')
            self.assertNotIn(str(root), json.dumps(proof, ensure_ascii=False))

    def test_complete_scenario_with_previous_appearance_reads_real_previous_save(self):
        with tempfile.TemporaryDirectory() as temporary:
            ui = FakeDock(previous_has_appearance=True)
            proof = {"checks": {}}
            Scenario(ui, Path("candidate.exe"), Path("previous.exe"), Path(temporary), proof,
                     previous_has_appearance=True).run()
            self.assertEqual(len(proof["checks"]), 25)
            self.assertTrue(all(row["status"] == "PASS" for row in proof["checks"].values()))
            rollback = proof["checks"]["actual_previous_rollback"]["observations"]
            self.assertEqual(rollback[0]["material"], "frosted")
            self.assertEqual(proof["checks"]["return_to_candidate"]["observations"][0]["material"],
                             "transparent")
            for edge in (False, True):
                self.assertIn(("select", SAVE, edge, True), ui.calls)

    def test_implicit_write_and_ignored_saved_preference_are_failures_with_partial_evidence(self):
        for ui in (FakeDock(write_on_read=True), FakeDock(ignore_saved=True)):
            with self.subTest(ui=type(ui).__name__), tempfile.TemporaryDirectory() as temporary:
                proof = {"checks": {}}
                with self.assertRaises(AssertionError):
                    Scenario(ui, Path("candidate.exe"), Path("previous.exe"), Path(temporary), proof).run()
                self.assertEqual(list(proof["checks"].values())[-1]["status"], "FAIL")
                self.assertTrue(list(proof["checks"].values())[-1]["observations"])

    def test_versions_require_candidate_24_and_actual_previous_23(self):
        version = "HarborDesk Dock 0.6.0-preview."
        validate_versions(version + "24", version + "23")
        for candidate, previous in (("23", "23"), ("24", "22"), ("25", "23")):
            with self.assertRaises(AssertionError):
                validate_versions(version + candidate, version + previous)

    def test_versions_require_flag_for_candidate_25_and_actual_previous_24(self):
        version = "HarborDesk Dock 0.6.0-preview."
        validate_versions(version + "25", version + "24", previous_has_appearance=True)
        for candidate, previous, capability in (("25", "24", False), ("24", "23", True),
                                                 ("25", "23", True), ("25", "25", True)):
            with self.assertRaises(AssertionError):
                validate_versions(version + candidate, version + previous,
                                  previous_has_appearance=capability)

    def test_failure_redaction_and_report_never_overwrite(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "proof.json"
            write_report(path, {"status": "PASS"})
            before = file_state(path)
            with self.assertRaises(FileExistsError):
                write_report(path, {"status": "FAIL"})
            unchanged(path, before, "报告不可覆盖")
            self.assertNotIn(temporary, redact(OSError(f"failed {temporary}"), [temporary]))

    @unittest.skipUnless(os.name == "nt", "需要 USER32 私有桌面")
    def test_version_probe_uses_private_desktop_and_isolated_profile(self):
        with tempfile.TemporaryDirectory(prefix="AppearanceVersionFixture-") as temporary:
            local = Path(temporary) / "profile"
            ui = NativeDock()
            text = ui._version_output(Path(sys.executable).resolve(), local,
                                      ("-B", "-X", "utf8", str(Path(__file__).resolve()), "--_version-fixture", str(local)))
            self.assertEqual(text, "HarborDesk Dock 0.6.0-preview.24")
            self.assertFalse(local.exists())

    @unittest.skipUnless(os.name == "nt", "需要 USER32 私有桌面")
    def test_actual_private_desktop_menubar_and_edge_popup_keyboard(self):
        ui = NativeDock()
        with tempfile.TemporaryDirectory(prefix="AppearanceMenuFixture-") as temporary:
            script = Path(__file__).resolve()

            def exercise(dock, desktop):
                for edge in (False, True):
                    if edge:
                        ui.f8(dock, True)
                    for ident, (preset, _) in MATERIALS.items():
                        selected = ui.choose(dock, desktop, ident)
                        self.assertTrue(selected["selected_from_live_menu"])
                        self.assertEqual(ui.observe(dock, desktop)["material"], preset)
                    for ident in (SAVE, CLEAR):
                        self.assertTrue(ui.choose(dock, desktop, ident)["selected_from_live_menu"])
                        length = ui.h.bind(ui.h.U, "GetWindowTextLengthW", c.c_int, w.HWND)(dock)
                        text = c.create_unicode_buffer(length + 1)
                        ui.h.bind(ui.h.U, "GetWindowTextW", c.c_int, w.HWND, w.LPWSTR, c.c_int)(dock, text, len(text))
                        self.assertEqual(text.value, str(ident))
                ui.f8(dock, False)

            # 仅启动本脚本的无媒体菜单夹具；helper 的 PID/句柄关闭范围保持不变。
            ui.run(Path(sys.executable), Path(temporary), exercise,
                   args=("-B", "-X", "utf8", str(script), "--_menu-fixture"))


def menu_fixture() -> int:
    """独立测试子进程：真实 USER32 菜单，用于验证脚本的输入路径。"""
    from p1_window_smoke import U, bind
    bind(U, "DefWindowProcW", c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
    create_menu = bind(U, "CreateMenu", w.HMENU)
    create_popup = bind(U, "CreatePopupMenu", w.HMENU)
    append = bind(U, "AppendMenuW", w.BOOL, w.HMENU, w.UINT, c.c_size_t, w.LPCWSTR)
    radio = bind(U, "CheckMenuRadioItem", w.BOOL, w.HMENU, w.UINT, w.UINT, w.UINT, w.UINT)
    track = bind(U, "TrackPopupMenu", w.BOOL, w.HMENU, w.UINT, c.c_int, c.c_int, c.c_int, w.HWND, c.c_void_p)
    set_menu = bind(U, "SetMenu", w.BOOL, w.HWND, w.HMENU)
    set_text = bind(U, "SetWindowTextW", w.BOOL, w.HWND, w.LPCWSTR)
    set_pos = bind(U, "SetWindowPos", w.BOOL, w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    destroy_menu = bind(U, "DestroyMenu", w.BOOL, w.HMENU)
    destroy = bind(U, "DestroyWindow", w.BOOL, w.HWND)
    quit_message = bind(U, "PostQuitMessage", None, c.c_int)
    root, material, options = create_menu(), create_popup(), create_popup()
    for ident, (_, label) in MATERIALS.items():
        append(material, 0, ident, label)
    append(options, 0, SAVE, "保存当前材质用于下次启动")
    append(options, 0, CLEAR, "清除保存")
    append(root, 0x10, material, "材质(&M)")
    append(root, 0x10, options, "选项(&V)")
    current, edge = 103, False
    procedure = c.WINFUNCTYPE(c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)

    def command(hwnd, ident):
        nonlocal current
        if ident in MATERIALS:
            current = ident
        elif ident in (SAVE, CLEAR):
            set_text(hwnd, str(ident))
        radio(material, 101, 103, current, 0)

    @procedure
    def proc(hwnd, message, wp, lp):
        nonlocal edge
        if message == 0x117:  # WM_INITMENUPOPUP
            radio(material, 101, 103, current, 0)
        elif message == 0x111:
            command(hwnd, wp & 0xFFFF)
            return 0
        elif message == WM_KEYDOWN and wp == VK_F8:
            edge = not edge
            set_menu(hwnd, 0 if edge else root)
            set_pos(hwnd, -1 if edge else -2, 0, 0, 0, 0, 0x13)
            return 0
        elif message == WM_CONTEXTMENU:
            popup = create_popup()
            try:
                for ident, (_, label) in MATERIALS.items():
                    append(popup, MF_CHECKED if ident == current else 0, ident, label)
                append(popup, 0, SAVE, "保存当前材质用于下次启动")
                append(popup, 0, CLEAR, "清除保存")
                ident = track(popup, 0x100 | 0x80 | 2, 100, 100, 0, hwnd, None)
                command(hwnd, ident)
            finally:
                destroy_menu(popup)
            return 0
        elif message == 0x10:
            destroy(hwnd)
            return 0
        elif message == 2:
            quit_message(0)
            return 0
        return U.DefWindowProcW(hwnd, message, wp, lp)

    class WindowClass(c.Structure):
        _fields_ = [("style", w.UINT), ("proc", procedure), ("class_extra", c.c_int),
                    ("window_extra", c.c_int), ("instance", w.HINSTANCE), ("icon", w.HICON),
                    ("cursor", w.HANDLE), ("brush", w.HANDLE), ("menu", w.LPCWSTR), ("name", w.LPCWSTR)]

    class Message(c.Structure):
        _fields_ = [("hwnd", w.HWND), ("message", w.UINT), ("wp", w.WPARAM), ("lp", w.LPARAM),
                    ("time", w.DWORD), ("point", w.POINT)]

    module = bind(c.WinDLL("kernel32"), "GetModuleHandleW", w.HMODULE, w.LPCWSTR)(None)
    cls = WindowClass(0, proc, 0, 0, module, None, None, 6, None, "HarborDesk.IndependentDock.Interactive")
    require(bind(U, "RegisterClassW", w.WORD, c.POINTER(WindowClass))(c.byref(cls)), "注册夹具窗口失败")
    create = bind(U, "CreateWindowExW", w.HWND, w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD,
                  c.c_int, c.c_int, c.c_int, c.c_int, w.HWND, w.HMENU, w.HINSTANCE, c.c_void_p)
    hwnd = create(0, cls.name, "menu fixture", 0x00CF0000, 80, 80, 860, 350, None, root, module, None)
    require(hwnd, "创建夹具窗口失败")
    bind(U, "ShowWindow", w.BOOL, w.HWND, c.c_int)(hwnd, 1)  # SW_SHOWNORMAL，仅在私有桌面
    get_message = bind(U, "GetMessageW", w.BOOL, c.POINTER(Message), w.HWND, w.UINT, w.UINT)
    translate = bind(U, "TranslateMessage", w.BOOL, c.POINTER(Message))
    dispatch = bind(U, "DispatchMessageW", c.c_ssize_t, c.POINTER(Message))
    msg = Message()
    try:
        while get_message(c.byref(msg), None, 0, 0) > 0:
            translate(c.byref(msg))
            dispatch(c.byref(msg))
    finally:
        destroy_menu(root)
    return 0


def self_test() -> dict:
    started = datetime.now(timezone.utc)
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(HarnessTests)
    result = unittest.TextTestRunner(stream=sys.stderr, verbosity=2).run(suite)
    return {"status": "PASS" if result.wasSuccessful() else "FAIL", "execution_kind": "harness_self_test",
            "candidate_exe_executed": False, "tests_run": result.testsRun,
            "script_sha256": sha256(Path(__file__)),
            "failures": len(result.failures), "errors": len(result.errors), "skipped": len(result.skipped),
            "started_at": started.isoformat(), "finished_at": datetime.now(timezone.utc).isoformat()}


def write_report(path: Path, proof: dict):
    with path.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(proof, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("exe", nargs="?", type=Path, help="主控提供的候选 EXE：.24，或带旗标的 .25/.26/.27")
    parser.add_argument("--previous", type=Path, help="实际相邻发行 EXE：.23，或带旗标的 .24/.25/.26")
    parser.add_argument("--previous-has-appearance", action="store_true",
                        help="严格验证 .25→.24：回退件有 166/167，双向读写保存的偏好")
    parser.add_argument("--previous-preview", type=int, choices=(24, 25, 26),
                        help="显式相邻版本契约；25/26 选择 .26→.25/.27→.26，须配合 --previous-has-appearance")
    parser.add_argument("--snapshot", type=Path, help="保存一次重开后的 Dock PNG；须为新文件")
    parser.add_argument("--report", type=Path, help="独立 JSON 证据；须为新文件，也会输出到 stdout")
    parser.add_argument("--self-test", action="store_true", help="运行模型和私有桌面原生菜单夹具测试")
    args = parser.parse_args(argv)
    if not __debug__:
        parser.error("请关闭 Python -O，以保留复用 helper 的验收断言")
    if args.self_test and (args.exe or args.previous or args.snapshot or args.previous_has_appearance
                           or args.previous_preview is not None):
        parser.error("--self-test 不接受产品 EXE、截图或版本能力参数")
    if args.previous_preview is not None and not args.previous_has_appearance:
        parser.error("--previous-preview 需要 --previous-has-appearance")
    if not args.self_test and (args.exe is None or args.previous is None):
        parser.error("黑盒运行需要 exe 和 --previous")
    if args.report is not None and (args.report.exists() or not args.report.parent.is_dir()):
        parser.error("--report 须为已有目录中的新文件")
    return args


def main() -> int:
    if sys.argv[1:] == ["--_menu-fixture"]:
        return menu_fixture()
    if len(sys.argv) == 3 and sys.argv[1] == "--_version-fixture":
        from p1_window_smoke import U, bind
        kernel = c.WinDLL("kernel32", use_last_error=True)
        thread_id = bind(kernel, "GetCurrentThreadId", w.DWORD)()
        desktop = bind(U, "GetThreadDesktop", w.HANDLE, w.DWORD)(thread_id)
        name = c.create_unicode_buffer(256)
        needed = w.DWORD()
        require(bind(U, "GetUserObjectInformationW", w.BOOL, w.HANDLE, c.c_int, c.c_void_p,
                     w.DWORD, c.POINTER(w.DWORD))(desktop, 2, name, c.sizeof(name), c.byref(needed)),
                "版本夹具读取桌面名失败")
        require(name.value.startswith("HarborAppearanceVersion-"), "版本夹具没有运行于专用私有桌面")
        require(os.environ.get("LOCALAPPDATA") == sys.argv[2], "版本夹具未继承临时 profile")
        print("HarborDesk Dock 0.6.0-preview.24")
        return 0
    args = parse_args()
    contract = {} if args.previous_preview is None else {"previous_preview": args.previous_preview}
    proof = self_test() if args.self_test else check(
        args.exe, args.previous, args.snapshot, previous_has_appearance=args.previous_has_appearance, **contract)
    if args.report is not None:
        write_report(args.report, proof)
    print(json.dumps(proof, ensure_ascii=False, indent=2))
    return 0 if proof["status"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
