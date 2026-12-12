"""Build a hash-pinned Rust batch over an immutable cumulative source snapshot."""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
TOOLS = HERE.parent
SPEC = importlib.util.spec_from_file_location("harbor_verified_preview36", TOOLS / "preview36/build.py")
SHARED = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SHARED)
require = SHARED.require
inventory = SHARED.inventory
tree_digest = SHARED.tree_digest
sha = SHARED.sha
run = SHARED.run
summarize = SHARED.summarize
public_audit = SHARED.public_audit
passed = SHARED.passed


def json_new(path, value):
    with path.open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def atomic_bytes(path, data, expected_before):
    current = path.read_bytes() if path.is_file() else None
    require(current == expected_before, "Concurrent file change: " + str(path))
    if current == data:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(prefix="." + path.name + ".", suffix=".batch-new",
                                         dir=path.parent, delete=False) as stream:
            temporary = Path(stream.name)
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        require((path.read_bytes() if path.is_file() else None) == expected_before,
                "Concurrent file change before replace: " + str(path))
        os.replace(temporary, path)
        temporary = None
    finally:
        if temporary is not None and temporary.exists():
            temporary.unlink()


def valid_path(name):
    require(isinstance(name, str) and name and "\\" not in name and ":" not in name,
            "Invalid whitelist member")
    path = PurePosixPath(name)
    require(not path.is_absolute() and path.as_posix() == name and ".." not in path.parts,
            "Invalid whitelist path")
    return name


def qualification_summary(plan):
    scope = plan.get("verification_scope", "core_development")
    require(scope == "core_development", "This builder verifies core development batches")
    gaps = plan.get("pending_qualifications", [])
    require(isinstance(gaps, list), "Qualification gaps must be an explicit array")
    names = set()
    stages = {stage["name"] for stage in plan["stages"]}
    for gap in gaps:
        name = gap["id"]
        require(re.fullmatch(r"[a-z][a-z0-9-]{1,60}", name) and name not in names,
                "Unique qualification gap required")
        names.add(name)
        require(name not in stages, "Pending qualification cannot be a passing build stage")
        require(gap["status"] in ("pending_execution_conditions", "not_measured"),
                "Qualification gap must remain pending")
        require(isinstance(gap["condition"], str) and gap["condition"].strip(),
                "Specific missing qualification condition required")
        evidence = gap["evidence"]
        require(isinstance(evidence, list) and evidence, "Qualification evidence required")
        for row in evidence:
            require(isinstance(row["label"], str) and row["label"].strip()
                    and re.fullmatch("[0-9a-f]{64}", row["sha256"]), "Pinned qualification evidence required")
    result = dict(verification_scope=scope, pending_qualifications=gaps, release_qualification=False)
    if "functional_parity_remaining" in plan:
        remaining = plan["functional_parity_remaining"]
        require(isinstance(remaining, list) and all(isinstance(item, str) and item.strip() for item in remaining),
                "Specific remaining functional parity required")
        result["functional_parity_remaining"] = remaining
    return result


