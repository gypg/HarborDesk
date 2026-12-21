"""Fixed, offline .31 -> .32 source replay and isolated native qualification.

Run --help for commands. Inputs are read-only; every output directory is new.
Only an explicit --read-only-probe queries the current desktop's public Shell API.
"""
from __future__ import annotations

import argparse
import base64
import ctypes
import datetime as dt
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import platform
import re
import shutil
import stat
import subprocess
import sys
import zipfile
import zlib

HERE = Path(__file__).resolve().parent
BASE_EXE = "e027d97515fb4c110a069b633f5d906ef6dfa3d99d51c34ba4fe19cfb22bfb0e"
BASE_ZIP = "566cff7d191a6548a5c5b8b184f70a8fe4530c95a9b0423b764604c3e7d9a524"
TARGET_ZIP = "6825df6ba17d12171639e6c618594d1b78d465cd1dbcd4aa21a3bea8de1394be"
PATCH_SHA = "b5131dd7d4987a20c02263901bfc83e30e04f97356510740a112df37c19c6399"
FROZEN_PATCH_SHA = "3a683eb1e2a6eeffaf36d3a621a62ae184e3f67dd3e56517c5d8d21767d7a88d"
PORTABLE_FILES = frozenset({
    "tools/desktop-icons-integrated/README.md", "crates/desktop-icon-visibility/README.md",
    "docs/validation/preview-18.json", "docs/validation/preview-19.json",
    "tools/test_preview25_evidence.py", "crates/dock-startup/README.md",
    "crates/wallpaper-core/README.md", "crates/wallpaper-core/src/tests.rs",
})
CHANGED = frozenset({"Cargo.toml", "Cargo.lock", "crates/dock-preview/Cargo.toml",
                     "crates/dock-preview/src/main.rs", "crates/dock-preview/src/actions.rs",
                     "crates/dock-preview/src/window.rs"})
PREFIX = "HarborDesk/"
MAX_JSON = 4 * 1024 * 1024


