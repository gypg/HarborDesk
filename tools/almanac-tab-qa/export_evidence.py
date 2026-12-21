"""从现有 Euclid 副本导出分项补丁、原始回执和字节级重放材料。"""
import argparse
from datetime import datetime
import difflib
import hashlib
import json
from pathlib import Path
import re
import zipfile


GROUPS = [
    ("001-almanac-private-ime.patch", [
        "crates/almanac-widget/Cargo.toml",
        "crates/almanac-widget/src/win32.rs",
        "crates/almanac-widget/src/win32/test_thread.rs",
    ]),
    ("002-calendar-private-ime.patch", [
        "crates/calendar-widget/Cargo.toml",
        "crates/calendar-widget/src/win32.rs",
        "crates/calendar-widget/src/win32/test_thread.rs",
    ]),
    ("003-control-center-private-ime.patch", [
        "crates/control-center/src/win/mod.rs",
        "crates/control-center/src/win/test_thread.rs",
        "crates/control-center/src/win/tray_qa.rs",
        "crates/control-center/src/win/tray_qa/tests/hover.rs",
    ]),
    ("004-visual-api-test-thread.patch", ["crates/control-center/tests/visual_api.rs"]),
    ("005-lyrics-window-test-thread.patch", [
        "crates/music-lyrics-window/Cargo.toml",
        "crates/music-lyrics-window/src/lib.rs",
        "crates/music-lyrics-window/src/test_thread.rs",
    ]),
    ("006-music-panel-test-thread.patch", [
        "crates/music-panel/Cargo.toml",
        "crates/music-panel/src/lib.rs",
        "crates/music-panel/src/test_thread.rs",
    ]),
    ("007-subtasks-private-ime.patch", [
        "crates/subtasks-widget/Cargo.toml",
        "crates/subtasks-widget/src/win32.rs",
        "crates/subtasks-widget/src/win32/test_thread.rs",
    ]),
    ("008-wallpaper-panel-test-thread.patch", [
        "crates/wallpaper-panel/Cargo.toml",
        "crates/wallpaper-panel/src/lib.rs",
        "crates/wallpaper-panel/src/test_thread.rs",
    ]),
]


def sha(data):
    return hashlib.sha256(data).hexdigest()


