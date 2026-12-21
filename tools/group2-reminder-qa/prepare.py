"""Create a fresh D09 validation identity; copy the explicit D08 frozen adapter.

Product patches remain restricted to D09. The separately hashed support crates
are test-only assembly inputs and never become D09 changes.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil


def rows(root):
    return [{"path": f.relative_to(root).as_posix(), "sha256": hashlib.sha256(f.read_bytes()).hexdigest(),
             "bytes": f.stat().st_size} for f in sorted(root.rglob("*")) if f.is_file()]


def write(path, data):
    with path.open("x", encoding="utf-8", newline="\n") as f:
        json.dump(data, f, ensure_ascii=False, indent=2)
        f.write("\n")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--out", required=True)
    p.add_argument("--adapter", required=True, help="D08 frozen candidate/source directory")
    a = p.parse_args()
    source = Path(__file__).resolve().parents[2]
    owner = source.parent
    out = Path(a.out).resolve()
    if not out.is_relative_to(owner) or out == owner or out.exists():
        raise ValueError("a new directory strictly inside this D09 output is required")
    adapter = Path(a.adapter).resolve()
    expected = owner.parent / "d08/candidate/source"
    if adapter != expected or not adapter.is_dir():
        raise ValueError("explicit frozen d08/candidate/source is required")
    frozen = json.loads((owner / "input.json").read_bytes())
    base = Path(frozen["source"])
    baseline = rows(base)
    if {x["path"]: {"sha256": x["sha256"], "bytes": x["bytes"]} for x in baseline} != frozen["files"]:
        raise ValueError("read-only product50-5 source differs from recorded input")
    before = rows(source)
    out.mkdir()
    run = out / "source"
    shutil.copytree(source, run)
    support = []
    for name in ("widget-style", "widget-layout"):
        src = adapter / "crates" / name
        before_support = rows(src)
        for f in src.rglob("*"):
            if f.is_file():
                dest = run / "crates" / name / f.relative_to(src)
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(f, dest)
        if rows(src) != before_support:
            raise ValueError("D08 adapter changed while copying; preserve this failed identity")
        if rows(run / "crates" / name) != before_support:
            raise ValueError("adapter copy does not match the exact frozen file set")
        support.append({"source": str(src), "run": "crates/" + name, "files": before_support})
    qa = out / "workspace"
    names = ["calendar-widget", "todo-core", "todo-widget", "task-recurrence", "task-series",
             "activity-island", "widget-layout", "widget-style", "almanac-core"]
    for name in names:
        shutil.copytree(run / "crates" / name, qa / "crates" / name)
    members = ", ".join(json.dumps("crates/" + n) for n in names)
    (qa / "Cargo.toml").write_text('[workspace]\nresolver = "2"\nmembers = [' + members + ']\n', encoding="utf-8")
    original = out / "original"
    shutil.copytree(base / "crates/todo-core", original / "crates/todo-core")
    shutil.copyfile(run / "tools/group2-reminder-qa/original.rs", original / "main.rs")
    (original / "Cargo.toml").write_text('''[package]
name = "harbor-d09-original-replay"
version = "0.1.0"
edition = "2021"
[workspace]
[[bin]]
name = "harbor-d09-original-replay"
path = "main.rs"
[dependencies]
harbor-todo-core = { path = "crates/todo-core" }
serde_json = "=1.0.157"
''', encoding="utf-8")
    if rows(source) != before:
        raise ValueError("D09 candidate changed while copying; preserve this failed identity")
    write(out / "input-manifest.json", {"candidate": str(source), "candidate_files": before,
          "source": frozen["source"], "parent": frozen["parent"], "base_file_count": len(baseline),
          "adapter_support": support, "run_files": rows(run),
          "original_todo_core": rows(original / "crates/todo-core")})
    print(out)


if __name__ == "__main__":
    main()
