"""Build and verify the pinned .45/.44 trial and complete source ZIPs."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import traceback
import zipfile

from config import (
    BASE_VERSION, BASE_FILES, BASE_TREE, CHECKS, COMMANDS, DOCK_CLASS, NEW_EXE_SHA,
    NEW_MENU_ID, NEW_VERIFIED_SHA, OLD_EXE_SHA, PRODUCT, ROLLBACK,
    SOURCE_FILES, SOURCE_NAME, SOURCE_TREE, TOOLS_NAME, TRIAL_MEMBERS,
    TRIAL_NAME, VERSION, VERSION_TEXT, digest, inventory, need,
    product_identity, sha, tree_digest, write_json,
)

HERE = Path(__file__).resolve().parent


def runner() -> bytes:
    text = (HERE / "Start-Trial.template.ps1").read_text("utf-8")
    values = {
        "BASE_VERSION": BASE_VERSION,
        "NEW_EXE_SHA": NEW_EXE_SHA,
        "OLD_EXE_SHA": OLD_EXE_SHA,
        "VERSION_TEXT": VERSION_TEXT,
    }
    for key, value in values.items():
        anchor = "@" + key + "@"
        need(text.count(anchor) == 1, "trial runner identity anchor mismatch: " + key)
        text = text.replace(anchor, value)
    need(not re.search(r"@[A-Z_]+@", text), "trial runner contains an unbound identity")
    return text.replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-8-sig")


def command_file(name: str) -> bytes:
    need(name in COMMANDS, "unregistered trial command")
    version, mode = COMMANDS[name]
    args = ["-Version", version, "-" + mode]
    invocation = " ".join(args)
    text = (
        "@echo off\r\n"
        "setlocal DisableDelayedExpansion\r\n"
        'powershell.exe -NoLogo -NoProfile -NonInteractive -File "%~dp0Start-Trial.ps1" '
        '-TrialDirectory "%~dp0." ' + invocation + "\r\n"
        "exit /b %ERRORLEVEL%\r\n"
    )
    return text.encode("ascii")


def members(product: Path, rollback: Path) -> dict[str, bytes]:
    proof = product_identity(product, rollback)
    evidence = {
        "schema": 1,
        "kind": "HarborDock-preview45-trial-identity",
        "version": VERSION,
        "version_text": VERSION_TEXT,
        "source_files": SOURCE_FILES,
        "source_tree": SOURCE_TREE,
        "product_manifest_sha256": proof["manifest_sha256"],
        "product_verified_sha256": NEW_VERIFIED_SHA,
        "product_exe_sha256": NEW_EXE_SHA,
        "rollback_version": BASE_VERSION,
        "rollback_files": BASE_FILES,
        "rollback_tree": BASE_TREE,
        "rollback_exe_sha256": OLD_EXE_SHA,
        "cumulative_passed_stages": len(proof["stages"]),
        "pending_qualifications": proof.get("pending_qualifications", []),
        "release_qualification": False,
    }
    readme = (
        "HarborDock preview45 / preview44 paired development trial\r\n\r\n"
        "Extract the complete ZIP before launching a command. Start-45.cmd opens the preview45 Dock; "
        "Rollback-44.cmd opens the pinned preview44 Dock. Close the Dock to return naturally to the command prompt.\r\n"
        "Legacy-44.cmd and Legacy-45.cmd open the version's specified-directory organizer using the package profile. "
        "Desktop-45.cmd opens the preview45 desktop collections with two independent collection windows and controlled "
        "User/Public source directories inside the package profile.\r\n"
        "Version-44.cmd and Version-45.cmd print the executable identity after checking the pinned executable hash. "
        "Each trial keeps its application data below profile/.\r\n"
        "The preview45 source archive contains 1,024 frozen source files only. Run the standalone rebuild_source.py "
        "to validate/extract it to a new source-only directory.\r\n"
        "The package does not qualify a release. Public publishing, real platform registration, installer protocol "
        "handoff, and HTTP Date calibration retain their separately recorded states.\r\n"
    )
    result = {
        "44/HarborDock.exe": (rollback / "HarborDock.exe").read_bytes(),
        "45/HarborDock.exe": (product / "HarborDock.exe").read_bytes(),
        "Start-Trial.ps1": runner(),
        "README.txt": readme.encode("utf-8-sig"),
        "evidence.json": (json.dumps(evidence, ensure_ascii=False, indent=2) + "\n").encode("utf-8"),
        **{f"profile/{name}/.keep": b"" for name in ("local", "roaming", "home", "common", "temp")},
        **{name: command_file(name) for name in COMMANDS},
    }
    result["SHA256SUMS"] = "".join(
        f"{digest(data)}  {name}\n" for name, data in sorted(result.items())
    ).encode("ascii")
    need(len(result) == TRIAL_MEMBERS,
         f"trial ZIP member count mismatch: expected {TRIAL_MEMBERS}, got {len(result)}")
    return result


def write_zip(files: dict[str, bytes], destination: Path, level: int = 9) -> None:
    need(not destination.exists(), "archive destination already exists: " + str(destination))
    with zipfile.ZipFile(destination, "x") as archive:
        for name, data in sorted(files.items()):
            info = zipfile.ZipInfo(name, (2026, 12, 13, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            archive.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED,
                             compresslevel=level)


def source_archive(product: Path, destination: Path, *, existing: bool = False) -> dict:
    product = product.resolve(strict=True)
    proof = json.loads((product / "verified.json").read_bytes())
    source = product / "source"
    rows = inventory(source)
    need(proof.get("passed") is True and len(rows) == proof["files"] == SOURCE_FILES
         and tree_digest(rows) == proof["tree"] == SOURCE_TREE,
         "frozen preview45 source tree changed")
    if not existing:
        write_zip({"HarborDesk/" + name: (source / name).read_bytes()
                   for name in rows}, destination, 9)
    with zipfile.ZipFile(destination) as archive:
        names = archive.namelist()
        need(len(names) == len(set(names)) == SOURCE_FILES,
             "source archive member count or uniqueness mismatch")
        archived = {name.removeprefix("HarborDesk/"): digest(archive.read(name))
                    for name in names}
        need(archived == rows, "source archive member bytes do not match frozen source")
    need(inventory(source) == rows, "source tree changed during archive verification")
    return {
        "schema": 1, "kind": "complete_preview45_source_archive",
        "version": VERSION_TEXT, "files": SOURCE_FILES, "tree": SOURCE_TREE,
        "zip_sha256": sha(destination), "zip_bytes": destination.stat().st_size,
        "source_preserved": True,
    }


def extract(archive_path: Path, root: Path, expected: dict[str, bytes]) -> None:
    root.mkdir(parents=True, exist_ok=False)
    with zipfile.ZipFile(archive_path) as archive:
        infos = archive.infolist()
        names = [info.filename for info in infos]
        need(len(names) == len(set(name.casefold() for name in names)) == len(expected)
             and set(names) == set(expected), "trial archive member set mismatch")
        for info in infos:
            name = PurePosixPath(info.filename)
            need(not name.is_absolute() and ".." not in name.parts
                 and name.as_posix() == info.filename and ":" not in info.filename
                 and "\\" not in info.filename and stat.S_ISREG(info.external_attr >> 16),
                 "unsafe trial archive member")
            data = archive.read(info)
            need(data == expected[info.filename], "trial archive member bytes mismatch")
            target = root.joinpath(*name.parts)
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as stream:
                stream.write(data)


def preserved_members(root: Path, expected: dict[str, bytes], *, gui: bool = False) -> int:
    actual = inventory(root)
    need(all(actual.get(name) == digest(data) for name, data in expected.items()),
         "original trial member bytes changed")
    extras = set(actual) - set(expected)
    if gui:
        need(all(name.startswith("profile/") for name in extras),
             "GUI trial wrote an unregistered file beside its profile")
    else:
        need(all(name.startswith("profile/") for name in extras),
             "trial check wrote an unregistered file beside its profile")
    return len(extras)


def ps_args(script: Path, root: Path, version: str, mode: str) -> list[str]:
    need(version in ("44", "45") and mode in
         ("VersionOnly", "Windowed", "Legacy", "Desktop", "ModelCheck", "RestartCheck"), "unregistered trial mode")
    return ["-NoLogo", "-NoProfile", "-NonInteractive", "-File", str(script),
            "-TrialDirectory", str(root), "-Version", version, "-" + mode]


def stream_text(streams) -> tuple[str, str]:
    values = []
    for stream in streams[1:]:
        stream.flush()
        values.append(Path(stream.name).read_bytes().decode("utf-8-sig", "replace").strip())
    return values[0], values[1]


def invoke(run, program: str, args: list[str], expected: str | None,
           *, timeout: int = 30, label: str) -> dict:
    process, streams = run.spawn(program, args)
    run.finish_expected(process.pid, expected=0 if expected is not None else None,
                        timeout=timeout)
    stdout, stderr = stream_text(streams)
    if expected is not None:
        need(stdout == expected and not stderr,
             f"trial output mismatch: {label}: stdout={stdout!r}, stderr={stderr!r}")
    else:
        need("unexpected_trial_executable" in stderr,
             f"tampered executable was not explicitly rejected: {label}: {stderr!r}")
    row = run.records[process.pid][1]
    row.update(label=label, stdout=stdout, stderr=stderr, expected_output=expected)
    return row


def cmd_args(name: str) -> list[str]:
    need(name in COMMANDS, "unregistered CMD entry point")
    return ["/d", "/c", name]


def cmd_executable() -> str:
    return shutil.which("cmd.exe") or str(Path(os.environ["SystemRoot"]) / "System32/cmd.exe")


def isolate_host_cache(run, root: Path) -> None:
    cache = root / "profile/temp/ps-module-analysis-cache"
    cache.parent.mkdir(parents=True, exist_ok=True)
    run.env["PSModuleAnalysisCachePath"] = str(cache)
    run.receipt["powershell_module_analysis_cache"] = str(cache)


def verify(archive_path: Path, expected: dict[str, bytes], out: Path) -> dict:
    from owned_controls import Run

    need(not out.exists() and out.parent.is_dir(), "package verification output must be new")
    out.mkdir()
    raw = {"schema": 1, "kind": "preview45_dual_host_cmd_and_tamper", "passed": False,
           "hosts": [], "zip_sha256": sha(archive_path), "members": len(expected),
           "current_sha256": NEW_EXE_SHA, "previous_sha256": OLD_EXE_SHA}
    try:
        for label, binary in (("WindowsPowerShell51", "powershell.exe"),
                              ("PowerShell7", "pwsh.exe")):
            host = shutil.which(binary)
            need(host is not None, "PowerShell host missing: " + binary)
            extracted = out / ("e" + str(len(raw["hosts"])))
            extract(archive_path, extracted, expected)
            row = {"host": label, "host_path": host, "extraction_root": str(extracted),
                   "direct_checks": [], "cmd_checks": [], "tamper_rejections": [],
                   "native": {}}
            raw["hosts"].append(row)
            with Run(out / ("job-" + label), out / ("observer-profile-" + label), row["native"]) as run:
                isolate_host_cache(run, extracted)
                run.env["HARBOR_TRIAL_QA_DIRECTORY"] = str(extracted)
                for version, wanted in (("44", BASE_VERSION), ("45", VERSION_TEXT)):
                    observed = invoke(run, host, ps_args(extracted / "Start-Trial.ps1",
                                                         extracted, version, "VersionOnly"),
                                      wanted, label="direct-version-" + version)
                    row["direct_checks"].append({"version": version, "process": observed})
                for version in ("44", "45"):
                    observed = invoke(run, host, ps_args(extracted / "Start-Trial.ps1", extracted,
                                      version, "ModelCheck"), CHECKS["ModelCheck"], label="direct-model-" + version)
                    row["direct_checks"].append({"version": version, "mode": "ModelCheck", "process": observed})
                observed = invoke(run, host, ps_args(extracted / "Start-Trial.ps1", extracted,
                                  "45", "RestartCheck"), CHECKS["RestartCheck"], label="direct-restart-45", timeout=65)
                row["direct_checks"].append({"version": "45", "mode": "RestartCheck", "process": observed})
                for name, (version, mode) in COMMANDS.items():
                    if mode in ("VersionOnly", "ModelCheck", "RestartCheck"):
                        observed = invoke(run, cmd_executable(), cmd_args(name),
                                          CHECKS[version if mode == "VersionOnly" else mode],
                                          timeout=65 if mode == "RestartCheck" else 30, label="cmd-" + name)
                        row["cmd_checks"].append({"name": name, "process": observed})

                for version, archive_member, expected_hash in (
                    ("44", "44/HarborDock.exe", OLD_EXE_SHA),
                    ("45", "45/HarborDock.exe", NEW_EXE_SHA),
                ):
                    executable = extracted / archive_member
                    original = executable.read_bytes()
                    need(digest(original) == expected_hash, "extracted executable identity mismatch")
                    executable.write_bytes(b"preview45 owned trial tamper fixture\n")
                    try:
                        for mode in ("VersionOnly", "Windowed", "Legacy", "Desktop", "ModelCheck", "RestartCheck"):
                            invoke(run, host, ps_args(extracted / "Start-Trial.ps1",
                                                      extracted, version, mode), None,
                                   label=f"direct-tamper-{version}-{mode}")
                            row["tamper_rejections"].append(
                                {"route": "direct", "version": version, "mode": mode})
                        for name, (target_version, _) in COMMANDS.items():
                            if target_version == version:
                                invoke(run, cmd_executable(), cmd_args(name), None,
                                       label=f"cmd-tamper-{name}")
                                row["tamper_rejections"].append(
                                    {"route": "cmd", "version": version, "name": name})
                    finally:
                        executable.write_bytes(original)
                        need(digest(executable.read_bytes()) == expected_hash,
                             "trial executable restoration failed after tamper check")
                run.finish()
            row["extra_profile_files"] = preserved_members(extracted, expected)
            row["passed"] = True
            print("完成发布宿主：" + label, flush=True)
            write_json(out / (label + "-native.json"), row["native"])
        raw["passed"] = all(row.get("passed") for row in raw["hosts"])
    except Exception as error:
        raw.update(error_type=type(error).__name__, error=str(error))
        (out / "failure.local.txt").write_text(traceback.format_exc(), encoding="utf-8")
    raw["passed"] = bool(raw["passed"] and len(raw["hosts"]) == 2
                          and all(row.get("passed") for row in raw["hosts"])
                          and [row["host"] for row in raw["hosts"]]
                          == ["WindowsPowerShell51", "PowerShell7"])
    raw.update(version=VERSION, rollback_version=BASE_VERSION,
               source_files=SOURCE_FILES, source_tree=SOURCE_TREE)
    write_json(out / "verified.json", raw)
    print(json.dumps({k: v for k, v in raw.items() if k != "hosts"}, ensure_ascii=False), flush=True)
    return raw


def main(product: Path, rollback: Path, downloads: Path, out: Path) -> dict:
    product = product.resolve(strict=True)
    rollback = rollback.resolve(strict=True)
    downloads = downloads.resolve(strict=True)
    out = out.resolve()
    need(not out.exists() and out.parent.is_dir(), "package result must be a new external directory")
    proof = product_identity(product, rollback)
    source_path = downloads / SOURCE_NAME
    source = source_archive(product, source_path, existing=source_path.exists())
    out.mkdir()
    write_json(out / "source-archive.json", source)
    expected = members(product, rollback)
    trial_path = downloads / TRIAL_NAME
    write_zip(expected, trial_path, 9)
    trial_summary = verify(trial_path, expected, out / "trial-verification")
    write_json(out / "verified.json", {"schema": 1, "kind": "preview45_package_build",
        "passed": trial_summary["passed"], "version": VERSION, "rollback_version": BASE_VERSION,
        "product_verified_sha256": sha(product / "verified.json"),
        "rollback_verified_sha256": sha(rollback / "verified.json"),
        "source_archive": source, "trial_zip": {"path": str(trial_path),
            "sha256": sha(trial_path), "bytes": trial_path.stat().st_size,
            "members": len(expected)}, "trial_verification": str(out / "trial-verification/verified.json"),
        "cumulative_passed_stages": len(proof["stages"]),
        "release_qualification": False})
    return json.loads((out / "verified.json").read_bytes())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "rollback", "downloads", "out"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    result = main(args.product, args.rollback, args.downloads, args.out)
    raise SystemExit(0 if result["passed"] else 1)
