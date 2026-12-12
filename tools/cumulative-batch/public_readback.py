"""Download a fixed, explicitly whitelisted Rust batch publication anonymously."""
from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess
import sys
import time
import tomllib
import urllib.request
import zipfile


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def save(path, value):
    with path.open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def git(worktree, *args):
    return subprocess.check_output(["git", "-C", str(worktree), *args], timeout=90)


def inventory(source):
    result = {}
    for path in source.rglob("*"):
        require(not path.is_symlink() and not getattr(path.lstat(), "st_file_attributes", 0) & 0x400,
                "Source link/reparse point")
        if path.is_file():
            result[path.relative_to(source).as_posix()] = digest(path.read_bytes())
    return result


def tree(rows):
    return digest(json.dumps(sorted(rows.items()), ensure_ascii=False, separators=(",", ":")).encode("utf8"))


def archive_members(raw, count):
    with zipfile.ZipFile(io.BytesIO(raw)) as archive:
        entries = archive.infolist()
        require(len(entries) == count and len({entry.filename.casefold() for entry in entries}) == count,
                "Unexpected/duplicate archive inventory")
        for entry in entries:
            name = PurePosixPath(entry.filename)
            require(not name.is_absolute() and name.as_posix() == entry.filename and ".." not in name.parts
                    and not any(char in entry.filename for char in ("\\", ":"))
                    and stat.S_ISREG(entry.external_attr >> 16), "Unexpected archive member")
        return {entry.filename: archive.read(entry) for entry in entries}


def artifact_names(current, previous, revision=1, rebuild_entry="rebuild_source.py"):
    require(type(current) is int and current > 0 and type(previous) is int and previous > 0
            and current != previous, "Distinct positive artifact versions required")
    require(type(revision) is int and 1 <= revision <= 99, "Explicit bounded archive revision required")
    require(isinstance(rebuild_entry, str) and re.fullmatch(r"rebuild_source(?:_[1-9][0-9]?)?\.py", rebuild_entry),
            "Explicit standalone rebuild basename required")
    return dict(trial=f"docs/downloads/HarborDock-preview{current}-{previous}-trial-{revision}.zip",
                source=f"docs/downloads/HarborDock-preview{current}-development-source-{revision}.zip",
                document=f"docs/validation/preview{current}.json", rebuild=f"tools/preview{current}/{rebuild_entry}")