def validate(plan):
    require(plan["schema"] == 1, "Unsupported batch manifest")
    for key in ("version", "base_version"):
        require(re.fullmatch(r"\d+\.\d+\.\d+-preview\.\d+", plan[key]), "Invalid " + key)
    require(plan["version"] != plan["base_version"], "Batch must have a new version")
    require(plan["base_files"] > 0 and re.fullmatch("[0-9a-f]{64}", plan["base_tree_sha256"]),
            "Pinned baseline required")
    allowed = [valid_path(prefix.rstrip("/")) + "/" for prefix in plan["allowed_prefixes"]]
    exact = [valid_path(name) for name in plan.get("allowed_files", [])]
    require((allowed or exact) and len({name.casefold() for name in allowed}) == len(allowed)
            and len({name.casefold() for name in exact}) == len(exact), "Explicit unique allowed paths required")
    require(plan["overlay"] and len({row["path"].casefold() for row in plan["overlay"]}) == len(plan["overlay"]),
            "Empty or duplicate whitelist")
    for row in plan["overlay"]:
        name = valid_path(row["path"])
        require(name in exact or any(name.startswith(prefix) for prefix in allowed), "Outside allowed prefix/file: " + name)
        require(row["before_sha256"] is None or re.fullmatch("[0-9a-f]{64}", row["before_sha256"]),
                "Invalid original hash")
        require(re.fullmatch("[0-9a-f]{64}", row["after_sha256"]), "Pinned replacement required")
        require(row["before_sha256"] != row["after_sha256"], "No-op whitelist entry")
    stages = plan["stages"]
    require(stages and len({s["name"].casefold() for s in stages}) == len(stages), "Unique stages required")
    for stage in stages:
        require(re.fullmatch("[a-z][a-z0-9-]{1,60}", stage["name"]), "Invalid stage name")
        require(stage["program"] in ("cargo", "product", "fixture", "python"), "Unknown stage program")
        require(1 <= stage["timeout_seconds"] <= 1800, "Bounded stage timeout required")
        if "idle_timeout_seconds" in stage:
            require(30 <= stage["idle_timeout_seconds"] <= stage["timeout_seconds"],
                    "Bounded stage idle timeout must fit its hard deadline")
        require(isinstance(stage["args"], list) and all(isinstance(arg, str) for arg in stage["args"]),
                "Argument array required")
        if stage["program"] == "cargo":
            require(stage["args"] and stage["args"][0] in ("build", "test"), "Cargo build/test stage required")
            require(not any(arg in ("--jobs", "--offline", "--locked") or arg.startswith("-j")
                            or arg.startswith("--jobs=") for arg in stage["args"]), "Jobs/locks are managed")
        if "tests" in stage:
            expect = stage["tests"]
            require(stage["program"] == "cargo" and stage["args"][0] == "test"
                    and expect["passed"] >= 0 and expect["ignored"] >= 0 and expect["targets"] > 0,
                    "Invalid expected test contract")
    require(any(stage["program"] == "product" for stage in stages), "Actual Rust product checks required")
    if "fixture_executable" in plan:
        require(isinstance(plan["fixture_executable"], str)
                and re.fullmatch(r"[a-z][a-z0-9-]*\.exe", plan["fixture_executable"]),
                "Fixture must be one explicit debug executable basename")
    product_only = plan.get("product_only_paths", [])
    require(isinstance(product_only, list) and len(set(product_only)) == len(product_only)
            and set(product_only).issubset({row["path"] for row in plan["overlay"]})
            and set(product_only).issubset({"Cargo.toml", "Cargo.lock", "crates/dock-preview/Cargo.toml",
                                           "crates/dock-preview/src/main.rs", "crates/dock-preview/src/actions.rs"}),
            "Product-only paths must be explicit reviewed product metadata/entry files")
    qualification_summary(plan)
    return plan


def check_inputs(base, candidate, plan):
    before = inventory(base)
    require(len(before) == plan["base_files"] and tree_digest(before) == plan["base_tree_sha256"],
            "Wrong immutable source baseline")
    whitelist = {row["path"]: row for row in plan["overlay"]}
    for name, row in whitelist.items():
        require(before.get(name) == row["before_sha256"], "Wrong original bytes: " + name)
        replacement = candidate / name
        require(replacement.is_file() and not replacement.is_symlink()
                and not getattr(replacement.lstat(), "st_file_attributes", 0) & 0x400
                and sha(replacement) == row["after_sha256"], "Unreviewed replacement: " + name)
    # Only these feature folders are candidate inputs; other modules in the
    # worker copy can be from an older cumulative snapshot and are never copied.
    for prefix in plan.get("checked_feature_prefixes", []):
        valid_path(prefix)
        folder = candidate / prefix
        require(folder.is_dir(), "Missing feature source folder")
        seen = set()
        for path in folder.rglob("*"):
            require(not path.is_symlink() and not getattr(path.lstat(), "st_file_attributes", 0) & 0x400,
                    "Link in feature source")
            if path.is_file():
                name = path.relative_to(candidate).as_posix()
                seen.add(name)
                require(name in whitelist or before.get(name) == sha(path), "Unlisted feature change: " + name)
        require(not {name for name in before if name.startswith(prefix.rstrip("/") + "/")} - seen,
                "Candidate removed a baseline feature file")
    return before


