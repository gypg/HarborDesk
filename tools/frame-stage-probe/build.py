#!/usr/bin/env python3
"""Build an unmistakable diagnostic .26 in a NEW, offline source snapshot."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import sys
import tarfile
from datetime import datetime, timezone

import patch_source

HERE = Path(__file__).resolve().parent
FROZEN_SHA256 = "07fa40edcd113f214abf629a59fd6ee797e5c3a273b6a902331c91e9a13bd40c"
VERSION = "0.6.0-preview.26"
IDENTITY = f"HarborDesk Dock {VERSION} FRAME-STAGE-PROBE diagnostic source=876345d1 NOT-FOR-DISTRIBUTION"
BINARY = "HarborDock-frame-stage-probe-26.exe"


def digest(path: Path) -> str:
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def no_reparse(path: Path) -> None:
    """Inspect unresolved absolute components; resolve() alone hides junctions."""
    absolute = Path(os.path.abspath(path))
    for part in [*reversed(absolute.parents), absolute]:
        if not part.exists() and not part.is_symlink():
            continue
        info = part.lstat()
        if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400:
            raise ValueError("reparse/symlink component is forbidden")


def new_output(path: Path, repo: Path) -> Path:
    path = Path(os.path.abspath(path))
    no_reparse(path)
    if path.exists():
        raise ValueError("output already exists; use a new directory")
    repo = repo.resolve(strict=True)
    if path == repo or repo in path.parents or path in repo.parents:
        raise ValueError("output must be outside the worktree and its ancestors")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.mkdir()  # exclusive claim; no replace, cleanup, or destructive retry
    return path


def safe_member(name: str) -> str:
    if not name or "\\" in name or "\x00" in name or name.startswith("/"):
        raise ValueError("unsafe archive member name")
    parts = name.rstrip("/").split("/")
    reserved = {"con", "prn", "aux", "nul", *(f"com{i}" for i in range(1, 10)), *(f"lpt{i}" for i in range(1, 10))}
    for part in parts:
        if (part in ("", ".", "..") or any(c in part for c in '<>:"|?*')
                or part.endswith((".", " ")) or part.split(".")[0].casefold() in reserved):
            raise ValueError("unsafe archive member component")
    return str(PurePosixPath(*parts))


def extract_source(archive: Path, destination: Path) -> dict[str, str]:
    """Validate the entire tar before writing; ignore permissions and PAX paths."""
    with tarfile.open(archive, "r:") as source:
        members = source.getmembers()
        names: dict[str, str] = {}
        size = 0
        for member in members:
            name = safe_member(member.name)
            if not (member.isfile() or member.isdir()) or member.issym() or member.islnk():
                raise ValueError("non-regular source archive member")
            folded = name.casefold()
            if folded in names:
                raise ValueError("duplicate/case-colliding archive member")
            names[folded] = name
            size += member.size
        if size > 1_073_741_824 or len(members) > 60_000:
            raise ValueError("source archive exceeds diagnostic build bounds")
        destination.mkdir()
        hashes = {}
        for member in members:
            name = safe_member(member.name)
            target = destination.joinpath(*PurePosixPath(name).parts)
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            target.parent.mkdir(parents=True, exist_ok=True)
            incoming = source.extractfile(member)
            if incoming is None:
                raise ValueError("missing source archive member bytes")
            with incoming, target.open("xb") as out:
                shutil.copyfileobj(incoming, out)
            hashes[name] = digest(target)
        return hashes


def json_new(path: Path, value: dict) -> None:
    with path.open("x", encoding="utf-8", newline="\n") as out:
        json.dump(value, out, ensure_ascii=False, indent=2, sort_keys=True)
        out.write("\n")


def run(arguments: list[str], *, cwd: Path, env: dict | None = None,
        log: Path | None = None, timeout: int = 1800) -> str:
    options = {"cwd": cwd, "env": env, "timeout": timeout,
               "creationflags": getattr(subprocess, "CREATE_NO_WINDOW", 0)}
    if log is not None:
        with log.open("xb") as output:
            result = subprocess.run(arguments, stdout=output, stderr=subprocess.STDOUT, **options)
        if result.returncode:
            raise ValueError(f"offline command failed ({log.name}; exit {result.returncode})")
        return log.read_text(encoding="utf-8", errors="replace")
    result = subprocess.run(arguments, stdout=subprocess.PIPE, stderr=subprocess.PIPE, **options)
    if result.returncode:
        raise ValueError(f"command failed (exit {result.returncode})")
    return result.stdout.decode("utf-8", errors="strict").strip()


def build(repo: Path, output: Path, frozen: Path, expected_sha: str, prepare_only: bool) -> dict:
    if os.name != "nt":
        raise ValueError("the diagnostic build requires native Windows/MSVC")
    if not re.fullmatch("[0-9a-f]{64}", expected_sha):
        raise ValueError("expected frozen SHA256 must be 64 lowercase hex characters")
    no_reparse(repo)
    no_reparse(frozen)
    if digest(frozen) != expected_sha:
        raise ValueError("frozen EXE SHA256 differs from the trusted input")
    resolved_commit = run(["git", "rev-parse", "--verify", patch_source.COMMIT + "^{commit}"], cwd=repo)
    if resolved_commit != patch_source.COMMIT:
        raise ValueError("fixed source commit differs")
    output = new_output(output, repo)
    receipt = {
        "schema": 1, "diagnostic": True, "distribution": False,
        "source_commit": patch_source.COMMIT, "source_version": VERSION,
        "created_utc": datetime.now(timezone.utc).isoformat(),
        "frozen_exe_sha256_before": expected_sha,
        "capture_status": "not_run_screen_reserved_by_mainline",
    }
    try:
        archive = output / "source.tar"
        run(["git", "archive", "--format=tar", "--output", str(archive), patch_source.COMMIT], cwd=repo)
        receipt["source_archive_sha256"] = digest(archive)
        source = output / "source"
        original = extract_source(archive, source)
        before = {path: source.joinpath(path).read_bytes() for path in patch_source.EDITS}
        after = patch_source.patched(before, HERE.joinpath("frame_probe.rs").read_bytes())
        receipt["frame_policy_checks"] = patch_source.scheduling_invariants(before, after)
        patch_bytes = patch_source.unified_patch(before, after)
        if patch_bytes != HERE.joinpath("instrumentation.patch").read_bytes():
            raise ValueError("reviewable patch and patch generator disagree")
        patch_path = output / "instrumentation.patch"
        with patch_path.open("xb") as out:
            out.write(patch_bytes)
        # Also exercise the ordinary git patch consumer before doing any edits.
        run(["git", "apply", "--check", str(patch_path)], cwd=source)
        run(["git", "apply", str(patch_path)], cwd=source)
        for path, data in after.items():
            if source.joinpath(path).read_bytes() != data:
                raise ValueError("git patch readback differs from the exact transform")
        receipt["patch_sha256"] = digest(patch_path)
        receipt["tool_sha256"] = {p.name: digest(p) for p in sorted(HERE.glob("*")) if p.is_file()}
        receipt["changed_source"] = {
            path: {"before": original.get(path), "after": hashlib.sha256(data).hexdigest()}
            for path, data in sorted(after.items())
        }
        for name in ("Cargo.toml", "Cargo.lock", "crates/dock-preview/Cargo.toml"):
            if digest(source / name) != original[name]:
                raise ValueError("workspace/manifest/lock unexpectedly changed")
        # Every snapshot file is audited, not merely the patch allowlist.
        current = {str(p.relative_to(source).as_posix()): digest(p) for p in source.rglob("*") if p.is_file()}
        expected = dict(original, **{p: hashlib.sha256(v).hexdigest() for p, v in after.items()})
        if current != expected:
            raise ValueError("source snapshot contains an unplanned edit")
        target = output / "target"
        target.mkdir()
        if any(target.iterdir()):
            raise ValueError("target is not empty")
        receipt["fresh_target"] = True
        if prepare_only:
            receipt["result"] = "PREPARED_NOT_BUILT"
        else:
            env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_NET_OFFLINE="true")
            # Inherited telemetry is never used by --version or the pure tests.
            for key in ("HARBORDOCK_STAGE_TRACE", "HARBORDOCK_FRAME_TRACE", "HARBORDOCK_PRESENT_TRACE"):
                env.pop(key, None)
            for key in ("RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "RUSTFLAGS"):
                env.pop(key, None)
            env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join([
                "-Ctarget-feature=+crt-static", "-Clink-arg=/Brepro", "-Clink-arg=/PDBALTPATH:%_PDB%",
                f"--remap-path-prefix={source}=/src/HarborDesk-frame-stage-probe",
                f"--remap-path-prefix={target}=/target",
                f"--remap-path-prefix={Path.home()}=/build-user",
                f"--remap-path-prefix={env.get('CARGO_HOME', Path.home() / '.cargo')}=/cargo",
                f"--remap-path-prefix={env.get('RUSTUP_HOME', Path.home() / '.rustup')}=/rustup",
            ])
            python_tests = run([sys.executable, "-m", "unittest", "discover", "-s", str(HERE),
                                "-p", "test_probe.py", "-v"], cwd=output, env=env,
                               log=output / "python-tests.log", timeout=60)
            python_count = re.search(r"Ran (\d+) tests?", python_tests)
            if not python_count or not re.search(r"\nOK\s*$", python_tests):
                raise ValueError("Python positive/negative regression did not report success")
            receipt["python_tests_passed"] = int(python_count[1])
            rust_tests = output / "frame-probe-tests.exe"
            run(["rustc", "--edition=2021", "--test", "-C", "target-feature=+crt-static",
                 "--remap-path-prefix", f"{HERE}=/probe-tools", str(HERE / "frame_probe.rs"),
                 "-o", str(rust_tests)], cwd=output, env=env, log=output / "rust-test-build.log")
            tests = run([str(rust_tests)], cwd=output, env=env, log=output / "rust-tests.log")
            count = re.search(r"test result: ok\. (\d+) passed; (\d+) failed", tests)
            if not count or count[2] != "0":
                raise ValueError("pure Rust tests did not report success")
            receipt["rust_tests_passed"] = int(count[1])
            harness = output / "constructed-qpc-handoff.exe"
            run(["rustc", "--edition=2021", "-C", "target-feature=+crt-static",
                 "--remap-path-prefix", f"{HERE}=/probe-tools", str(HERE / "synthetic.rs"),
                 "-o", str(harness)], cwd=output, env=env, log=output / "constructed-build.log")
            constructed_trace = output / "constructed-qpc.jsonl"
            run([str(harness)], cwd=output, env=dict(env, HARBORDOCK_STAGE_TRACE=str(constructed_trace)),
                log=output / "constructed-run.log", timeout=30)
            import analyze
            header, rows, footer, sha = analyze.read_trace(constructed_trace)
            synthetic_report = analyze.analyze_records(header, rows, footer, sha, "constructed-qpc-handoff")
            if (not synthetic_report["integrity_ok"] or synthetic_report["event_source"] != "constructed"
                    or synthetic_report["statuses"] != {"discarded": 3, "executed": 1, "rejected_at_frame": 1}
                    or not any(t["entry_before_post_return"] for t in synthetic_report["tickets"])):
                raise ValueError("actual QPC writer/handoff readback failed")
            json_new(output / "constructed-report.json", synthetic_report)
            receipt["constructed_qpc_handoff"] = "passed_windowless_not_a_render_capture"
            receipt["constructed_trace_sha256"] = sha
            run(["cargo", "build", "--release", "--locked", "--offline", "--target",
                 "x86_64-pc-windows-msvc", "-p", "harbor-dock-preview"], cwd=source, env=env,
                log=output / "offline-build.log")
            binary = output / BINARY
            with (target / "x86_64-pc-windows-msvc/release/HarborDock.exe").open("rb") as src, binary.open("xb") as dst:
                shutil.copyfileobj(src, dst)
            identity_trace = output / "identity-only-qpc.jsonl"
            version = run([str(binary), "--version"], cwd=output,
                          env=dict(env, HARBORDOCK_STAGE_TRACE=str(identity_trace),
                                   LOCALAPPDATA=str(output / "identity-local"),
                                   APPDATA=str(output / "identity-roaming")), timeout=30)
            if version != IDENTITY:
                raise ValueError("diagnostic binary identity differs")
            header, rows, footer, sha = analyze.read_trace(identity_trace)
            identity_report = analyze.analyze_records(header, rows, footer, sha, "version-only-no-render")
            if not identity_report["integrity_ok"] or identity_report["ticket_count"] != 0:
                raise ValueError("diagnostic EXE non-UI writer readback failed")
            json_new(output / "identity-only-report.json", identity_report)
            receipt["binary_writer_smoke"] = "version_only_passed_no_window"
            for name in ("Cargo.toml", "Cargo.lock", "crates/dock-preview/Cargo.toml"):
                if digest(source / name) != original[name]:
                    raise ValueError("build changed workspace/manifest/lock")
            receipt.update(result="BUILT_OFFLINE_NOT_CAPTURED", binary=BINARY,
                           exe_sha256=digest(binary), binary_identity=version,
                           rustc=run(["rustc", "--version"], cwd=output),
                           cargo=run(["cargo", "--version"], cwd=output))
        receipt["frozen_exe_sha256_after"] = digest(frozen)
        if receipt["frozen_exe_sha256_after"] != expected_sha:
            raise ValueError("frozen EXE changed during the diagnostic build")
        json_new(output / "build-receipt.json", receipt)
        return receipt
    except Exception as error:
        receipt["result"] = "FAILED"
        # No host paths/exception strings are copied to the public receipt.
        receipt["error_category"] = type(error).__name__
        receipt["frozen_exe_sha256_after"] = digest(frozen)
        json_new(output / "build-failed.json", receipt)
        raise


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="NEW directory outside the worktree")
    parser.add_argument("--frozen-exe", type=Path, required=True)
    parser.add_argument("--expect-frozen-sha256", default=FROZEN_SHA256)
    parser.add_argument("--prepare-only", action="store_true")
    args = parser.parse_args()
    try:
        report = build(args.repo, args.output, args.frozen_exe, args.expect_frozen_sha256, args.prepare_only)
    except (ValueError, OSError, subprocess.SubprocessError, KeyError) as error:
        # More detailed compiler diagnostics stay in the separate local log.
        print(f"ERROR: {error}" if isinstance(error, ValueError) else f"ERROR: {type(error).__name__}", file=sys.stderr)
        return 1
    print(json.dumps(report, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