def run(worktree, product, previous, commit, whitelist, out, archive_revision=1, rebuild_entry="rebuild_source.py"):
    worktree, product = worktree.resolve(strict=True), product.resolve(strict=True)
    require(re.fullmatch("[0-9a-f]{40}", commit), "Fixed full commit required")
    require(git(worktree, "rev-parse", commit).decode().strip() == commit, "Unknown fixed publication commit")
    out = out.resolve()
    require(not out.exists() and not any(out.is_relative_to(path) or path.is_relative_to(out)
                                        for path in (worktree, product)), "Fresh external output required")
    proof = json.loads((product / "verified.json").read_bytes())
    match = re.fullmatch(r"HarborDesk Dock 0\.6\.0-preview\.(\d+)", proof["version"])
    require(proof["passed"] and match and previous > 0, "Verified batch product required")
    current = int(match[1])
    source_before = inventory(product / "source")
    require(len(source_before) == proof["files"] and tree(source_before) == proof["tree"], "Frozen source mismatch")
    require(digest((product / "HarborDock.exe").read_bytes()) == proof["exe_sha256"], "Product bytes mismatch")
    modified_before, index_before = (git(worktree, "diff", *args) for args in (("--binary",), ("--cached", "--binary")))
    files = json.loads(whitelist.read_bytes())
    require(isinstance(files, list) and files and len(files) == len({name.casefold() for name in files}),
            "Explicit unique publication whitelist required")
    for name in files:
        path = PurePosixPath(name)
        require(not path.is_absolute() and path.as_posix() == name and ".." not in path.parts
                and not any(char in name for char in ("\\", ":")), "Invalid publication path")
    committed = git(worktree, "diff-tree", "--no-commit-id", "--name-only", "-r", commit).decode().splitlines()
    require(set(committed) == set(files), "Fixed commit differs from publication whitelist")
    expected = {name: git(worktree, "show", commit + ":" + name) for name in files}
    base_url = "https://raw.githubusercontent.com/gypg/HarborDesk/" + commit + "/"
    out.mkdir(parents=True)
    downloads = out / "downloaded"
    downloads.mkdir()
    save(out / "registration.json", dict(commit=commit, anonymous=True, base_url=base_url, files=files,
         source_files=proof["files"], source_tree=proof["tree"], whitelist_sha256=digest(whitelist.read_bytes()),
         tracked_diff_before_sha256=digest(modified_before), index_before_sha256=digest(index_before)))

    def fetch(name):
        attempts = []
        url = base_url + name
        for number in range(1, 4):
            started = time.monotonic()
            try:
                request = urllib.request.Request(url, headers={"User-Agent": "HarborDock-fixed-public-readback"})
                with urllib.request.urlopen(request, timeout=90) as response:
                    require(response.status == 200 and response.url == url, "Unexpected public response")
                    data = response.read(len(expected[name]) + 1)
                require(data == expected[name], "Public bytes differ from fixed Git blob: " + name)
                target = downloads / name
                target.parent.mkdir(parents=True, exist_ok=True)
                with target.open("xb") as stream:
                    stream.write(data)
                attempts.append(dict(attempt=number, passed=True, seconds=round(time.monotonic() - started, 3)))
                print("Read back " + name, flush=True)
                return dict(path=name, url=url, bytes=len(data), sha256=digest(data), fixed_git_blob_equal=True,
                            attempts=attempts)
            except Exception as error:
                attempts.append(dict(attempt=number, passed=False, error=type(error).__name__ + ": " + str(error)))
                if number == 3:
                    save(out / ("fetch-failure-" + digest(name.encode())[:12] + ".json"), dict(path=name, attempts=attempts))
                    raise
                time.sleep(number)
        raise AssertionError("unreachable")

    with ThreadPoolExecutor(max_workers=4) as pool:
        rows = list(pool.map(fetch, files))
    save(out / "downloads.json", rows)
    names = artifact_names(current, previous, archive_revision, rebuild_entry)
    trial_name, source_name, doc_name = (names[key] for key in ("trial", "source", "document"))
    require(all(name in expected for name in (trial_name, source_name, doc_name)), "Published batch artifacts required")
    trial_receipt = json.loads((product / "trial-verified.json").read_bytes())
    require(trial_receipt["passed"] and digest(expected[trial_name]) == trial_receipt["zip_sha256"], "Trial ZIP binding mismatch")
    members = archive_members(expected[trial_name], trial_receipt["members"])
    require(members[f"{current}/HarborDock.exe"] == (product / "HarborDock.exe").read_bytes(), "Current trial EXE mismatch")
    evidence = json.loads(members["evidence.json"])
    require(evidence["source_tree"] == proof["tree"] and evidence["source_files"] == proof["files"]
            and evidence["product_verification_sha256"] == digest((product / "verified.json").read_bytes())
            and digest(members[f"{previous}/HarborDock.exe"]) == evidence["rollback_sha256"], "Paired source/product binding mismatch")
    sums = {}
    for line in members["SHA256SUMS"].decode("utf8").splitlines():
        value, name = line.split("  ", 1)
        require(name not in sums, "Duplicate trial checksum")
        sums[name] = value
    require(sums == {name: digest(data) for name, data in members.items() if name != "SHA256SUMS"}, "Trial checksum mismatch")
    source_members = archive_members(expected[source_name], proof["files"])
    require(all(name.startswith("HarborDesk/") for name in source_members), "Source archive root mismatch")
    require({name.removeprefix("HarborDesk/"): digest(data) for name, data in source_members.items()} == source_before,
            "Public source member bytes mismatch")
    rebuild = downloads / names["rebuild"]
    require(rebuild.is_file(), "Downloaded standalone rebuild entry required")
    rebuilt = out / "rebuilt-source-only"
    with (out / "source-only.log").open("xb") as log:
        execution = subprocess.run([sys.executable, "-B", "-X", "utf8", str(rebuild), str(downloads / source_name),
                                    str(rebuilt), "--source-only"], stdout=log, stderr=subprocess.STDOUT, timeout=120,
                                    creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0)
    require(execution.returncode == 0 and inventory(rebuilt / "HarborDesk") == source_before,
            "Downloaded standalone source-only entry failed")
    workspace = tomllib.loads((rebuilt / "HarborDesk/Cargo.toml").read_text("utf8"))["workspace"]["members"]
    require(all("*" not in name and (rebuilt / "HarborDesk" / name / "Cargo.toml").is_file() for name in workspace),
            "Unexpanded Rust workspace member")
    rust_files = sum(path.is_file() for path in (rebuilt / "HarborDesk/crates").rglob("*.rs"))
    public_doc = json.loads(expected[doc_name])
    require(public_doc["passed"] and public_doc["release_qualification"] is False, "Public core scope mismatch")
    require(inventory(product / "source") == source_before and git(worktree, "diff", "--binary") == modified_before
            and git(worktree, "diff", "--cached", "--binary") == index_before, "Protected local state changed")
    result = dict(schema=1, kind="fixed_anonymous_rust_batch_public_readback", passed=True, version=proof["version"],
        commit=commit, fixed_public_base_url=base_url, anonymous=True, downloaded_blobs=len(rows), downloads=rows,
        all_fixed_git_blobs_equal=True, trial_members=len(members), source_files=proof["files"], source_tree_sha256=proof["tree"],
        archives={name: dict(bytes=len(expected[name]), sha256=digest(expected[name])) for name in (trial_name, source_name)},
        trial_checksums_passed=True, source_member_bytes_equal=True, rust_workspace_crates=len(workspace), rust_source_files=rust_files,
        downloaded_source_only_entry=dict(passed=True, executed=True, compiled=False,
            log_sha256=digest((out / "source-only.log").read_bytes())),
        original_frozen_source_preserved=True, unrelated_tracked_changes_and_index_preserved=True,
        archive_revision=archive_revision, downloaded_rebuild_entry=names["rebuild"],
        existing_local_workspace=proof["stages"]["workspace"], verification_scope=proof["verification_scope"],
        pending_qualifications=proof["pending_qualifications"], release_qualification=False)
    if "functional_parity_remaining" in proof:
        result["functional_parity_remaining"] = proof["functional_parity_remaining"]
    save(out / "public-receipt.json", result)
    print(json.dumps({name: result[name] for name in ("passed", "downloaded_blobs", "trial_members", "source_files",
                                                    "rust_workspace_crates", "rust_source_files")}, ensure_ascii=False), flush=True)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("worktree", "product", "whitelist", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--previous", type=int, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--archive-revision", type=int, default=1)
    parser.add_argument("--rebuild-entry", default="rebuild_source.py")
    options = parser.parse_args()
    run(options.worktree, options.product, options.previous, options.commit, options.whitelist, options.out,
        options.archive_revision, options.rebuild_entry)
