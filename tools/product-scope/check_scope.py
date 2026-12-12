"""核对首版隐藏范围决定的真实源码依据，不运行或改写参考项目。"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re

TREE36 = "e0a16c9fdc6a5a7fc75985d6d51f0273d8028419977a55015d210d82ef1597a0"
EXE36 = "d907d95489c1421baceb2ef6e66ac04f7128bd8db866ab68e413f3d789944317"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def inventory(root):
    rows = {}
    for path in root.rglob("*"):
        if path.is_symlink() or getattr(path.lstat(), "st_file_attributes", 0) & 0x400:
            raise ValueError("源码包含链接或重解析点")
        if path.is_file():
            rows[path.relative_to(root).as_posix()] = sha(path.read_bytes())
    return rows


def tree(rows):
    return sha(json.dumps(sorted(rows.items()), ensure_ascii=False, separators=(",", ":")).encode("utf8"))


def verify(source, lume, glassboard, original_catalog, new_out):
    if new_out.exists():
        raise ValueError("需要新的范围核对输出目录")
    before = inventory(source)
    checks = []
    refs = []
    def check(name, result):
        checks.append(dict(name=name, passed=bool(result)))
        if not result:
            raise ValueError(name)
    def reference(root, name, project):
        data = (root / name).read_bytes()
        refs.append(dict(project=project, path=name, bytes=len(data), sha256=sha(data)))
        return data.decode("utf-8-sig")
    check("冻结 .36 源码885文件及树绑定", len(before) == 885 and tree(before) == TREE36)
    catalog = reference(lume, "ui/catalog.js", "01 Lume")
    production = reference(lume, "apps/shell/desktop_application.cpp", "01 Lume")
    notes = reference(lume, "core/notes/notes_store.h", "01 Lume")
    radial = reference(lume, "core/radial/radial_menu.h", "01 Lume")
    minimize = reference(lume, "core/minimize_animation/minimize_animation.h", "01 Lume")
    for ident in ("notes", "radial", "minimize"):
        found = re.search(r'\{\s*id:\s*"' + ident + r'".*?\}', catalog, re.S)
        check("01目录隐藏 " + ident, found is not None and re.search(r"hidden:\s*true", found.group()) is not None)
        check("01生产启动关闭 " + ident, production.count("options." + ident + "Visible=false;") == 1)
    check("01笔记有独立数据契约", "MaxNotes = 500" in notes and "class NotesStore" in notes)
    check("01径向截图槽位与默认禁用", "ScreenshotSlot = 6" in radial and "bool enabled = false" in radial)
    check("01最小化动画默认禁用与450ms契约", "bool enabled = false" in minimize and "durationMs = 450" in minimize)
    gb_notes = reference(glassboard, "NotesRepository.cs", "02 GlassBoard")
    gb_controller = reference(glassboard, "Controller.cs", "02 GlassBoard")
    gb_dock = reference(glassboard, "DockWindow.cs", "02 GlassBoard")
    check("02笔记独立仓库/保存/导出", "public sealed class NotesRepository" in gb_notes
          and "public bool Flush()" in gb_notes and "public void Export(" in gb_notes)
    check("02笔记由已有WidgetManager提供", "return widgets.Notes;" in gb_controller)
    check("02 Dock使用自有WPF动效", "ScaleTransform" in gb_dock and "DoubleAnimation" in gb_dock)
    cs = {path.relative_to(glassboard).as_posix(): path.read_text("utf-8-sig")
          for path in glassboard.rglob("*.cs") if path.is_file()}
    cs_rows = {name: sha(text.encode("utf8")) for name, text in cs.items()}
    matches = {}
    patterns = {"radial_user_entry": r"\b(?:RadialMenu|RadialWindow)\b|轮盘菜单|径向菜单",
                "minimize_animation_user_entry": r"\bMinimizeAnimation\b|最小化动画"}
    for name, pattern in patterns.items():
        matches[name] = [path for path, text in cs.items() if re.search(pattern, text)]
        check("02对应用户入口检索 " + name, not matches[name])
    original_data = original_catalog.read_bytes()
    original = original_data.decode("utf8")
    for title, task in (("笔记", "NOTE-04"), ("径向菜单", "RAD-03"), ("最小化动画", "MIN-03")):
        row = next((line for line in original.splitlines() if line.startswith("| " + title + " |")), "")
        check("03允许有依据的范围决定 " + title, task in row and "`H`" in row)
    for name in ("crates/dock-preview/src/main.rs", "crates/dock-preview/src/actions.rs"):
        text = (source / name).read_text("utf8")
        check("Rust已有入口保持不开放 " + name, re.search(r"--(?:notes|radial|minimize-animation)\b", text) is None
              and re.search(r"\b(?:Notes|Radial|MinimizeAnimation)\b", text) is None)
    imports = []
    for name in before:
        if name.startswith("crates/") and name.endswith(".rs"):
            text = (source / name).read_text("utf8")
            if any(value in text for value in ('"notes.json"', '"notes-widget.json"', '"radial.json"')):
                imports.append(name)
    check("Rust无上游隐藏数据文件导入字面量", not imports)
    check("冻结输入保持", inventory(source) == before)
    result = dict(schema=1, kind="product_scope_v1_source_audit", passed=True, source_version="0.6.0-preview.36",
        source_files=885, source_tree_sha256=TREE36, associated_published_exe_sha256=EXE36,
        decisions=[dict(feature="笔记", task_ids=["NOTE-01", "NOTE-02", "NOTE-03", "NOTE-04"], decision="excluded_from_v1"),
                   dict(feature="径向菜单", task_ids=["RAD-01", "RAD-02", "RAD-03"], decision="excluded_from_v1",
                        screenshot_radial_slot6="excluded_from_v1"),
                   dict(feature="macOS最小化动画", task_ids=["MIN-01", "MIN-02", "MIN-03"], decision="excluded_from_v1")],
        checks=checks, reference_files=refs, glassboard_cs_files=len(cs), glassboard_source_text_tree_sha256=tree(cs_rows),
        glassboard_entry_search_matches=matches, original_catalog_sha256=sha(original_data),
        original_function_families=24, v1_function_families=21, existing_rust_implementation_or_subset=19,
        unimplemented_regular_families=["图标收纳", "在线与账号"], scoped_out_hidden_families=3,
        existing_user_data_files_read=False, reference_projects_modified=False,
        stage_exit_conditions_closed=False, overall_goal_status="active")
    new_out.mkdir(parents=True)
    with (new_out / "verified.json").open("x", encoding="utf8", newline="\n") as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
    print(json.dumps(dict(passed=True, checks=len(checks), hidden_decisions_closed=3,
                         v1_families=21, remaining_regular_families=2), ensure_ascii=False), flush=True)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source36", "lume_native_root", "glassboard_src", "original_catalog", "new_output"):
        parser.add_argument(name, type=Path)
    options = parser.parse_args()
    verify(options.source36.resolve(strict=True), options.lume_native_root.resolve(strict=True),
           options.glassboard_src.resolve(strict=True), options.original_catalog.resolve(strict=True), options.new_output.resolve())
