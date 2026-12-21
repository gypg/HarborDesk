"""Verify and independently rebuild a distributed HarborDesk source archive offline."""

import argparse
import fnmatch
import hashlib
import json
import os
import re
import shutil
import stat
import subprocess
import tomllib
import unicodedata
import zipfile
from pathlib import Path, PurePosixPath


COMMIT_RE = re.compile(r"[0-9a-f]{40}\Z")
SHA256_RE = re.compile(r"[0-9a-f]{64}\Z")
VERSION_RE = re.compile(r"\d+\.\d+\.\d+-preview\.\d+\Z")
RELEASE_DISTRIBUTIONS = {"candidate", "public"}
MAX_ARCHIVE_MEMBERS = 200_000
MAX_UNCOMPRESSED_BYTES = 2 * 1024 * 1024 * 1024
MAX_MEMBER_BYTES = 256 * 1024 * 1024
REQUIRED_MEMBERS = (
    "Cargo.toml",
    "Cargo.lock",
    "crates/dock-preview/Cargo.toml",
    "tools/build-public.ps1",
    "docs/verification.json",
)


def sha256_file(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _input_file(path, description):
    try:
        resolved = Path(path).resolve(strict=True)
        if not resolved.is_file():
            raise OSError
        return resolved
    except (OSError, RuntimeError, ValueError):
        raise ValueError(f"{description} is unavailable") from None


def _valid_sha(value, description):
    if not isinstance(value, str) or not SHA256_RE.fullmatch(value):
        raise ValueError(f"invalid {description} SHA-256")
    return value


def _safe_member_name(info):
    name = info.filename
    if (
        not name
        or "\\" in name
        or "\x00" in name
        or name.startswith("/")
        or re.match(r"^[A-Za-z]:", name)
        or any(ord(char) < 32 for char in name)
    ):
        raise ValueError("source archive contains an unsafe path")

    is_directory = info.is_dir()
    stripped = name[:-1] if is_directory else name
    parts = stripped.split("/")
    if not stripped or any(part in ("", ".", "..") for part in parts):
        raise ValueError("source archive contains an unsafe path")
    for part in parts:
        if (
            any(char in '<>:"|?*' for char in part)
            or part.endswith((".", " "))
            or re.match(r"^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\..*)?$", part, re.I)
        ):
            raise ValueError("source archive contains an unsafe path")

    mode = (info.external_attr >> 16) & 0xFFFF
    file_type = stat.S_IFMT(mode)
    if file_type not in (0, stat.S_IFREG, stat.S_IFDIR):
        raise ValueError("source archive contains a link or special file")
    if is_directory and file_type == stat.S_IFREG:
        raise ValueError("source archive contains a malformed directory entry")
    if not is_directory and file_type == stat.S_IFDIR:
        raise ValueError("source archive contains a malformed file entry")
    if info.flag_bits & 1:
        raise ValueError("source archive contains encrypted content")
    if info.file_size > MAX_MEMBER_BYTES:
        raise ValueError("source archive member exceeds the size limit")
    return tuple(parts), is_directory


def _check_archive_paths(archive):
    entries = archive.infolist()
    if not entries or len(entries) > MAX_ARCHIVE_MEMBERS:
        raise ValueError("source archive has an invalid member count")

    roots = set()
    names = {}
    files = set()
    directories = set()
    total_size = 0
    for info in entries:
        parts, is_directory = _safe_member_name(info)
        roots.add(parts[0].casefold())
        canonical = "/".join(parts)
        folded = unicodedata.normalize("NFC", canonical).casefold()
        previous = names.get(folded)
        if previous is not None:
            raise ValueError("source archive contains duplicate or aliased paths")
        names[folded] = canonical
        (directories if is_directory else files).add(folded)
        total_size += info.file_size
        if total_size > MAX_UNCOMPRESSED_BYTES:
            raise ValueError("source archive exceeds the size limit")

    if len(roots) != 1:
        raise ValueError("source archive must contain one root")
    for file_name in files:
        parent = PurePosixPath(file_name)
        while parent.parent != parent:
            parent = parent.parent
            if str(parent).casefold() in files:
                raise ValueError("source archive has conflicting paths")
    if files & directories:
        raise ValueError("source archive has conflicting paths")
    return entries


def _check_workspace(manifest_bytes, relative_names):
    try:
        root_manifest = tomllib.loads(manifest_bytes.decode("utf-8"))
    except (UnicodeDecodeError, tomllib.TOMLDecodeError):
        raise ValueError("workspace manifest is invalid") from None
    workspace = root_manifest.get("workspace")
    if not isinstance(workspace, dict):
        raise ValueError("workspace manifest is missing")

    manifests = {
        str(PurePosixPath(name).parent)
        for name in relative_names
        if PurePosixPath(name).name == "Cargo.toml"
    }
    for group in ("members", "default-members"):
        patterns = workspace.get(group, [])
        if not isinstance(patterns, list) or any(not isinstance(item, str) for item in patterns):
            raise ValueError("workspace member list is invalid")
        for pattern in patterns:
            if not any(fnmatch.fnmatchcase(candidate, pattern) for candidate in manifests):
                raise ValueError("workspace member manifest is missing")


def inspect_source_zip(source_zip, trusted_sha256, expected_commit, executable_sha256):
    """Validate the externally trusted archive and its embedded release evidence."""
    if not isinstance(expected_commit, str) or not COMMIT_RE.fullmatch(expected_commit):
        raise ValueError("verification commit must be a full lowercase commit SHA")
    _valid_sha(trusted_sha256, "trusted archive")
    _valid_sha(executable_sha256, "comparison EXE")
    source_zip = _input_file(source_zip, "source ZIP")
    actual_sha = sha256_file(source_zip)
    if actual_sha != trusted_sha256:
        raise ValueError("source ZIP SHA-256 does not match the trusted value")

    try:
        archive = zipfile.ZipFile(source_zip)
    except (OSError, zipfile.BadZipFile):
        raise ValueError("source archive is not a readable ZIP") from None
    with archive:
        entries = _check_archive_paths(archive)
        try:
            comment = archive.comment.decode("ascii")
        except UnicodeDecodeError:
            raise ValueError("source ZIP commit comment is not ASCII") from None
        if comment != expected_commit:
            raise ValueError("source ZIP commit comment does not match the expected commit")
        try:
            damaged = archive.testzip()
        except (OSError, RuntimeError, zipfile.BadZipFile):
            raise ValueError("source ZIP integrity check failed") from None
        if damaged is not None:
            raise ValueError("source ZIP integrity check failed")

        root_names = {info.filename.split("/", 1)[0] for info in entries}
        if len(root_names) != 1:
            raise ValueError("source archive must contain one root")
        root_name = root_names.pop()
        prefix = root_name + "/"
        relative_names = []
        file_entries = {}
        for info in entries:
            if info.is_dir():
                continue
            if not info.filename.startswith(prefix):
                raise ValueError("source archive contains content outside its root")
            relative = info.filename[len(prefix) :]
            if not relative:
                raise ValueError("source archive contains an invalid root file")
            relative_names.append(relative)
            file_entries[relative] = info

        if "Cargo.toml" not in file_entries:
            raise ValueError("workspace manifest is missing")
        _check_workspace(archive.read(file_entries["Cargo.toml"]), relative_names)
        if any(required not in file_entries for required in REQUIRED_MEMBERS):
            raise ValueError("source archive is missing required build or verification files")
        launcher = archive.read(file_entries["tools/build-public.ps1"])
        if (
            b"buildguard.psm1" in launcher.lower()
            and "tools/BuildGuard.psm1" not in file_entries
        ):
            raise ValueError(
                "source archive is missing required build helper: tools/BuildGuard.psm1"
            )
        try:
            lock = tomllib.loads(archive.read(file_entries["Cargo.lock"]).decode("utf-8"))
            product_manifest = tomllib.loads(
                archive.read(file_entries["crates/dock-preview/Cargo.toml"]).decode("utf-8")
            )
            proof_raw = archive.read(file_entries["docs/verification.json"])
            if len(proof_raw) > 512 * 1024:
                raise ValueError("verification record exceeds the size limit")
            proof = json.loads(proof_raw.decode("utf-8"))
        except (UnicodeDecodeError, tomllib.TOMLDecodeError, json.JSONDecodeError):
            raise ValueError("source manifest or verification record is invalid") from None

    package = product_manifest.get("package")
    if not isinstance(package, dict) or package.get("name") != "harbor-dock-preview":
        raise ValueError("Dock package manifest is invalid")
    version = package.get("version")
    if not isinstance(version, str) or not VERSION_RE.fullmatch(version):
        raise ValueError("Dock manifest version is invalid")
    lock_packages = lock.get("package")
    if not isinstance(lock_packages, list) or not any(
        isinstance(item, dict)
        and item.get("name") == "harbor-dock-preview"
        and item.get("version") == version
        for item in lock_packages
    ):
        raise ValueError("Cargo lockfile does not contain the manifest version")
    if root_name != f"HarborDesk-{version}":
        raise ValueError("source archive root does not match its version")
    expected_title = f"HarborDesk Dock {version}"
    if not isinstance(proof, dict):
        raise ValueError("verification record is invalid")
    distribution = proof.get("distribution", "public")
    if not isinstance(distribution, str) or distribution not in RELEASE_DISTRIBUTIONS:
        raise ValueError("verification record has an unsupported distribution channel")
    if proof.get("version") != expected_title:
        raise ValueError("verification record version does not match the source manifest")
    product_commit = proof.get("product_source_commit")
    if not isinstance(product_commit, str) or not COMMIT_RE.fullmatch(product_commit):
        raise ValueError("verification record source commit is invalid")
    if proof.get("clean_source_binary_identical") is not True:
        raise ValueError("verification record does not assert a clean identical source build")
    proof_exe_sha = _valid_sha(proof.get("binary_sha256"), "verification EXE")
    if proof_exe_sha != executable_sha256:
        raise ValueError("comparison EXE SHA-256 does not match the verification record")
    proof_archive_sha = _valid_sha(
        proof.get("source_archive_sha256"), "verification source archive"
    )
    if root_name != f"HarborDesk-{version}":
        raise ValueError("source archive root does not match its version")

    native_suite = proof.get("native_suite")
    if native_suite is not None and (
        not isinstance(native_suite, dict)
        or native_suite.get("passed") is not True
        or native_suite.get("exe_sha256") != proof_exe_sha
    ):
        raise ValueError("verification native-suite record does not match its EXE")

    return {
        "source_zip": source_zip,
        "root_name": root_name,
        "verification_commit": expected_commit,
        "product_commit": product_commit,
        "distribution": distribution,
        "version": version,
        "title": expected_title,
        "archive_sha256": actual_sha,
        "proof_archive_sha256": proof_archive_sha,
        "executable_sha256": proof_exe_sha,
    }


def executable_version(executable):
    flags = {"timeout": 30, "stdout": subprocess.PIPE, "stderr": subprocess.PIPE}
    if os.name == "nt":
        flags["creationflags"] = subprocess.CREATE_NO_WINDOW
    try:
        result = subprocess.run(
            [str(executable), "--version"],
            check=False,
            **flags,
        )
    except (OSError, subprocess.SubprocessError):
        raise ValueError("EXE version command could not be completed") from None
    if result.returncode != 0:
        raise ValueError("EXE version command failed")
    return result.stdout.decode("utf-8", errors="replace").strip()


def run_offline_build(source_root, target_dir):
    if os.name != "nt":
        raise ValueError("offline distributable rebuild requires Windows")
    shell = shutil.which("pwsh") or shutil.which("powershell")
    if not shell:
        raise ValueError("PowerShell is unavailable for the offline build")
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(target_dir.resolve())
    flags = {"stdout": subprocess.PIPE, "stderr": subprocess.STDOUT, "timeout": 1200}
    if hasattr(subprocess, "CREATE_NO_WINDOW"):
        flags["creationflags"] = subprocess.CREATE_NO_WINDOW
    try:
        result = subprocess.run(
            [
                shell,
                "-NoProfile",
                "-NonInteractive",
                "-File",
                str(source_root / "tools" / "build-public.ps1"),
                "-Offline",
            ],
            cwd=source_root,
            env=env,
            check=False,
            **flags,
        )
    except subprocess.TimeoutExpired:
        raise ValueError("offline source build timed out") from None
    except OSError:
        raise ValueError("offline source build could not be started") from None
    if result.returncode != 0:
        raise ValueError(f"offline source build failed (exit {result.returncode})")
    executable = target_dir / "x86_64-pc-windows-msvc" / "release" / "HarborDock.exe"
    if not executable.is_file():
        raise ValueError("offline source build did not produce HarborDock.exe")
    return executable


def _extract_source(source_zip, entries, root_name, destination):
    root_path = destination / root_name
    root_path.mkdir(parents=True, exist_ok=False)
    with zipfile.ZipFile(source_zip) as archive:
        for info in entries:
            parts, is_directory = _safe_member_name(info)
            relative_parts = parts[1:]
            target = root_path.joinpath(*relative_parts) if relative_parts else root_path
            if is_directory:
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with target.open("xb") as stream:
                    stream.write(archive.read(info))
    return root_path


def _stage_source_zip(source_zip, destination, trusted_sha256, expected_commit, executable_sha256):
    staged = destination / "source.zip"
    digest = hashlib.sha256()
    try:
        with Path(source_zip).open("rb") as source, staged.open("xb") as copy:
            for chunk in iter(lambda: source.read(1024 * 1024), b""):
                digest.update(chunk)
                copy.write(chunk)
    except OSError:
        raise ValueError("source ZIP could not be staged") from None
    if digest.hexdigest() != trusted_sha256:
        raise ValueError("source ZIP changed after its trusted hash was checked")
    return inspect_source_zip(staged, trusted_sha256, expected_commit, executable_sha256)


def rebuild(source_zip, trusted_sha256, expected_commit, comparison_exe, output_directory):
    """Validate, build in a new isolated directory, compare bytes, and write a path-free receipt."""
    comparison_exe = _input_file(comparison_exe, "comparison EXE")
    candidate_sha = sha256_file(comparison_exe)
    details = inspect_source_zip(
        source_zip, trusted_sha256, expected_commit, candidate_sha
    )
    if executable_version(comparison_exe) != details["title"]:
        raise ValueError("comparison EXE version does not match the verification record")
    if sha256_file(comparison_exe) != candidate_sha:
        raise ValueError("comparison EXE changed during version verification")

    try:
        output = Path(output_directory).resolve()
    except (OSError, RuntimeError, ValueError):
        raise ValueError("new output directory is unavailable") from None
    if output.exists():
        raise FileExistsError("new output directory already exists")
    try:
        output.mkdir(parents=True, exist_ok=False)
    except FileExistsError:
        raise FileExistsError("new output directory already exists") from None
    except OSError:
        raise ValueError("new output directory could not be created") from None

    details = _stage_source_zip(
        details["source_zip"],
        output,
        trusted_sha256,
        expected_commit,
        candidate_sha,
    )
    source_dir = output / "source"
    source_dir.mkdir()
    with zipfile.ZipFile(details["source_zip"]) as archive:
        entries = _check_archive_paths(archive)
    source_root = _extract_source(
        details["source_zip"], entries, details["root_name"], source_dir
    )
    target_dir = output / "clean-target"
    target_dir.mkdir()
    rebuilt = run_offline_build(source_root, target_dir)
    if executable_version(rebuilt) != details["title"]:
        raise ValueError("rebuilt EXE version does not match the source verification record")
    rebuilt_sha = sha256_file(rebuilt)
    if rebuilt_sha != candidate_sha:
        raise ValueError("offline rebuilt EXE does not match the comparison EXE")
    if sha256_file(comparison_exe) != candidate_sha:
        raise ValueError("comparison EXE changed during the independent build")

    published_exe = output / "rebuilt-HarborDock.exe"
    shutil.copyfile(rebuilt, published_exe)
    if sha256_file(published_exe) != candidate_sha:
        raise ValueError("copied rebuilt EXE did not retain the verified bytes")
    report = {
        "passed": True,
        "verification_commit": details["verification_commit"],
        "product_source_commit": details["product_commit"],
        "distribution": details["distribution"],
        "version": details["title"],
        "source_zip_sha256": details["archive_sha256"],
        "verification_source_archive_sha256": details["proof_archive_sha256"],
        "distributed_exe_sha256": candidate_sha,
        "rebuilt_exe_sha256": rebuilt_sha,
        "version_matches": True,
        "binary_identical": True,
        "offline_build": True,
    }
    report_path = output / "rebuild-report.json"
    with report_path.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(report, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source_zip", type=Path)
    parser.add_argument("trusted_sha256", help="trusted outer SHA-256 of the source ZIP")
    parser.add_argument("verification_commit", help="expected full ZIP commit comment")
    parser.add_argument("comparison_exe", type=Path)
    parser.add_argument("new_output_directory", type=Path)
    args = parser.parse_args(argv)
    try:
        report = rebuild(
            args.source_zip,
            args.trusted_sha256,
            args.verification_commit,
            args.comparison_exe,
            args.new_output_directory,
        )
    except (ValueError, OSError, zipfile.BadZipFile, tomllib.TOMLDecodeError) as error:
        parser.exit(1, f"ERROR: {error}\n")
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