def require(value, reason):
    if not value:
        raise ValueError(reason)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def file_sha(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def relative(value):
    require(isinstance(value, str) and value and "\\" not in value and ":" not in value
            and "\0" not in value, "invalid_relative_path")
    parts = PurePosixPath(value)
    require(not parts.is_absolute() and all(p not in ("", ".", "..") for p in value.split("/")),
            "invalid_relative_path")
    return value


def unique_pairs(pairs):
    value = {}
    for key, item in pairs:
        require(key not in value, "duplicate_json_key")
        value[key] = item
    return value


def read_json(path):
    with Path(path).open("rb") as stream:
        raw = stream.read(MAX_JSON + 1)
    require(len(raw) <= MAX_JSON, "json_size_limit")
    return json.loads(raw.decode("utf-8-sig"), object_pairs_hook=unique_pairs)


def write_json(path, value):
    with Path(path).open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def tree_digest(files):
    """SHA256(sorted UTF8 path NUL decimal-size NUL hex-sha256 LF)."""
    return sha(b"".join((f"{v['path']}\0{v['bytes']}\0{v['sha256']}\n").encode("utf8")
                        for v in sorted(files, key=lambda f: f["path"])))


def replay_digest(files):
    """Same path/hash JSON algorithm as tools/development-replay; sizes excluded."""
    return sha(json.dumps(sorted((v["path"], v["sha256"]) for v in files),
                          ensure_ascii=False, separators=(",", ":")).encode("utf8"))


def portable_policy():
    policy = read_json(HERE / "portable-policy.json")
    require(policy["mode"] == "portable" and policy["runtime_source_changes"] == 0
            and {v["path"] for v in policy["changes"]} == PORTABLE_FILES,
            "portable_policy_file_scope_changed")
    return policy


def index_manifest(value):
    files, folded = {}, set()
    for item in value["files"]:
        name = relative(item["path"])
        require(name.casefold() not in folded, "duplicate_manifest_path")
        require(type(item["bytes"]) is int and 0 <= item["bytes"] <= 128 * 1024 * 1024,
                "manifest_size_limit")
        require(re.fullmatch("[0-9a-f]{64}", item["sha256"]) is not None, "manifest_hash_invalid")
        folded.add(name.casefold())
        files[name] = item
    require(value["tree_sha256"] == tree_digest(files.values()), "manifest_tree_digest_mismatch")
    return files


def safe_files(root):
    root = Path(root)
    require(root.is_dir(), "source_tree_missing")
    require(not (root.lstat().st_file_attributes & 0x400) if hasattr(root.lstat(), "st_file_attributes")
            else not root.is_symlink(), "source_root_reparse_point")
    found = {}
    for directory, directories, files in os.walk(root, followlinks=False):
        for leaf in [*directories, *files]:
            path = Path(directory) / leaf
            info = path.lstat()
            require(not stat.S_ISLNK(info.st_mode) and not (getattr(info, "st_file_attributes", 0) & 0x400),
                    "source_reparse_point_refused")
            require(stat.S_ISDIR(info.st_mode) or stat.S_ISREG(info.st_mode), "source_special_file_refused")
            if stat.S_ISREG(info.st_mode):
                name = relative(path.relative_to(root).as_posix())
                require(name.casefold() not in found, "source_case_collision")
                found[name.casefold()] = (name, path)
    return {name: path for name, path in found.values()}


def normalize_to_expected(raw, expected, allow_eol):
    if len(raw) == expected["bytes"] and sha(raw) == expected["sha256"]:
        return raw, None
    require(allow_eol and expected.get("utf8_text") is True and b"\0" not in raw,
            "source_file_hash_mismatch:" + expected["path"])
    raw.decode("utf8", errors="strict")
    lf = raw.replace(b"\r\n", b"\n")
    for name, candidate in (("CRLF_to_LF", lf), ("LF_to_CRLF", lf.replace(b"\n", b"\r\n"))):
        if len(candidate) == expected["bytes"] and sha(candidate) == expected["sha256"]:
            return candidate, dict(path=expected["path"], policy=name, before_sha256=sha(raw),
                                  after_sha256=sha(candidate), before_bytes=len(raw), after_bytes=len(candidate))
    raise ValueError("eol_only_normalization_cannot_match:" + expected["path"])


def validate_tree(root, manifest, *, allow_eol=False):
    expected = index_manifest(manifest)
    actual = safe_files(root)
    require(set(actual) == set(expected), "complete_source_file_set_mismatch")
    before, normalized = [], []
    for name in sorted(expected):
        raw = actual[name].read_bytes()
        before.append(dict(path=name, bytes=len(raw), sha256=sha(raw)))
        _, change = normalize_to_expected(raw, expected[name], allow_eol)
        if change:
            normalized.append(change)
    return dict(files=before, tree_sha256=tree_digest(before),
                canonical_tree_sha256=manifest["tree_sha256"], eol_normalizations=normalized)


def validate_package():
    contract = read_json(HERE / "contract.json")
    require(contract["schema"] == 1 and contract["baseline_exe_sha256"] == BASE_EXE
            and contract["baseline_zip_sha256"] == BASE_ZIP
            and contract["target_zip_sha256"] == TARGET_ZIP
            and contract["patch_sha256"] == PATCH_SHA
            and contract["mode"] == "portable"
            and contract["frozen_patch_sha256"] == FROZEN_PATCH_SHA, "fixed_pair_contract_changed")
    for entry in contract["payload"]:
        name = relative(entry["path"])
        require(file_sha(HERE / name) == entry["sha256"], "public_payload_hash_mismatch:" + name)
    sums = (HERE / "SHA256SUMS").read_text(encoding="utf8").splitlines()
    seen = set()
    for line in sums:
        digest, name = line.split("  ", 1)
        relative(name)
        require(name not in seen and re.fullmatch("[0-9a-f]{64}", digest), "carrier_checksum_format")
        require(file_sha(HERE / name) == digest, "public_carrier_changed:" + name)
        seen.add(name)
    require({p.relative_to(HERE).as_posix() for p in HERE.rglob("*") if p.is_file()
             and "__pycache__" not in p.parts and p.name != "SHA256SUMS"} == seen,
            "public_carrier_file_set_changed")
    baseline, target = read_json(HERE / "baseline31-manifest.json"), read_json(HERE / "target32-manifest.json")
    require(len(index_manifest(baseline)) == 836 and len(index_manifest(target)) == 855,
            "fixed_tree_file_count_changed")
    require(file_sha(HERE / "icon32.patch") == PATCH_SHA, "patch_changed")
    frozen = index_manifest(read_json(HERE / "frozen32-manifest.json"))
    public = index_manifest(target)
    policy = portable_policy()
    require(set(frozen) == set(public), "portable_file_set_changed")
    differences = {name for name in frozen if frozen[name]["sha256"] != public[name]["sha256"]}
    require(differences == PORTABLE_FILES, "portable_nonproduct_difference_scope_changed")
    for item in policy["changes"]:
        require(frozen[item["path"]]["sha256"] == item["frozen_sha256"]
                and public[item["path"]]["sha256"] == item["portable_sha256"],
                "portable_policy_hash_changed")
    return contract, baseline, target


def git_environment():
    env = dict(os.environ)
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    return env


def command(argv, cwd, log, *, timeout=None, env=None):
    started = dt.datetime.now().astimezone().isoformat()
    with Path(log).open("xb") as stream:
        result = subprocess.run([str(a) for a in argv], cwd=cwd, stdout=stream, stderr=subprocess.STDOUT,
                                timeout=timeout, check=False, env=env)
    item = dict(argv=[str(a) for a in argv], cwd=str(cwd), started=started,
                exit_code=result.returncode, log=str(log), log_sha256=file_sha(log))
    require(result.returncode == 0, "command_failed:" + str(log))
    return item


def recreate_zip(source, metadata, output):
    require(not Path(output).exists(), "archive_output_must_be_new")
    with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
        archive.comment = base64.b64decode(metadata["comment_b64"])
        for entry in metadata["entries"]:
            name = entry["filename"]
            require(name.startswith(PREFIX), "archive_prefix_changed")
            path = Path(source) / relative(name[len(PREFIX):])
            info = zipfile.ZipInfo(name, tuple(entry["date_time"]))
            for field in ("compress_type", "create_system", "create_version", "extract_version",
                          "reserved", "volume", "internal_attr", "external_attr"):
                setattr(info, field, entry[field])
            info.comment = base64.b64decode(entry["comment_b64"])
            info.extra = base64.b64decode(entry["extra_b64"])
            info.file_size = path.stat().st_size
            # Match ZipFile.write exactly: zlib-ng can produce different bytes
            # when an entire file is passed in a single writestr call.
            info._compresslevel = 6
            with path.open("rb") as src, archive.open(info, "w") as dest:
                shutil.copyfileobj(src, dest, 8 * 1024)
    with zipfile.ZipFile(output) as archive:
        require(archive.testzip() is None, "rebuilt_archive_crc_failed")
    return file_sha(output)


def prepare(baseline_tree, out, *, reference_zip=None, allow_eol=False):
    contract, baseline, target = validate_package()
    base = Path(baseline_tree).resolve(strict=True)
    out = Path(out).resolve()
    require(not out.exists() and not out.is_relative_to(base), "output_must_be_new_and_outside_input")
    if reference_zip is not None:
        reference_zip = Path(reference_zip).resolve(strict=True)
        require(file_sha(reference_zip) == TARGET_ZIP, "reference32_zip_changed")
    before = validate_tree(base, baseline, allow_eol=allow_eol)
    out.mkdir(parents=True)
    write_json(out / "baseline31-before.json", before)
    source = out / "source"
    source.mkdir()
    index = index_manifest(baseline)
    for name, file in safe_files(base).items():
        data, _ = normalize_to_expected(file.read_bytes(), index[name], allow_eol)
        dest = source / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open("xb") as stream:
            stream.write(data)
    commands = []
    for flags, log in ((["--check"], "patch-check.log"), ([], "patch-apply.log")):
        commands.append(command(["git", "apply", "--no-index", *flags, HERE / "icon32.patch"],
                                source, out / log, env=git_environment()))
    for name in contract["archive_extras"]:
        dest = source / name
        require(not dest.exists(), "archive_extra_overwrites_product")
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open("xb") as stream:
            stream.write((HERE / "archive-extras" / name).read_bytes())
    policy = portable_policy()
    for item in policy["changes"]:
        dest = source / item["path"]
        raw = (HERE / "portable-overrides" / item["path"]).read_bytes()
        require(sha(raw) == item["portable_sha256"], "portable_override_changed")
        dest.write_bytes(raw)
    after = validate_tree(source, target)
    write_json(out / "target32-after.json", after)
    protected = []
    expected = index_manifest(target)
    for name, item in index.items():
        if name not in CHANGED and name not in PORTABLE_FILES:
            require(item["sha256"] == expected[name]["sha256"], "unrelated_baseline_change:" + name)
            protected.append(dict(path=name, before_sha256=item["sha256"], after_sha256=expected[name]["sha256"]))
    require(len(protected) == 824, "protected_source_count_changed")
    write_json(out / "protected-sources.json", dict(files=protected, count=len(protected), all_bytes_match=True))
    metadata = read_json(HERE / "archive-metadata.json")
    archive = out / "desktop-icons-integrated-source.zip"
    digest = recreate_zip(source, metadata, archive)
    require(digest == contract["portable_zip_sha256"], "archive_bytes_differ_check_python_zlib_version")
    literal_match = None
    if reference_zip is not None:
        with zipfile.ZipFile(reference_zip) as original:
            literal_files = {i.filename[len(PREFIX):]: original.read(i)
                             for i in original.infolist() if not i.is_dir()}
        require(set(literal_files) == set(expected), "frozen_reference_file_set_changed")
        literal_match = all((source / name).read_bytes() == raw
                            for name, raw in literal_files.items() if name not in PORTABLE_FILES)
        require(literal_match, "frozen_reference_product_bytes_differ")
    unchanged = validate_tree(base, baseline, allow_eol=allow_eol)
    require(unchanged == before, "input_tree_modified")
    frozen_manifest = read_json(HERE / "frozen32-manifest.json")
    equivalence = dict(schema=1, mode="portable", changed_files=policy["changes"],
                       complete_files=855, all_other_files_byte_identical=847,
                       runtime_source_changes=0, frozen_inventory_digest=frozen_manifest["tree_sha256"],
                       frozen_replay_digest=replay_digest(frozen_manifest["files"]),
                       portable_inventory_digest=target["tree_sha256"],
                       portable_replay_digest=replay_digest(target["files"]))
    write_json(out / "portable-equivalence.json", equivalence)
    value = dict(schema=1, kind="portable_public_source_replay_31_to_32", released=False,
                 created=dt.datetime.now().astimezone().isoformat(), baseline_tree=str(base),
                 baseline_version="0.6.0-preview.31", target_version="0.6.0-preview.32",
                 baseline_tree_sha256=baseline["tree_sha256"], input_tree_sha256=before["tree_sha256"],
                 target_tree_sha256=target["tree_sha256"], baseline_files=836, target_files=855,
                 protected_source_files=824, input_tree_unchanged=True, mode="portable",
                 eol_normalizations=before["eol_normalizations"], source=str(source),
                 rebuilt_zip=str(archive), rebuilt_zip_sha256=digest,
                 reference_zip=str(reference_zip) if reference_zip else None,
                 frozen_zip_sha256=TARGET_ZIP, frozen_product_file_bytes_equal=literal_match,
                 non_product_changed_files=8, portable_replay_digest=replay_digest(target["files"]),
                 patch_sha256=PATCH_SHA, commands=commands,
                 carrier_sha256=file_sha(HERE / "SHA256SUMS"), script_sha256=file_sha(__file__),
                 python=sys.version, zlib=zlib.ZLIB_RUNTIME_VERSION, passed=True)
    write_json(out / "prepared.json", value)
    return value


def qualify(out, previous, *, jobs=2, read_only_probe=False):
    require(os.name == "nt", "native_qualification_requires_windows")
    contract, baseline, target = validate_package()
    out, previous = Path(out).resolve(strict=True), Path(previous).resolve(strict=True)
    require(file_sha(previous) == BASE_EXE, "previous_must_be_exact_frozen31_exe")
    prepared = read_json(out / "prepared.json")
    require(prepared["passed"] is True and prepared["rebuilt_zip_sha256"] == contract["portable_zip_sha256"],
            "completed_exact_source_replay_required")
    source = out / "source"
    validate_tree(source, target)
    require(file_sha(out / "desktop-icons-integrated-source.zip") == contract["portable_zip_sha256"], "rebuilt_archive_changed")
    target_dir = out / "target"
    require(not target_dir.exists() and not (out / "qualification.json").exists(), "qualification_output_must_be_new")
    require(1 <= jobs <= 4, "jobs_range_1_to_4")
    commands, frozen = [], {str(previous): file_sha(previous)}
    versions = {}
    for name, argv in (("rustc", ["rustc", "--version"]), ("cargo", ["cargo", "--version"]),
                       ("git", ["git", "--version"])):
        result = subprocess.run(argv, capture_output=True, check=True, timeout=15)
        versions[name] = result.stdout.decode("utf8").strip()
    common = ["--locked", "--offline", "-j", str(jobs), "--target-dir", str(target_dir)]
    packages = ["-p", "harbor-dock-preview", "-p", "harbor-desktop-icon-visibility"]
    bins = ["--bin", "HarborDock", "--bin", "desktop-icons-manager"]
    commands.append(command(["cargo", "build", *packages, *bins, *common], source, out / "build-normal.log"))
    normal = out / "normal-bin"
    normal.mkdir()
    for name in ("HarborDock.exe", "desktop-icons-manager.exe"):
        shutil.copyfile(target_dir / "debug" / name, normal / name)
        frozen[str(normal / name)] = file_sha(normal / name)
    commands.append(command(["cargo", "build", *packages, *bins, "--features",
                             "harbor-dock-preview/desktop-icons-qa,harbor-desktop-icon-visibility/qa-fixture",
                             *common], source, out / "build-fixture.log"))
    fixture = out / "fixture-bin"
    fixture.mkdir()
    for src, dest in (("HarborDock.exe", "HarborDock.exe"), ("desktop-icons-manager.exe", "desktop-icons-fixture.exe")):
        shutil.copyfile(target_dir / "debug" / src, fixture / dest)
        frozen[str(fixture / dest)] = file_sha(fixture / dest)
    commands.append(command(["cargo", "test", *packages, *common], source, out / "rust-tests.log"))
    commands.append(command([sys.executable, "-B", "-X", "utf8", HERE / "test_replay.py", "-v"],
                            HERE, out / "replay-tests.log", timeout=90))
    commands.append(command([sys.executable, "-B", "-X", "utf8", HERE / "native_check.py", "--source", source,
                             "--exe", normal / "HarborDock.exe", "--fixture-exe", fixture / "HarborDock.exe",
                             "--module-fixture-exe", fixture / "desktop-icons-fixture.exe", "--previous", previous,
                             "--support-root", HERE / "qa-support", "--out", out / "native-check",
                             ], HERE, out / "native-command.log", timeout=600))
    native = read_json(out / "native-check/result.json")
    require(native["passed"] is True and native["completed_scenarios"] == native["required_scenarios"] == 21
            and native["baseline_sha256"] == BASE_EXE and native["version"] == "0.6.0-preview.32"
            and native["real_shell_writes"] == 0 and native["global_input_sent"] is False
            and native["physical_desktop_activated"] is False, "exact_native_pair_not_qualified")
    require(all(case["owned_job_empty"] and case["windows_closed"] for case in native["scenarios"].values()),
            "native_owned_resources_retained")
    probe = None
    if read_only_probe:
        commands.append(command([sys.executable, "-B", "-X", "utf8", HERE / "qa-support/probe.py",
                                 normal / "desktop-icons-manager.exe", "--out", out / "readonly-probe.json"],
                                HERE, out / "readonly-probe.log", timeout=60))
        probe = read_json(out / "readonly-probe.json")
        require(probe["completed"] and probe["real_shell_writes"] == 0 and probe["foreground_unchanged"]
                and probe["input_desktop_unchanged"], "read_only_probe_incomplete")
    after = validate_tree(source, target)
    write_json(out / "target32-after-build.json", after)
    require(validate_tree(prepared["baseline_tree"], baseline, allow_eol=bool(prepared["eol_normalizations"]))
            == read_json(out / "baseline31-before.json"), "baseline_input_changed_during_build")
    require(all(file_sha(Path(name)) == digest for name, digest in frozen.items()), "qualified_binary_changed")
    rust = (out / "rust-tests.log").read_text(encoding="utf-8-sig")
    counts = re.findall(r"test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;", rust)
    require(counts and sum(int(a) for a, _, _ in counts) == 80 and all(int(b) == 0 for _, b, _ in counts),
            "expected_rust_results_missing")
    report = dict(schema=1, kind="public_source_replay_development_native_32_31", released=False,
                  completed=dt.datetime.now().astimezone().isoformat(), passed=True,
                  status="REQUIRED_NATIVE_PASS_OPTIONAL_ACCESSIBILITY_PARTIAL"
                         if native["optional_accessibility"]["status"] == "partial" else "REQUIRED_NATIVE_PASS",
                  version="0.6.0-preview.32", baseline_version="0.6.0-preview.31", baseline_exe_sha256=BASE_EXE,
                  binaries=frozen, carrier_sha256=file_sha(HERE / "SHA256SUMS"),
                  source_zip_sha256=contract["portable_zip_sha256"], frozen_zip_sha256=TARGET_ZIP,
                  target_tree_sha256=target["tree_sha256"], portable_replay_digest=replay_digest(target["files"]),
                  mode="portable", non_product_changed_files=8, runtime_source_changes=0,
                  source_files=855, protected_sources=824, source_bytes_unchanged_after_build=True,
                  baseline_input_unchanged=True, native_passed=21, native_total=21,
                  native_report_sha256=file_sha(out / "native-check/result.json"),
                  native_driver=read_json(out / "native-check/driver.json"),
                  optional_accessibility=native["optional_accessibility"], real_shell_writes=0,
                  real_mutation_recovery="pending_dedicated_test_account",
                  physical_foreground_unchanged=native["foreground_unchanged"],
                  all_required_jobs_empty=True, all_required_windows_closed=True,
                  readonly_probe_completed=probe["completed"] if probe else None,
                  rust_passed=80, rust_ignored=sum(int(c) for _, _, c in counts),
                  commands=commands, toolchain=versions, platform=platform.platform(),
                  python=sys.version, zlib=zlib.ZLIB_RUNTIME_VERSION)
    write_json(out / "qualification.json", report)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    prep = commands.add_parser("prepare", help="Validate all 836 baseline files, apply patch, rebuild the exact 855-file ZIP")
    prep.add_argument("--baseline-tree", required=True, type=Path)
    prep.add_argument("--out", required=True, type=Path)
    prep.add_argument("--reference-zip", type=Path)
    prep.add_argument("--normalize-line-endings", action="store_true",
                      help="Only normalize text in the new copy when the pinned original hash is recovered")
    check = commands.add_parser("verify", help="Read-only complete tree validation")
    check.add_argument("--tree", required=True, type=Path)
    check.add_argument("--stage", required=True, choices=("31", "32"))
    build = commands.add_parser("qualify", help="Offline normal/fixture builds, unit tests and private-desktop native regression")
    build.add_argument("--out", required=True, type=Path)
    build.add_argument("--previous", required=True, type=Path)
    build.add_argument("--jobs", type=int, default=2)
    build.add_argument("--read-only-probe", action="store_true")
    args = parser.parse_args()
    if args.command == "prepare":
        value = prepare(args.baseline_tree, args.out, reference_zip=args.reference_zip,
                        allow_eol=args.normalize_line_endings)
    elif args.command == "qualify":
        value = qualify(args.out, args.previous, jobs=args.jobs, read_only_probe=args.read_only_probe)
    else:
        _, baseline, target = validate_package()
        value = validate_tree(args.tree, baseline if args.stage == "31" else target)
    print(json.dumps(value, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
