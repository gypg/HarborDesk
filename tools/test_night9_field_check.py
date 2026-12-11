"""Run isolated negative regressions for the Night9 portable field checker."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from typing import Any
import uuid


EXPECTED_VERSION_18 = "HarborDesk Dock 0.6.0-preview.18"
EXPECTED_VERSION_19 = "HarborDesk Dock 0.6.0-preview.19"
EXPECTED_SHA256_18 = "3a22ccd85bdf43a1ef1a9c01a4d7169479eefde77f7164e24b723e7cb86a46fb"
EXPECTED_SHA256_19 = "8ab0a254e8eb5fabb873ab8364804a5408246dddeaa214c055146f9c635520d0"
CHECKER = Path(__file__).with_name("night9-field-check.ps1")
SANDBOX_PREFIX = "HarborDock-Night9-Field-"
ABSOLUTE_PATH = re.compile(r"(?i)(?:[a-z]:[\\/]|\\\\[^\\/\s]+[\\/][^\\/\s]+|/(?:home|users)/[^/\s]+)")


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def load_portable(root: Path, version: str, expected_hash: str) -> tuple[Path, dict[str, Any]]:
    root = root.resolve(strict=True)
    if not root.is_dir():
        raise ValueError(f"portable {version} path is not a directory")
    exe = root / "HarborDock.exe"
    proof_path = root / "docs" / "verification.json"
    for path in (exe, proof_path):
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"portable {version} requires regular EXE and verification files")
    proof = json.loads(proof_path.read_text(encoding="utf-8-sig"))
    if proof.get("version") != version:
        raise ValueError(f"portable input version does not match {version}")
    if proof.get("binary_sha256", "").lower() != expected_hash:
        raise ValueError(f"portable input proof SHA-256 does not match the sealed {version} value")
    if sha256_file(exe) != expected_hash:
        raise ValueError(f"portable input EXE SHA-256 does not match the sealed {version} value")
    return exe, proof


def tree_fingerprint(root: Path) -> tuple[tuple[str, int, int, str], ...]:
    """Hash every ordinary input file and include its size and nanosecond mtime."""
    rows: list[tuple[str, int, int, str]] = []
    for current, dirs, files in os.walk(root, followlinks=False):
        base = Path(current)
        dirs.sort()
        files.sort()
        for name in dirs:
            child = base / name
            if child.is_symlink():
                raise ValueError("portable input contains a directory link")
        for name in files:
            path = base / name
            if path.is_symlink() or not path.is_file():
                raise ValueError("portable input contains a non-regular file")
            stat = path.stat()
            rows.append((path.relative_to(root).as_posix(), stat.st_size, stat.st_mtime_ns, sha256_file(path)))
    return tuple(rows)


def prepare_fixture(root: Path, name: str, exe_source: Path, proof: dict[str, Any]) -> Path:
    package = root / name
    (package / "docs").mkdir(parents=True)
    shutil.copyfile(exe_source, package / "HarborDock.exe")
    (package / "docs" / "verification.json").write_text(
        json.dumps(proof, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return package


def make_fixtures(
    root: Path,
    exe18: Path,
    proof18: dict[str, Any],
    exe19: Path,
    proof19: dict[str, Any],
) -> dict[str, Path]:
    fixtures = {
        "old_preview18": prepare_fixture(root, "old-preview18", exe18, proof18),
    }
    wrong_version = dict(proof19)
    wrong_version["version"] = "HarborDesk Dock 0.6.0-preview.20"
    fixtures["wrong_version"] = prepare_fixture(root, "wrong-version", exe19, wrong_version)

    # Keep valid .19 metadata with the genuine .18 executable to make the
    # executable/receipt mismatch independently observable.
    fixtures["exe_proof_hash_mismatch"] = prepare_fixture(
        root, "exe-proof-hash-mismatch", exe18, proof19
    )

    # Alter the genuine .19 image, then update its companion digest.  The pair
    # is internally self-consistent but neither artifact matches the sealed .19.
    fake = prepare_fixture(root, "self-consistent-unsealed", exe19, dict(proof19))
    fake_exe = fake / "HarborDock.exe"
    data = bytearray(fake_exe.read_bytes())
    if not data:
        raise ValueError("the .19 executable is empty")
    data[len(data) // 2] ^= 0x01
    fake_exe.write_bytes(data)
    counterfeit_proof = dict(proof19)
    counterfeit_proof["binary_sha256"] = hashlib.sha256(data).hexdigest()
    (fake / "docs" / "verification.json").write_text(
        json.dumps(counterfeit_proof, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    if sha256_file(fake_exe) != json.loads(
        (fake / "docs" / "verification.json").read_text(encoding="utf-8")
    )["binary_sha256"]:
        raise AssertionError("counterfeit fixture is not internally self-consistent")
    fixtures["self_consistent_unsealed"] = fake
    return fixtures


def discover_powershell() -> list[dict[str, str]]:
    choices = [
        ("Windows PowerShell 5.1", shutil.which("powershell.exe") or shutil.which("powershell"), "5.1"),
        ("pwsh", shutil.which("pwsh.exe") or shutil.which("pwsh"), "7."),
    ]
    found: list[dict[str, str]] = []
    for label, executable, prefix in choices:
        if not executable:
            raise RuntimeError(f"required PowerShell runtime not found: {label}")
        argv = [executable, "-NoLogo", "-NoProfile", "-NonInteractive"]
        if label == "Windows PowerShell 5.1":
            argv += ["-ExecutionPolicy", "Bypass"]
        argv += ["-Command", "$PSVersionTable.PSVersion.ToString()"]
        probe = subprocess.run(argv, capture_output=True, text=True, timeout=15, check=False)
        version = probe.stdout.strip()
        if probe.returncode != 0 or not version.startswith(prefix):
            raise RuntimeError(f"unexpected PowerShell runtime for {label}: exit={probe.returncode}")
        found.append({"label": label, "executable": executable, "version": version})
    return found


def invoke_checker(runtime: dict[str, str], package: Path, report: Path, timeout: int = 4) -> subprocess.CompletedProcess[bytes]:
    argv = [runtime["executable"], "-NoLogo", "-NoProfile", "-NonInteractive"]
    if runtime["label"] == "Windows PowerShell 5.1":
        argv += ["-ExecutionPolicy", "Bypass"]
    argv += ["-File", str(CHECKER), str(package), str(report), "-TimeoutSeconds", str(timeout)]
    # Windows PowerShell 5.1 writes its host text in the active console code
    # page.  The regression only needs the exit code and JSON file, so retain
    # raw output and avoid making the result depend on that code page.
    return subprocess.run(argv, capture_output=True, timeout=45, check=False)


def read_report(path: Path, returncode: int, expected_code: str, package: Path) -> dict[str, Any]:
    if returncode != 1 or not path.is_file():
        raise AssertionError(f"expected reported preflight rejection (exit 1) for {expected_code}")
    report = json.loads(path.read_text(encoding="utf-8-sig"))
    preflight = report.get("package_preflight", {})
    if report.get("status") != "FAIL" or preflight.get("failure_code") != expected_code:
        raise AssertionError(f"wrong rejection for {expected_code}: status={report.get('status')!r}, code={preflight.get('failure_code')!r}")
    if report.get("offline_probes") != []:
        raise AssertionError(f"{expected_code} reached executable probes")
    isolated = report.get("isolated_environment", {})
    if any(isolated.get(key) for key in ("appdata_isolated", "localappdata_isolated", "temp_isolated", "sandbox_removed")):
        raise AssertionError(f"{expected_code} passed preflight far enough to set up a child sandbox")
    serialized = json.dumps(report, ensure_ascii=False)
    if ABSOLUTE_PATH.search(serialized):
        raise AssertionError(f"{expected_code} report contains an absolute filesystem path")
    root_text = str(package.resolve()).casefold()
    if root_text in serialized.casefold():
        raise AssertionError(f"{expected_code} report contains its input package path")
    return report


def assert_no_report_written(result: subprocess.CompletedProcess[str], output: Path, expected_bytes: bytes | None = None) -> None:
    if result.returncode != 2:
        raise AssertionError(f"unsafe output path should exit 2, got {result.returncode}")
    if expected_bytes is None:
        if output.exists():
            raise AssertionError("checker created a report at a rejected path")
    elif not output.is_file() or output.read_bytes() != expected_bytes:
        raise AssertionError("checker overwrote or changed the existing report")


def ensure_outside_inputs(path: Path, inputs: tuple[Path, Path]) -> None:
    resolved = path.resolve()
    for source in inputs:
        if resolved == source or source in resolved.parents:
            raise ValueError("evidence directory must be outside both portable inputs")


def run(args: argparse.Namespace) -> dict[str, Any]:
    if not CHECKER.is_file():
        raise FileNotFoundError("night9-field-check.ps1 must be beside this regression script")
    exe18, proof18 = load_portable(args.v18_dir, EXPECTED_VERSION_18, EXPECTED_SHA256_18)
    exe19, proof19 = load_portable(args.v19_dir, EXPECTED_VERSION_19, EXPECTED_SHA256_19)
    roots = (args.v18_dir.resolve(strict=True), args.v19_dir.resolve(strict=True))
    before = {str(path): tree_fingerprint(path) for path in roots}
    runtimes = discover_powershell()

    with tempfile.TemporaryDirectory(prefix="HarborNight9Negative-") as fixture_temp:
        fixture_root = Path(fixture_temp)
        fixtures = make_fixtures(fixture_root, exe18, proof18, exe19, proof19)

        if args.evidence_dir is None:
            evidence_root = fixture_root / "evidence"
            evidence_root.mkdir()
        else:
            evidence_base = args.evidence_dir.resolve()
            ensure_outside_inputs(evidence_base, roots)
            evidence_base.mkdir(parents=True, exist_ok=True)
            evidence_root = evidence_base / ("night9-field-negative-" + datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:8])
            evidence_root.mkdir()

        cases: list[dict[str, Any]] = []
        generated_reports: list[Path] = []
        preflight_cases = (
            ("old_preview18", "version_mismatch"),
            ("wrong_version", "version_mismatch"),
            ("exe_proof_hash_mismatch", "exe_sha256_mismatch"),
            ("self_consistent_unsealed", "not_the_qualified_exe"),
        )
        for runtime in runtimes:
            runtime_tag = "winps51" if runtime["label"] == "Windows PowerShell 5.1" else "pwsh"
            for fixture_name, expected_code in preflight_cases:
                package = fixtures[fixture_name]
                report_path = evidence_root / f"{runtime_tag}-{fixture_name}.json"
                result = invoke_checker(runtime, package, report_path)
                report = read_report(report_path, result.returncode, expected_code, package)
                generated_reports.append(report_path)
                cases.append({
                    "runtime": runtime["label"],
                    "case": fixture_name,
                    "status": "PASS",
                    "exit_code": result.returncode,
                    "rejection": report["package_preflight"]["failure_code"],
                    "before_executable_launch": not report["offline_probes"] and not report["isolated_environment"]["localappdata_isolated"],
                })

            existing_fixture = fixtures["old_preview18"]
            existing = evidence_root / f"{runtime_tag}-existing-report.json"
            sentinel = b'{"sentinel":"keep-existing"}\n'
            existing.write_bytes(sentinel)
            existing_run = invoke_checker(runtime, existing_fixture, existing)
            assert_no_report_written(existing_run, existing, sentinel)
            cases.append({"runtime": runtime["label"], "case": "existing_report_not_overwritten", "status": "PASS", "exit_code": existing_run.returncode})

            package = fixtures["old_preview18"]
            contained = package / "rejected-report.json"
            contained_run = invoke_checker(runtime, package, contained)
            assert_no_report_written(contained_run, contained)
            cases.append({"runtime": runtime["label"], "case": "report_inside_package_rejected", "status": "PASS", "exit_code": contained_run.returncode})

        after = {str(path): tree_fingerprint(path) for path in roots}
        if before != after:
            raise AssertionError("one or more supplied portable input files changed during negative tests")
        cases.append({"case": "portable_inputs_unchanged", "status": "PASS", "directories_checked": len(roots)})

        for report_path in generated_reports:
            contents = json.loads(report_path.read_text(encoding="utf-8-sig"))
            serialized = json.dumps(contents, ensure_ascii=False)
            if ABSOLUTE_PATH.search(serialized):
                raise AssertionError(f"private absolute path leaked into JSON: {report_path.name}")
        cases.append({"case": "json_path_privacy", "status": "PASS", "reports_checked": len(generated_reports)})

        summary = {
            "schema_version": 1,
            "status": "PASS",
            "field_checker": CHECKER.name,
            "sealed_preview19_sha256": EXPECTED_SHA256_19,
            "runtimes": [{"name": item["label"], "version": item["version"]} for item in runtimes],
            "negative_cases": cases,
            "report_files": sorted(path.name for path in generated_reports),
        }
        if args.evidence_dir is not None:
            summary_path = evidence_root / "negative-regression-summary.json"
            with summary_path.open("x", encoding="utf-8", newline="\n") as output:
                json.dump(summary, output, ensure_ascii=False, indent=2)
                output.write("\n")
            summary["evidence_relative_directory"] = evidence_root.name
        return summary


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--v18-dir", type=Path, required=True, help="local extracted .18 portable directory")
    parser.add_argument("--v19-dir", type=Path, required=True, help="local extracted .19 portable directory")
    parser.add_argument("--evidence-dir", type=Path, help="optional directory for JSON evidence reports")
    args = parser.parse_args()
    try:
        result = run(args)
    except Exception as error:
        print(json.dumps({"status": "FAIL", "error_type": type(error).__name__, "error": str(error)}, ensure_ascii=False, indent=2))
        return 1
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
