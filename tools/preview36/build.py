"""Build the reviewed countdown-only .36 overlay on the frozen .35 source."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "ci34-replay"))
from audit_counts import summarize
from private_desktop import run
from replay import inventory, passed, public_audit, sha, tool, tree_digest, write_json

VERSION = "0.6.0-preview.36"
VERSION_TEXT = "HarborDesk Dock " + VERSION
BASE_VERSION = "HarborDesk Dock 0.6.0-preview.35"
BASE_FILES = 882
BASE_TREE = "420790197403a8a68d2fd4ad6eb292b3ab3bf164239c842a2fd1b4f1669cc8ea"
COUNTDOWN_CHECK = "PASS countdown-days rules, storage and hidden native controls"
TASKBAR_CHECK = "PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters"
OVERLAY = {
    "crates/countdown-days/examples/countdown36.rs": (None, "fe79a732b24dc1c1f622edef2ec39a84afd93084194fc45bf3c2ce0ed5530d46"),
    "crates/countdown-days/src/lib.rs": ("e57d9487ace09bbafe450d7260bb7c00f6bdb0d6debbae1a107e428e071529d5", "826d76c55e75439f0c01407c45bbd52b23bf5b44d8ae622208d41a7d31d1ee81"),
    "crates/countdown-days/src/lunar.rs": (None, "fac863eb129d6b07e25382b86af11823478a9311938e2258d2c19e4f9dfce5db"),
    "crates/countdown-days/src/model.rs": ("574cd7b10dd8cad72d46a9cc6da9b83780441e978a8edc0d6843f0a1869b946c", "cd39fb1b2809901954f714b0d7bc3a7f8225a7f26305dd537c1758ea91d77259"),
    "crates/countdown-days/src/store.rs": ("8e93b4d600c981736ce87da26fd5fcb713551c06f832e84500b8e12d9f005d1c", "709510b160ed8393a4623cd32585f388f2ee093b73f6954e25c979f9bed82e16"),
    "crates/countdown-days/src/win32.rs": ("9a5a08932f695efd9309c2e69701819bf0196689a50fe03cc15c32e23e44f43f", "d1d5b5af02c3dd73b3e3e7bb4cea642c7b720de20965f42a48d9f6e7fb9e8b2c"),
    "tools/countdown36-qa/countdown36_qa.py": (None, "c62be88d75ef281f5a5ec5a699c5b050e5a0548a17855cb35e00eb47b83c5e03"),
}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def optional_sha(path):
    return sha(path) if path.is_file() else None


def atomic_bytes(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + ".preview36-new")
    with temporary.open("xb") as stream:
        stream.write(data)
    os.replace(temporary, path)


def check_overlay(base, candidate):
    before = inventory(base)
    require(len(before) == BASE_FILES and tree_digest(before) == BASE_TREE, "Not the frozen .35 input")
    for name, (old, new) in OVERLAY.items():
        require(before.get(name) == old, "Unexpected base file: " + name)
        require(optional_sha(candidate / name) == new, "Unreviewed overlay bytes: " + name)
    candidate_names = set()
    for folder, dirs, files in os.walk(candidate):
        dirs[:] = [d for d in dirs if d not in ("target", ".git", "__pycache__")]
        for filename in files:
            path = Path(folder) / filename
            require(not path.is_symlink() and not getattr(path.lstat(), "st_file_attributes", 0) & 0x400,
                    "Link in candidate source")
            name = path.relative_to(candidate).as_posix()
            candidate_names.add(name)
            if name in OVERLAY or name.startswith("tools/countdown36-qa/"):
                continue
            require(before.get(name) == sha(path), "Outside-whitelist candidate change: " + name)
    require(not (before.keys() - candidate_names), "Candidate removed frozen source files")
    return before


def bump_version(source):
    replacements = {
        "crates/dock-preview/Cargo.toml": ('version = "0.6.0-preview.35"', f'version = "{VERSION}"'),
        "Cargo.lock": ('name = "harbor-dock-preview"\nversion = "0.6.0-preview.35"',
                       f'name = "harbor-dock-preview"\nversion = "{VERSION}"'),
    }
    for name, (old, new) in replacements.items():
        path = source / name
        data = path.read_text("utf8")
        require(data.count(old) == 1, "Unexpected version anchor: " + name)
        atomic_bytes(path, data.replace(old, new).encode("utf8"))


def prepare(base, candidate, out):
    before = check_overlay(base, candidate)
    source = out / "source"
    shutil.copytree(base, source)
    for name in OVERLAY:
        atomic_bytes(source / name, (candidate / name).read_bytes())
    bump_version(source)
    files = inventory(source)
    changes = [{"path": name, "before_sha256": before.get(name), "after_sha256": files.get(name)}
               for name in sorted(before.keys() | files.keys()) if before.get(name) != files.get(name)]
    require(len(files) == 885 and len(changes) == 9, "Unexpected cumulative .36 inventory")
    require(inventory(base) == before, "Frozen .35 input changed")
    write_json(out / "source.json", {"schema": 1, "version": VERSION, "baseline_version": BASE_VERSION,
        "baseline_files": BASE_FILES, "baseline_tree": BASE_TREE, "baseline_preserved": True,
        "files": len(files), "tree": tree_digest(files), "changes": changes,
        "overlay_files": len(OVERLAY), "outside_allowed": []})
    return source, files


def compiler_proxy(source, out, rustc, linker):
    script = HERE / "rustc_proxy.rs"
    folder = out / ("rustc-proxy-" + sha(script)[:12])
    executable = folder / "rustc-proxy.exe"
    if (folder / "verified.json").is_file():
        proof = json.loads((folder / "verified.json").read_bytes())
        require(proof["passed"] and proof["source_sha256"] == sha(script)
                and proof["real_rustc_sha256"] == sha(Path(rustc)) and proof["linker_sha256"] == sha(linker)
                and proof["exe_sha256"] == sha(executable), "Compiler proxy identity changed")
        return executable, proof
    require(not folder.exists(), "Retain the failed proxy attempt and use a new output")
    folder.mkdir()
    env = {"HARBOR_QA_REAL_RUSTC": rustc, "HARBOR_QA_LLD": str(linker)}
    flags = ["--edition=2021", "-C", "linker=" + str(linker), "-C", "linker-flavor=lld-link"]
    results = {}
    for name, args in (("compile", [rustc, *flags, str(script), "-o", str(executable)]),
            ("compile-tests", [rustc, *flags, "--test", str(script), "-o", str(folder / "tests.exe")]),
            ("tests", [str(folder / "tests.exe"), "--test-threads=2"])):
        stage = folder / name
        stage.mkdir()
        result = run(source, out / "unused-proxy-target", stage, 90, command=args, extra_env=env)
        write_json(stage / "receipt.json", result)
        require(result["test_command_passed"] and result["natural_exit"] and result["isolation_checks_passed"],
                "Compiler proxy stage failed: " + name)
        results[name] = {"natural_exit": True, "receipt_sha256": sha(stage / "receipt.json")}
    proof = {"schema": 1, "kind": "direct_fixture_rustc_lld_proxy", "passed": True,
        "source_sha256": sha(script), "real_rustc_sha256": sha(Path(rustc)), "linker_sha256": sha(linker),
        "exe_sha256": sha(executable), "tests": 4, "stages": results}
    write_json(folder / "verified.json", proof)
    print("PASS Rust compiler proxy; 4 contracts and natural exits", flush=True)
    return executable, proof


def execute(source, files, out, target, cargo_home):
    cargo, rustc, rustdoc = (tool(name) for name in ("cargo", "rustc", "rustdoc"))
    require(target.is_dir() and cargo_home.is_dir(), "Existing build and registry caches required")
    linker = Path(rustc).parent.parent / "lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe"
    require(linker.is_file(), "The installed Rust toolchain must include its Windows LLD linker")
    proxy, proxy_proof = compiler_proxy(source, out, rustc, linker)
    encoded = "\x1f".join(["-C", "linker=" + str(linker), "-C", "linker-flavor=lld-link"])
    env = {"CARGO_HOME": str(cargo_home), "RUSTC": str(proxy), "RUSTDOC": rustdoc,
           "CARGO_NET_OFFLINE": "true", "VSCMD_SKIP_SENDTELEMETRY": "1",
           "CARGO_ENCODED_RUSTFLAGS": encoded, "CARGO_ENCODED_RUSTDOCFLAGS": encoded,
           "PATH": str(Path(cargo).parent) + os.pathsep + os.environ["PATH"]}
    stages = {}

    def stage(name, args, timeout, expected_tests=None, expected_stdout=None):
        folder = out / name
        if (folder / "receipt.json").is_file():
            previous = json.loads((folder / "receipt.json").read_bytes())
            if previous.get("passed"):
                require(previous["version"] == VERSION and previous["tested_tree"] == tree_digest(files)
                        and previous["tested_files"] == len(files) and previous["tested_tree_preserved"],
                        "Existing passing stage has different source identity")
                require(all(sha(folder / part) == previous["logs"][part] for part in ("stdout.log", "stderr.log")),
                        "Existing passing stage log bytes changed")
                require(previous["execution"]["natural_exit"] and previous["execution"]["isolation_checks_passed"],
                        "Existing stage has no clean lifecycle")
                stages[name] = {"passed": True, "receipt_sha256": sha(folder / "receipt.json"),
                    "natural_exit": True, "input_desktop_unchanged": previous["execution"]["input_desktop_unchanged"],
                    "reused_existing_passing_stage": True}
                if "audit" in previous:
                    stages[name].update(counts=previous["audit"]["top_level_summary"],
                                        targets=previous["audit"]["top_level_completed_targets"])
                print("Reused exact passing " + name, flush=True)
                return
        if folder.exists():
            index = 2
            while (out / (name + f"-attempt-{index}")).exists():
                index += 1
            folder = out / (name + f"-attempt-{index}")
        folder.mkdir()
        print("Running " + name, flush=True)
        execution = run(source, target, folder, timeout, command=args, extra_env=env,
                        idle_timeout=120, test_idle_only=expected_tests is not None)
        preserved = inventory(source) == files
        receipt = {"schema": 1, "version": VERSION, "stage": name,
            "tested_files": len(files), "tested_tree": tree_digest(files), "tested_tree_preserved": preserved,
            "execution": execution, "logs": {name: sha(folder / name) for name in ("stdout.log", "stderr.log")}}
        if expected_tests is not None:
            audit = summarize(folder)
            receipt["audit"] = public_audit(audit)
            receipt["passed"] = bool(passed(execution, audit, preserved)
                and audit["top_level_summary"]["passed"] == expected_tests[0]
                and audit["top_level_summary"]["ignored"] == expected_tests[1]
                and audit["top_level_completed_targets"] == expected_tests[2])
        else:
            receipt["passed"] = bool(execution["test_command_passed"] and execution["natural_exit"]
                and execution["job_empty_before_close"] and execution["isolation_checks_passed"] and preserved)
            if expected_stdout is not None:
                receipt["stdout_matches"] = (folder / "stdout.log").read_text("utf8").splitlines() == [expected_stdout]
                receipt["passed"] = receipt["passed"] and receipt["stdout_matches"]
        write_json(folder / "receipt.json", receipt)
        stages[name] = {"passed": receipt["passed"], "receipt_sha256": sha(folder / "receipt.json"),
            "natural_exit": execution["natural_exit"], "input_desktop_unchanged": execution["input_desktop_unchanged"]}
        if "audit" in receipt:
            stages[name].update(counts=receipt["audit"]["top_level_summary"],
                                targets=receipt["audit"]["top_level_completed_targets"])
        print(name + " passed=" + str(receipt["passed"]), flush=True)
        require(receipt["passed"], "Stage failed; original logs retained: " + name)

    common = ["--offline", "--locked", "-j2"]
    stage("countdown", [cargo, "test", *common, "-p", "harbor-countdown-days", "--lib"], 600, (22, 0, 1))
    # .35: 1062 tests / 90 targets. The reviewed module adds ten tests and one example target.
    stage("workspace", [cargo, "test", *common, "--workspace", "--all-targets", "--no-fail-fast"],
          1200, (1072, 5, 91))
    stage("doctests", [cargo, "test", *common, "--workspace", "--doc"], 300, (3, 0, 54))
    stage("build", [cargo, "build", *common, "-p", "harbor-dock-preview", "--bin", "HarborDock"], 900)
    binary = target / "debug/HarborDock.exe"
    copied = out / "HarborDock.exe"
    with binary.open("rb") as original, copied.open("xb") as destination:
        shutil.copyfileobj(original, destination)
    binary_sha = sha(copied)
    for name, expected in (("version", VERSION_TEXT), ("countdown-days-check", COUNTDOWN_CHECK),
                           ("taskbar-check", TASKBAR_CHECK)):
        stage(name, [str(copied), "--" + name], 90, expected_stdout=expected)
    require(sha(copied) == binary_sha and inventory(source) == files, "Product changed during checks")
    result = {"schema": 1, "kind": "cumulative36_countdown_verification", "version": VERSION_TEXT,
        "files": len(files), "tree": tree_digest(files), "source_preserved": True,
        "base_version": BASE_VERSION, "base_tree": BASE_TREE, "build_cache_reused": True,
        "linker": "installed Rust bundled LLD", "linker_sha256": sha(linker),
        "direct_fixture_compiler_proxy": proxy_proof,
        "cargo_build_jobs": 2, "rust_test_threads": 2, "exe_sha256": binary_sha, "stages": stages,
        "passed": len(stages) == 7 and all(row["passed"] for row in stages.values())}
    write_json(out / "verified.json", result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result


def integrate(source, worktree, receipt_file):
    # Preflight every target before the first atomic replacement; keep all unrelated dirty files exact.
    for name, (old, new) in OVERLAY.items():
        require(optional_sha(source / name) == new, "Verified source overlay changed: " + name)
        require(optional_sha(worktree / name) in (old, new), "Concurrent worktree change: " + name)
    dirty = subprocess.check_output(["git", "diff", "--name-only", "-z"], cwd=worktree).decode("utf8").split("\0")
    unrelated = {name: sha(worktree / name) for name in dirty if name and name not in OVERLAY}
    index_before = subprocess.check_output(["git", "diff", "--cached", "--raw"], cwd=worktree)
    for name in OVERLAY:
        data = (source / name).read_bytes()
        if not (worktree / name).is_file() or (worktree / name).read_bytes() != data:
            atomic_bytes(worktree / name, data)
    require(all(sha(worktree / name) == value for name, value in unrelated.items()), "Unrelated dirty file changed")
    require(subprocess.check_output(["git", "diff", "--cached", "--raw"], cwd=worktree) == index_before,
            "Integration changed the Git index")
    write_json(receipt_file, {"schema": 1, "version": VERSION, "files": list(OVERLAY),
        "file_hashes": {name: sha(worktree / name) for name in OVERLAY}, "outside_allowed": [],
        "unrelated_tracked_dirty_preserved": len(unrelated), "index_preserved": True})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("base35", "candidate", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--target-cache", type=Path, required=True)
    parser.add_argument("--cargo-cache", type=Path, required=True)
    parser.add_argument("--worktree", type=Path)
    parser.add_argument("--prepare-only", action="store_true")
    parser.add_argument("--resume", action="store_true", help="Reuse this exact prepared source and retain all prior attempt logs")
    args = parser.parse_args()
    base, candidate = args.base35.resolve(strict=True), args.candidate.resolve(strict=True)
    out = args.out.resolve()
    require(base not in out.parents and candidate not in out.parents, "Output must remain outside both source inputs")
    if args.resume:
        proof = json.loads((out / "source.json").read_bytes())
        source = out / "source"
        files = inventory(source)
        require(proof["version"] == VERSION and len(files) == proof["files"] == 885
                and tree_digest(files) == proof["tree"] and proof["baseline_tree"] == BASE_TREE,
                "Prepared source changed before resume")
        require(all(optional_sha(source / name) == new for name, (_, new) in OVERLAY.items()),
                "Prepared overlay changed before resume")
    else:
        require(not out.exists(), "Choose a new output or explicitly resume the exact existing source")
        out.mkdir(parents=True)
        source, files = prepare(base, candidate, out)
    print(f"Prepared {len(files)} files for {VERSION}: {tree_digest(files)}", flush=True)
    if args.prepare_only:
        return 0
    execute(source, files, out, args.target_cache.resolve(strict=True), args.cargo_cache.resolve(strict=True))
    require(len(inventory(base)) == BASE_FILES and tree_digest(inventory(base)) == BASE_TREE, "Frozen input changed")
    if args.worktree:
        integrate(source, args.worktree.resolve(strict=True), out / "integration.json")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
