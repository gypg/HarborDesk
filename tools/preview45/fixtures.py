"""Private, path-bound organizer state and desktop fixtures for preview45."""
from __future__ import annotations

import ctypes as c
import json
import os
from pathlib import Path

DATA_DIR = ".HarborDock39"
STORE_NAME = "collections.json"
HIDDEN = 0x2
SYSTEM = 0x4
SCENARIOS = ("multiwindow", "legacy177", "hidden", "future", "corrupt")


def path_key(value):
    text = str(value).replace("/", "\\")
    if text.startswith("\\\\?\\"):
        text = text[4:]
    return text.lower()


def state_identity(state_root, user_root, public_root):
    refs = [path_key(Path(user_root).resolve()), path_key(Path(public_root).resolve())]
    if refs[0] == refs[1]:
        refs.pop()
    return "|".join([path_key(Path(state_root).resolve()), *refs])


def appearance():
    return {"enabled": True, "locked": False, "material": "liquid",
            "icon_scale": 70, "icon_spacing": 8, "show_names": True, "accent": 0}


def state_value(multi_window=False):
    default = {"id": "default", "title": "图标收纳", "bounds": None,
               "mode": "expanded", "layout": "icons", "role": "applications",
               "parent": None, "active_tab": None, "items": [], "dismissed": [],
               "appearance": appearance()}
    files = {"id": "files", "title": "文件", "bounds": None, "mode": "expanded",
             "layout": "icons", "role": "files", "parent": "default",
             "active_tab": None, "items": [], "dismissed": [], "appearance": appearance()}
    collections = [default, files]
    if multi_window:
        collections.append({"id": "second45", "title": "独立窗口 45", "bounds": {
            "x": 520, "y": 180, "width": 320, "height": 560},
            "mode": "expanded", "layout": "list", "role": "none", "parent": None,
            "active_tab": None, "items": [], "dismissed": [], "appearance": appearance()})
    return {"collections": collections, "selected_host": "default", "dismissed": [],
            "next_id": 1, "applications_retired": False, "files_retired": False,
            "new_entries": {"enabled": True, "seeded": False, "collection": None, "known": []}}


def state_path(state_root):
    return Path(state_root) / DATA_DIR / STORE_NAME


def write_store(state_root, user_root, public_root, *, version=2, multi_window=False,
                raw=None):
    path = state_path(state_root)
    path.parent.mkdir(parents=True, exist_ok=True)
    data = (raw if raw is not None else json.dumps(
        {"version": version,
         "root": state_identity(state_root, user_root, public_root),
         "state": state_value(multi_window)}, ensure_ascii=False, indent=2).encode("utf-8"))
    with path.open("xb") as stream:
        stream.write(data)
    return path, data


def make_roots(root):
    root = Path(root)
    state = root / "state"
    user = root / "desktop-user"
    public = root / "desktop-public"
    legacy = root / "legacy177"
    for path in (state, user, public, legacy):
        path.mkdir(parents=True, exist_ok=True)
    sentinel = legacy / "legacy-177-sentinel.txt"
    if not sentinel.exists():
        sentinel.write_bytes(b"preview45 owned directory fixture\n")
    return {"state": state, "user": user, "public": public, "legacy177": legacy}


def prepare_scenario(name, root):
    if name not in SCENARIOS:
        raise ValueError("unregistered preview45 scenario")
    roots = make_roots(root)
    if name in ("multiwindow", "hidden", "corrupt"):
        (roots["user"] / "visible45.txt").write_bytes(b"visible desktop fixture\n")
    if name == "hidden":
        make_hidden_desktop(roots["user"], roots["public"])
    if name == "multiwindow":
        write_store(roots["state"], roots["user"], roots["public"], multi_window=True)
    elif name == "future":
        write_store(roots["state"], roots["user"], roots["public"],
                    version=999, multi_window=True)
    elif name == "corrupt":
        write_store(roots["state"], roots["user"], roots["public"],
                    raw=b'{"version":\xff,"damaged":true}\n')
    return roots


def make_hidden_desktop(user, public):
    user, public = Path(user), Path(public)
    visible = user / "visible45.txt"
    hidden = user / "hidden45.txt"
    system = public / "system45.txt"
    if not visible.exists():
        visible.write_bytes(b"visible desktop fixture\n")
    hidden.write_bytes(b"hidden desktop fixture\n")
    system.write_bytes(b"system desktop fixture\n")
    set_attrs = c.windll.kernel32.SetFileAttributesW
    set_attrs.argtypes = [c.c_wchar_p, c.c_uint32]
    set_attrs.restype = c.c_int
    if not set_attrs(str(hidden), HIDDEN):
        raise OSError(c.get_last_error(), "SetFileAttributesW(HIDDEN)", str(hidden))
    if not set_attrs(str(system), SYSTEM):
        raise OSError(c.get_last_error(), "SetFileAttributesW(SYSTEM)", str(system))
    return {"visible": visible, "hidden": hidden, "system": system}


def write_scenario_state(name, roots):
    if name == "multiwindow":
        return write_store(roots["state"], roots["user"], roots["public"], multi_window=True)
    if name == "future":
        return write_store(roots["state"], roots["user"], roots["public"],
                           version=999, multi_window=True)
    if name == "corrupt":
        return write_store(roots["state"], roots["user"], roots["public"],
                           raw=b'{"version":\xff,"damaged":true}\n')
    return None, None


def store_path(state_root):
    return state_path(state_root)


def profile_sentinels(profile):
    profile = Path(profile)
    files = {
        profile / "home" / "preview45-user.keep": b"owned user profile\x00\xff\n",
        profile / "local" / "preview45-local.keep": b"owned local profile\x00\xff\n",
        profile / "roaming" / "preview45-roaming.keep": b"owned roaming profile\x00\xff\n",
        profile / "common" / "preview45-common.keep": b"owned common profile\x00\xff\n",
    }
    result = {}
    for path, data in files.items():
        path.write_bytes(data)
        result[str(path)] = {"bytes": len(data), "sha256": __import__("hashlib").sha256(data).hexdigest()}
    return result