def prepare(base, candidate, out, plan, plan_sha):
    before = check_inputs(base, candidate, plan)
    source = out / "source"
    shutil.copytree(base, source)
    for row in plan["overlay"]:
        path = source / row["path"]
        atomic_bytes(path, (candidate / row["path"]).read_bytes(), path.read_bytes() if path.is_file() else None)
    for name, old, new in (
        ("crates/dock-preview/Cargo.toml", 'version = "' + plan["base_version"] + '"',
         'version = "' + plan["version"] + '"'),
        ("Cargo.lock", 'name = "harbor-dock-preview"\nversion = "' + plan["base_version"] + '"',
         'name = "harbor-dock-preview"\nversion = "' + plan["version"] + '"'),
    ):
        path = source / name
        data = path.read_bytes()
        text = data.decode("utf8")
        if text.count(old) == 1:
            atomic_bytes(path, text.replace(old, new).encode("utf8"), data)
        else:
            require(text.count(old) == 0 and text.count(new) == 1
                    and any(row["path"] == name for row in plan["overlay"]), "Wrong reviewed version anchor: " + name)
    files = inventory(source)
    changes = [{"path": name, "before_sha256": before.get(name), "after_sha256": files.get(name)}
               for name in sorted(before.keys() | files.keys()) if before.get(name) != files.get(name)]
    expected = {row["path"] for row in plan["overlay"]} | {"Cargo.lock", "crates/dock-preview/Cargo.toml"}
    require({row["path"] for row in changes} == expected, "Unexpected cumulative source change set")
    require(len(files) == plan["base_files"] + sum(row["before_sha256"] is None for row in plan["overlay"]),
            "Unexpected cumulative file count")
    require(inventory(base) == before, "Immutable baseline changed during preparation")
    json_new(out / "source.json", dict(schema=1, version=plan["version"], base_version=plan["base_version"],
        base_files=plan["base_files"], base_tree_sha256=plan["base_tree_sha256"], baseline_preserved=True,
        manifest_sha256=plan_sha, files=len(files), tree=tree_digest(files), changes=changes,
        overlay_files=len(plan["overlay"]), product_only_paths=plan.get("product_only_paths", []), outside_allowed=[]))
    return source, files


