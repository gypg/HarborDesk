"""Copy only the island and required siblings to a NEW offline build workspace."""
import argparse
import hashlib
import json
import shutil
import subprocess
from pathlib import Path


def build(worktree: Path, output: Path):
    worktree = worktree.resolve(strict=True)
    output = output.resolve()
    if output.exists():
        raise ValueError("build output already exists")
    if output == worktree or worktree in output.parents:
        raise ValueError("build output must be outside the worktree")
    output.mkdir(parents=True)
    source = output / "source"
    source.mkdir()
    names = ("activity-island", "widget-layout", "music-playback")
    for name in names:
        shutil.copytree(worktree / "crates" / name, source / "crates" / name,
                        ignore=shutil.ignore_patterns("target", "__pycache__"))
    shutil.copytree(worktree / "tools/activity-island-qa/host", source / "tools/activity-island-qa/host")
    (source / "Cargo.toml").write_text(
        '[workspace]\nresolver = "2"\nmembers = [\n'
        + ''.join(f'  "crates/{name}",\n' for name in names)
        + '  "tools/activity-island-qa/host",\n]\n', encoding="utf-8")
    inventory = {p.relative_to(source).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
                 for p in sorted(source.rglob("*")) if p.is_file()}
    (output / "source-sha256.json").write_text(json.dumps(inventory, indent=2), encoding="utf-8")
    commands = [
        ["cargo", "generate-lockfile", "--offline"],
        ["cargo", "test", "--locked", "--offline", "-p", "harbor-activity-island", "--", "--test-threads=1"],
        ["cargo", "build", "--locked", "--offline", "-p", "harbor-activity-island-host"],
    ]
    import os
    env = dict(os.environ, CARGO_TARGET_DIR=str(output / "target"))
    results = []
    for number, command in enumerate(commands, 1):
        with (output / f"build-{number}.log").open("xb") as log:
            result = subprocess.run(command, cwd=source, env=env, stdout=log, stderr=subprocess.STDOUT)
        results.append({"command": command, "exit_code": result.returncode})
        (output / "commands.json").write_text(json.dumps(results, indent=2), encoding="utf-8")
        if result.returncode:
            raise RuntimeError(f"offline build stage {number} failed; see build-{number}.log")
    exe = output / "target/debug/harbor-activity-island-host.exe"
    with (output / "self-check.log").open("xb") as log:
        subprocess.run([str(exe), "--self-check"], stdout=log, stderr=subprocess.STDOUT, check=True)
    report = {"schema": 1, "result": "PASS", "diagnostic_host": True,
              "exe_sha256": hashlib.sha256(exe.read_bytes()).hexdigest(), "commands": results}
    (output / "build-result.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worktree", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(build(args.worktree, args.output)))