def save(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as stream:
        stream.write(data)


def save_json(path, value):
    save(path, (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf-8"))


def assertions(text):
    """Extract complete original assert macro invocations, including operands."""
    for match in re.finditer(r"\b(?:debug_)?assert(?:_eq|_ne)?!\s*\(", text):
        depth, i = 1, match.end()
        while depth and i < len(text):
            if text.startswith("//", i):
                end = text.find("\n", i)
                i = len(text) if end < 0 else end + 1
                continue
            if text.startswith("/*", i):
                level, i = 1, i + 2
                while level:
                    if text.startswith("/*", i):
                        level, i = level + 1, i + 2
                    elif text.startswith("*/", i):
                        level, i = level - 1, i + 2
                    else:
                        i += 1
                    if i >= len(text) and level:
                        raise ValueError("unterminated Rust comment")
                continue
            raw = re.match(r'(?:br|r)(#*)"', text[i:])
            if raw:
                end = text.find('"' + raw.group(1), i + raw.end())
                if end < 0:
                    raise ValueError("unterminated Rust raw string")
                i = end + 1 + len(raw.group(1))
                continue
            if text[i] == '"':
                i += 1
                while i < len(text):
                    if text[i] == "\\":
                        i += 2
                    elif text[i] == '"':
                        i += 1
                        break
                    else:
                        i += 1
                continue
            char = re.match(r"'(?:\\.|[^'\\])'", text[i:])
            if char:
                i += char.end()
                continue
            depth += (text[i] == "(") - (text[i] == ")")
            i += 1
        if depth:
            raise ValueError("unterminated assert macro")
        yield text[match.start():i]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--final-label", required=True)
    args = parser.parse_args()
    root = args.root.resolve(strict=True)
    out = args.out.resolve()
    source = root / "source"
    final = json.loads((root / args.final_label / "report.json").read_text("utf-8"))
    assert final["exit_code"] == 0 and not final["timed_out"] and final["natural_exit"]
    provenance = json.loads((root / "provenance.json").read_text("utf-8"))
    archive = root.parent / "theme29-development-1/preserved-rounds-1/aea80458/source.zip"
    assert sha(archive.read_bytes()) == provenance["source_zip_sha256"]
    manifest_data = (root / "baseline29/source-manifest.json").read_bytes()
    assert sha(manifest_data) == provenance["baseline_manifest_sha256"]
    out.mkdir(exist_ok=False)
    save(out / "baseline-source-manifest.json", manifest_data)
    changes, patch_rows, assertion_rows = [], [], []
    allow = {name for _, names in GROUPS for name in names}
    with zipfile.ZipFile(archive) as z:
        baseline_names = set(z.namelist())
        changed_existing = {name for name in baseline_names if z.read(name) != (source / name).read_bytes()}
        added = {p.relative_to(source).as_posix() for p in source.rglob("*")
                 if p.is_file() and "__pycache__" not in p.parts
                 and p.relative_to(source).as_posix() not in baseline_names}
        assert changed_existing | added == allow, (changed_existing | added) ^ allow
        for patch_name, names in GROUPS:
            sections = []
            for name in names:
                old = z.read(name) if name in baseline_names else None
                new = (source / name).read_bytes()
                assert old != new
                save(out / "files" / name, new)
                changes.append({"path": name, "patch": patch_name,
                                "before_sha256": sha(old) if old is not None else None,
                                "after_sha256": sha(new), "after_bytes": len(new),
                                "payload": "files/" + name})
                sections.append(f"diff --git a/{name} b/{name}\n")
                if old is None:
                    sections.append("new file mode 100644\n")
                sections.extend(difflib.unified_diff(
                    old.decode("utf-8").splitlines(keepends=True) if old is not None else [],
                    new.decode("utf-8").splitlines(keepends=True),
                    fromfile="a/" + name if old is not None else "/dev/null", tofile="b/" + name))
                if old is not None and name.endswith(".rs"):
                    original = list(assertions(old.decode("utf-8")))
                    cursor = 0
                    text = new.decode("utf-8")
                    for assertion in original:
                        found = text.find(assertion, cursor)
                        assert found >= 0, (name, assertion)
                        cursor = found + len(assertion)
                    assertion_rows.append({"path": name, "original_complete_assertions": len(original),
                                           "operands_and_order_preserved": True})
            patch = "".join(sections).encode("utf-8")
            save(out / "patches" / patch_name, patch)
            patch_rows.append({"path": "patches/" + patch_name, "sha256": sha(patch), "files": names})
    save_json(out / "patch-spec.json", {"created_local": datetime.now().astimezone().isoformat(),
              "source_archive": str(archive), "source_archive_sha256": provenance["source_zip_sha256"],
              "baseline_manifest_sha256": sha(manifest_data), "patches": patch_rows, "files": changes})
    save_json(out / "assertion-audit.json", {"passed": True, "files": assertion_rows,
              "original_complete_assertions": sum(row["original_complete_assertions"] for row in assertion_rows),
              "unchanged_files_proved_by_manifest": 797 - len(changed_existing)})
    qa = Path(__file__).parent
    for name in ("run.py", "run_verified.py", "owned_diagnostics.py", "test_run.py", "export_evidence.py", "audit_counts.py", "test_audit_counts.py"):
        save(out / "runner" / name, (qa / name).read_bytes())
    save(out / "replay.py", (qa / "replay_exact.py").read_bytes())
    for name in ("provenance.json", "root-cause.json", "references.json", "references-followup.json", "attempt-notes.json"):
        save(out / "origin" / name, (root / name).read_bytes())
    entry = root / "continuation-20261212-0742"
    for name in ("entry-inventory.json", "origin-verified.json", "references-continuation.json", "references-subtasks.json", "references-wallpaper.json"):
        save(out / "origin" / name, (entry / name).read_bytes())
    for version in (entry / "runner-versions").glob("*/run_verified.py"):
        save(out / "runner" / "versions" / version.parent.name / version.name, version.read_bytes())
    receipts = []
    for report in sorted(root.glob("*/report.json"), key=lambda p: p.stat().st_mtime):
        value = json.loads(report.read_text("utf-8-sig"))
        if value["exit_code"] == 0 and not value["timed_out"]:
            classification = "test_command_passed" if value.get("foreground_unchanged") else "test_command_passed_foreground_endpoint_changed"
        elif value.get("termination_reason") == "observed_known_ime_wait":
            classification = "confirmed_ime_wait_owned_job_terminated"
        elif value.get("failed", 0):
            classification = "assertion_failure"
        elif value["timed_out"]:
            classification = "timeout"
        elif value["exit_code"] == 101:
            classification = "compile_or_cargo_failure"
        else:
            classification = "nonzero_exit"
        receipts.append({"label": report.parent.name,
                         "classification": classification,
                         **{key: value.get(key) for key in ("command", "passed", "failed", "ignored", "timed_out",
                            "exit_code", "elapsed_seconds", "natural_exit", "foreground_unchanged", "passed_run")}})
        for evidence in report.parent.iterdir():
            if evidence.is_file():
                save(out / "runs" / report.parent.name / evidence.name, evidence.read_bytes())
    save_json(out / "run-index.json", {"final_label": args.final_label, "runs": receipts})
    inventory = json.loads((entry / "entry-inventory.json").read_text("utf-8"))
    retained = [row for row in inventory["files"] if not row["path"].startswith("source/")]
    drift = [row["path"] for row in retained if sha((root / row["path"]).read_bytes()) != row["sha256"]]
    assert not drift, drift
    save_json(out / "preservation-audit.json", {"passed": True, "old_non_source_files_checked": len(retained),
              "old_receipts_and_frozen_baseline_unchanged": True, "drift": drift})
    print(json.dumps({"bundle": str(out), "patches": len(patch_rows), "files": len(changes),
                      "reports": len(receipts), "final_label": args.final_label}, ensure_ascii=False))


if __name__ == "__main__":
    main()