def execute(source, files, out, target, cargo_home, plan, plan_sha):
    version = "HarborDesk Dock " + plan["version"]
    source_tree = tree_digest(files)
    require(inventory(source) == files, "Frozen source changed before execution")
    verified = out / "verified.json"
    if verified.is_file():
        old = json.loads(verified.read_bytes())
        require(old["passed"] and old["version"] == version and old["manifest_sha256"] == plan_sha
                and old["tree"] == source_tree and old["files"] == len(files)
                and sha(out / "HarborDock.exe") == old["exe_sha256"], "Completed output identity changed")
        require(all(old.get(key) == value for key, value in qualification_summary(plan).items()),
                "Completed qualification scope changed")
        require(old.get("product_only_paths", []) == plan.get("product_only_paths", []),
                "Completed product-only integration scope changed")
        for stage in old["stages"].values():
            require(sha(out / stage["receipt"]) == stage["receipt_sha256"], "Completed stage receipt changed")
            stage_path = out / stage["receipt"]
            row = json.loads(stage_path.read_bytes())
            require(row["passed"] and row["tested_tree"] == source_tree and row["manifest_sha256"] == plan_sha
                    and all(sha(stage_path.parent / part) == row["logs"][part] for part in ("stdout.log", "stderr.log")),
                    "Completed stage logs or source identity changed")
        print("Reused exact completed product " + version, flush=True)
        return old
    cargo, rustc, rustdoc = (SHARED.tool(name) for name in ("cargo", "rustc", "rustdoc"))
    require(target.is_dir() and cargo_home.is_dir(), "Existing build and registry cache required")
    linker = Path(rustc).parent.parent / "lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe"
    require(linker.is_file(), "Installed Rust Windows LLD required")
    proxy, proxy_proof = SHARED.compiler_proxy(source, out, rustc, linker)
    encoded = "\x1f".join(["-C", "linker=" + str(linker), "-C", "linker-flavor=lld-link"])
    env = dict(CARGO_HOME=str(cargo_home), RUSTC=str(proxy), RUSTDOC=rustdoc, CARGO_NET_OFFLINE="true",
        CARGO_ENCODED_RUSTFLAGS=encoded, CARGO_ENCODED_RUSTDOCFLAGS=encoded, VSCMD_SKIP_SENDTELEMETRY="1",
        PATH=str(Path(cargo).parent) + os.pathsep + os.environ["PATH"])
    stages = {}
    binary = out / "HarborDock.exe"
    fixture_name = plan.get("fixture_executable", "capture-panel-self-check.exe")
    fixture = out / fixture_name

    def copy_exe(name, dest):
        original = target / "debug" / name
        require(original.is_file(), "Missing compiled executable: " + name)
        data = original.read_bytes()
        if dest.exists():
            require(dest.read_bytes() == data, "Previously copied executable changed")
        else:
            with dest.open("xb") as stream:
                stream.write(data)

    for config in plan["stages"]:
        name = config["name"]
        if config["program"] == "product":
            if not binary.exists():
                copy_exe("HarborDock.exe", binary)
        if config["program"] in ("fixture", "python") and any("$FIXTURE" in arg for arg in config["args"]):
            if not fixture.exists():
                copy_exe(fixture_name, fixture)
        replacements = {"$SOURCE": str(source), "$PRODUCT": str(binary), "$FIXTURE": str(fixture),
                        "$VERSION": version, "$PYTHON": str(Path(sys.executable))}
        args = list(config["args"])
        for key, value in replacements.items():
            args = [arg.replace(key, value) for arg in args]
        if config["program"] == "cargo":
            args = [cargo, args[0], "--offline", "--locked", "-j2", *args[1:]]
        elif config["program"] == "product":
            args = [str(binary), *args]
        elif config["program"] == "fixture":
            if not fixture.exists():
                copy_exe(fixture_name, fixture)
            args = [str(fixture), *args]
        else:
            args = [sys.executable, "-B", "-X", "utf8", *args]
        folder = out / name
        expected_stdout = config.get("stdout")
        if expected_stdout is not None:
            expected_stdout = [row.replace("$VERSION", version) for row in expected_stdout]
        completed_folder = None
        candidates = [folder] + sorted(out.glob(name + "-attempt-*"))
        for candidate_folder in candidates:
            if not (candidate_folder / "receipt.json").is_file():
                continue
            old = json.loads((candidate_folder / "receipt.json").read_bytes())
            if old.get("passed"):
                require(old["version"] == version and old["tested_tree"] == source_tree
                        and old["manifest_sha256"] == plan_sha and old["command"] == args,
                        "Different identity in completed stage")
                require(all(sha(candidate_folder / part) == old["logs"][part] for part in ("stdout.log", "stderr.log")),
                        "Completed stage log bytes changed")
                stages[name] = dict(passed=True, receipt=(candidate_folder / "receipt.json").relative_to(out).as_posix(),
                    receipt_sha256=sha(candidate_folder / "receipt.json"), natural_exit=old["execution"]["natural_exit"],
                    input_desktop_unchanged=old["execution"]["input_desktop_unchanged"], reused=True)
                if "audit" in old:
                    stages[name].update(counts=old["audit"]["top_level_summary"],
                                        targets=old["audit"]["top_level_completed_targets"])
                print("Reused exact passing " + name, flush=True)
                completed_folder = candidate_folder
                break
        if completed_folder is not None:
            continue
        if folder.exists():
            index = 2
            while (out / (name + "-attempt-" + str(index))).exists():
                index += 1
            folder = out / (name + "-attempt-" + str(index))
        folder.mkdir()
        print("Running " + name, flush=True)
        execution = run(source, target, folder, config["timeout_seconds"], command=args,
                        extra_env={**env, "HARBOR_BATCH_STAGE_DIRECTORY": str(folder)},
                        idle_timeout=config.get("idle_timeout_seconds", 120), test_idle_only="tests" in config)
        preserved = inventory(source) == files
        row = dict(schema=1, version=version, stage=name, manifest_sha256=plan_sha, command=args,
            tested_files=len(files), tested_tree=source_tree, tested_tree_preserved=preserved,
            execution=execution, logs={part: sha(folder / part) for part in ("stdout.log", "stderr.log")})
        ok = bool(execution["exit_code"] == config.get("exit_code", 0) and execution["natural_exit"]
                  and execution["job_empty_before_close"] and execution["isolation_checks_passed"] and preserved)
        if "tests" in config:
            audit = summarize(folder)
            row["audit"] = public_audit(audit)
            expected = config["tests"]
            ok = bool(ok and passed(execution, audit, preserved)
                and audit["top_level_summary"]["passed"] == expected["passed"]
                and audit["top_level_summary"]["ignored"] == expected["ignored"]
                and audit["top_level_completed_targets"] == expected["targets"])
        if expected_stdout is not None:
            row["stdout_matches"] = (folder / "stdout.log").read_text("utf8").splitlines() == expected_stdout
            ok = ok and row["stdout_matches"]
        for part in ("stdout", "stderr"):
            if part + "_contains" in config:
                text = (folder / (part + ".log")).read_text("utf8", errors="replace")
                row[part + "_contains_expected"] = all(value in text for value in config[part + "_contains"])
                ok = ok and row[part + "_contains_expected"]
        row["passed"] = bool(ok)
        json_new(folder / "receipt.json", row)
        stages[name] = dict(passed=row["passed"], receipt=(folder / "receipt.json").relative_to(out).as_posix(),
            receipt_sha256=sha(folder / "receipt.json"), natural_exit=execution["natural_exit"],
            input_desktop_unchanged=execution["input_desktop_unchanged"])
        if "audit" in row:
            stages[name].update(counts=row["audit"]["top_level_summary"], targets=row["audit"]["top_level_completed_targets"])
        print(name + " passed=" + str(row["passed"]), flush=True)
        require(row["passed"], "Stage failed; original output retained: " + name)
    require(binary.is_file() and inventory(source) == files, "Final source/product missing or changed")
    result = dict(schema=1, kind="hash_pinned_cumulative_rust_batch", version=version, base_version=plan["base_version"],
        files=len(files), tree=source_tree, source_preserved=True, base_tree_sha256=plan["base_tree_sha256"],
        manifest_sha256=plan_sha, exe_sha256=sha(binary), cargo_build_jobs=2, rust_test_threads=2,
        direct_fixture_compiler_proxy=proxy_proof, linker="installed Rust bundled Windows LLD",
        linker_sha256=sha(linker), stages=stages, passed=all(s["passed"] for s in stages.values()),
        **qualification_summary(plan))
    if fixture.is_file():
        result["native_fixture_sha256"] = sha(fixture)
    if "component_tests" in plan:
        result["component_tests"] = plan["component_tests"]
    if "product_only_paths" in plan:
        result["product_only_paths"] = plan["product_only_paths"]
    json_new(verified, result)
    print(json.dumps(dict(passed=result["passed"], version=version, files=len(files), tree=source_tree,
                         exe_sha256=result["exe_sha256"]), ensure_ascii=False), flush=True)
    return result


def integrate(source, worktree, receipt, plan):
    originals = {}
    for row in plan["overlay"]:
        if row["path"] in plan.get("product_only_paths", []):
            continue
        path = worktree / row["path"]
        data = path.read_bytes() if path.is_file() else None
        digest = hashlib.sha256(data).hexdigest() if data is not None else None
        require(digest in (row["before_sha256"], row["after_sha256"]), "Concurrent worktree feature change")
        require(sha(source / row["path"]) == row["after_sha256"], "Verified feature bytes changed")
        originals[row["path"]] = data
    if receipt.exists():
        old = json.loads(receipt.read_bytes())
        require(old["version"] == plan["version"] and all(sha(worktree / name) == value
                for name, value in old["file_hashes"].items()), "Existing integration differs")
        return old
    git = lambda *args: subprocess.check_output(["git", "-C", str(worktree), *args])
    dirty = git("diff", "--name-only", "-z").decode("utf8").split("\0")
    protected = {name: sha(worktree / name) for name in dirty if name and name not in originals}
    index = git("diff", "--cached", "--raw")
    for name, data in originals.items():
        atomic_bytes(worktree / name, (source / name).read_bytes(), data)
    require(all(sha(worktree / name) == value for name, value in protected.items()), "Unrelated modification changed")
    require(git("diff", "--cached", "--raw") == index, "Integration altered Git index")
    result = dict(schema=1, version=plan["version"], files=list(originals),
        file_hashes={name: sha(worktree / name) for name in originals}, outside_allowed=[],
        product_only_paths=plan.get("product_only_paths", []),
        unrelated_tracked_dirty_preserved=len(protected), index_preserved=True)
    json_new(receipt, result)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("manifest", "base", "candidate", "out", "target-cache", "cargo-cache"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--prepare-only", action="store_true")
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--worktree", type=Path)
    options = parser.parse_args()
    plan = validate(json.loads(options.manifest.read_bytes()))
    plan_sha = sha(options.manifest)
    base, candidate = (path.resolve(strict=True) for path in (options.base, options.candidate))
    out = options.out.resolve()
    require(not any(out.is_relative_to(path) or path.is_relative_to(out) for path in (base, candidate)),
            "Output must be separate from source inputs")
    if options.resume:
        proof = json.loads((out / "source.json").read_bytes())
        source = out / "source"
        files = inventory(source)
        require(proof["manifest_sha256"] == plan_sha and proof["version"] == plan["version"]
                and proof["files"] == len(files) and proof["tree"] == tree_digest(files), "Prepared source changed")
        require(all(sha(source / row["path"]) == row["after_sha256"] for row in plan["overlay"]),
                "Prepared feature overlay changed")
    else:
        require(not out.exists(), "New output required; retain failures or resume exact input")
        out.mkdir(parents=True)
        source, files = prepare(base, candidate, out, plan, plan_sha)
    print("Prepared " + str(len(files)) + " files for " + plan["version"], flush=True)
    if options.prepare_only:
        return 0
    execute(source, files, out, options.target_cache.resolve(strict=True), options.cargo_cache.resolve(strict=True),
            plan, plan_sha)
    require(len(inventory(base)) == plan["base_files"] and tree_digest(inventory(base)) == plan["base_tree_sha256"],
            "Immutable baseline changed")
    if options.worktree:
        integrate(source, options.worktree.resolve(strict=True), out / "integration.json", plan)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
