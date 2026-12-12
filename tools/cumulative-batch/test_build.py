"""Pure filesystem/contract checks; creates no windows and runs no Cargo."""
from __future__ import annotations

import copy
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import build

TEST_ROOT = Path(os.environ["HARBOR_BATCH_TEST_ROOT"]).resolve(strict=True)


class BatchTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="contract-", dir=TEST_ROOT)
        self.root = Path(self.temp.name).resolve(strict=True)
        if not self.root.is_relative_to(TEST_ROOT) or self.root == TEST_ROOT:
            raise ValueError("test cleanup path escaped its registered QA directory")
        self.addCleanup(self.temp.cleanup)
        self.base = self.root / "base"
        self.base.mkdir()
        data = {
            "Cargo.toml": '[workspace]\nmembers=["crates/dock-preview"]\n',
            "Cargo.lock": 'name = "harbor-dock-preview"\nversion = "0.6.0-preview.36"\n',
            "crates/dock-preview/Cargo.toml": '[package]\nname = "harbor-dock-preview"\nversion = "0.6.0-preview.36"\n',
            "crates/capture-editor/Cargo.toml": '[package]\nname="harbor-capture-editor"\nversion="0.1.0"\n',
            "crates/capture-editor/src/lib.rs": 'pub fn original() {}\n',
        }
        for name, text in data.items():
            path = self.base / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf8", newline="\n")
        self.candidate = self.root / "candidate"
        shutil.copytree(self.base, self.candidate)
        (self.candidate / "crates/capture-editor/src/lib.rs").write_text('pub fn replaced() {}\n', encoding="utf8")
        extra = self.candidate / "crates/capture-editor/tests/extra.rs"
        extra.parent.mkdir()
        extra.write_text('#[test] fn new_case() {}\n', encoding="utf8")
        self.plan = dict(schema=1, version="0.6.0-preview.37", base_version="0.6.0-preview.36",
            base_files=5, base_tree_sha256=build.tree_digest(build.inventory(self.base)),
            allowed_prefixes=["crates/capture-editor/"], checked_feature_prefixes=["crates/capture-editor"],
            overlay=[dict(path=name, before_sha256=build.inventory(self.base).get(name),
                          after_sha256=build.sha(self.candidate / name)) for name in
                     ["crates/capture-editor/src/lib.rs", "crates/capture-editor/tests/extra.rs"]],
            stages=[dict(name="build", program="cargo", args=["build", "-p", "harbor-dock-preview"],
                         timeout_seconds=60),
                    dict(name="version", program="product", args=["--version"],
                         timeout_seconds=30, stdout=["$VERSION"])])

    def prepared(self):
        out = self.root / "out"
        out.mkdir()
        plan = build.validate(self.plan)
        return out, *build.prepare(self.base, self.candidate, out, plan, "0" * 64)

    def test_valid_manifest(self):
        self.assertEqual(build.validate(self.plan), self.plan)

    def test_wrong_schema_rejected(self):
        self.plan["schema"] = 2
        with self.assertRaisesRegex(ValueError, "manifest"):
            build.validate(self.plan)

    def test_same_version_rejected(self):
        self.plan["version"] = self.plan["base_version"]
        with self.assertRaisesRegex(ValueError, "new version"):
            build.validate(self.plan)

    def test_parent_path_rejected(self):
        self.plan["overlay"][0]["path"] = "crates/capture-editor/../dock-preview/main.rs"
        with self.assertRaisesRegex(ValueError, "path"):
            build.validate(self.plan)

    def test_outside_prefix_rejected(self):
        self.plan["overlay"][0]["path"] = "crates/dock-preview/main.rs"
        with self.assertRaisesRegex(ValueError, "prefix"):
            build.validate(self.plan)

    def metadata_overlay(self):
        self.plan["allowed_files"] = ["Cargo.lock", "crates/dock-preview/Cargo.toml"]
        self.plan["product_only_paths"] = list(self.plan["allowed_files"])
        for name in self.plan["allowed_files"]:
            path = self.candidate / name
            path.write_bytes(path.read_bytes().replace(b"preview.36", b"preview.37"))
            self.plan["overlay"].append(dict(path=name, before_sha256=build.sha(self.base / name),
                                            after_sha256=build.sha(path)))

    def test_exact_metadata_file_is_allowed(self):
        self.metadata_overlay()
        self.assertEqual(build.validate(self.plan), self.plan)

    def test_exact_file_does_not_allow_neighbour(self):
        self.plan["allowed_files"] = ["Cargo.lock"]
        self.plan["overlay"][0]["path"] = "Cargo.toml"
        with self.assertRaisesRegex(ValueError, "prefix/file"):
            build.validate(self.plan)

    def test_product_only_requires_reviewed_metadata(self):
        self.plan["product_only_paths"] = ["crates/capture-editor/src/lib.rs"]
        with self.assertRaisesRegex(ValueError, "Product-only"):
            build.validate(self.plan)

    def test_already_versioned_reviewed_metadata_is_kept(self):
        self.metadata_overlay()
        out, source, _ = self.prepared()
        self.assertEqual((source / "Cargo.lock").read_bytes(), (self.candidate / "Cargo.lock").read_bytes())
        self.assertEqual((source / "crates/dock-preview/Cargo.toml").read_bytes(),
                         (self.candidate / "crates/dock-preview/Cargo.toml").read_bytes())
        proof = json.loads((out / "source.json").read_bytes())
        self.assertEqual(proof["product_only_paths"], self.plan["product_only_paths"])

    def test_unrelated_candidate_version_is_rejected(self):
        self.metadata_overlay()
        path = self.candidate / "Cargo.lock"
        path.write_bytes(path.read_bytes().replace(b"preview.37", b"preview.77"))
        self.plan["overlay"][-2]["after_sha256"] = build.sha(path)
        with self.assertRaisesRegex(ValueError, "version anchor"):
            self.prepared()

    def test_duplicate_casefold_rejected(self):
        row = copy.deepcopy(self.plan["overlay"][0])
        row["path"] = row["path"].upper()
        self.plan["overlay"].append(row)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            build.validate(self.plan)

    def test_managed_parallelism_cannot_be_overridden(self):
        for value in ["-j4", "--jobs=10", "--jobs", "--locked", "--offline"]:
            plan = copy.deepcopy(self.plan)
            plan["stages"][0]["args"].append(value)
            with self.assertRaisesRegex(ValueError, "managed"):
                build.validate(plan)

    def test_unknown_stage_program_rejected(self):
        self.plan["stages"][1]["program"] = "shell"
        with self.assertRaisesRegex(ValueError, "program"):
            build.validate(self.plan)

    def test_bounded_timeout_required(self):
        self.plan["stages"][0]["timeout_seconds"] = 1801
        with self.assertRaisesRegex(ValueError, "Bounded"):
            build.validate(self.plan)

    def test_long_native_test_idle_window_stays_bounded(self):
        self.plan["stages"][0].update(timeout_seconds=600, idle_timeout_seconds=360)
        self.assertEqual(build.validate(self.plan), self.plan)
        self.plan["stages"][0]["idle_timeout_seconds"] = 601
        with self.assertRaisesRegex(ValueError, "hard deadline"):
            build.validate(self.plan)

    def test_fixture_is_one_named_debug_executable(self):
        self.plan["fixture_executable"] = "performance-panel-self-check.exe"
        self.assertEqual(build.validate(self.plan), self.plan)
        for name in ("../outside.exe", "debug/example.exe", "C:/outside.exe", "wrapper.cmd"):
            self.plan["fixture_executable"] = name
            with self.assertRaisesRegex(ValueError, "executable basename"):
                build.validate(self.plan)

    def gap(self):
        return dict(id="clipboard-native", status="pending_execution_conditions",
                    condition="Private noninteractive Window Station creation must succeed",
                    evidence=[dict(label="Station creation error 5 receipt", sha256="a" * 64)])

    def test_pending_qualification_cannot_be_passed(self):
        gap = self.gap()
        gap["status"] = "passed"
        self.plan["pending_qualifications"] = [gap]
        with self.assertRaisesRegex(ValueError, "remain pending"):
            build.validate(self.plan)

    def test_pending_qualification_cannot_be_executed_stage(self):
        gap = self.gap()
        gap["id"] = "version"
        self.plan["pending_qualifications"] = [gap]
        with self.assertRaisesRegex(ValueError, "passing build stage"):
            build.validate(self.plan)

    def test_pending_qualification_requires_pinned_evidence(self):
        for evidence in ([], [dict(label="failed attempt", sha256="not-a-hash")]):
            gap = self.gap()
            gap["evidence"] = evidence
            self.plan["pending_qualifications"] = [gap]
            with self.assertRaisesRegex(ValueError, "evidence"):
                build.validate(self.plan)

    def test_core_builder_rejects_release_scope(self):
        self.plan["verification_scope"] = "release"
        with self.assertRaisesRegex(ValueError, "core development"):
            build.validate(self.plan)

    def test_remaining_functional_parity_is_explicit(self):
        self.plan["functional_parity_remaining"] = ["Timed Day/Week needs task start/end fields"]
        self.assertEqual(build.qualification_summary(self.plan)["functional_parity_remaining"],
                         self.plan["functional_parity_remaining"])
        self.plan["functional_parity_remaining"] = [""]
        with self.assertRaisesRegex(ValueError, "functional parity"):
            build.validate(self.plan)

    def test_base_hash_mismatch_rejected(self):
        self.plan["base_tree_sha256"] = "f" * 64
        with self.assertRaisesRegex(ValueError, "baseline"):
            build.check_inputs(self.base, self.candidate, self.plan)

    def test_replacement_hash_mismatch_rejected(self):
        self.plan["overlay"][0]["after_sha256"] = "f" * 64
        with self.assertRaisesRegex(ValueError, "replacement"):
            build.check_inputs(self.base, self.candidate, self.plan)

    def test_unlisted_feature_change_rejected(self):
        (self.candidate / "crates/capture-editor/Cargo.toml").write_text("changed\n", encoding="utf8")
        with self.assertRaisesRegex(ValueError, "Unlisted"):
            build.check_inputs(self.base, self.candidate, self.plan)

    def test_removed_feature_file_rejected(self):
        (self.candidate / "crates/capture-editor/Cargo.toml").unlink()
        with self.assertRaisesRegex(ValueError, "removed"):
            build.check_inputs(self.base, self.candidate, self.plan)

    def test_only_reviewed_files_and_version_are_prepared(self):
        before = build.inventory(self.base)
        out, source, files = self.prepared()
        self.assertEqual(build.inventory(self.base), before)
        self.assertEqual(len(files), 6)
        proof = json.loads((out / "source.json").read_bytes())
        self.assertEqual(proof["outside_allowed"], [])
        self.assertEqual(len(proof["changes"]), 4)
        self.assertEqual(proof["tree"], build.tree_digest(files))
        self.assertIn('version = "0.6.0-preview.37"', (source / "Cargo.lock").read_text("utf8"))

    def test_atomic_noop_preserves_original_metadata(self):
        path = self.base / "Cargo.lock"
        before = path.stat().st_mtime_ns
        data = path.read_bytes()
        build.atomic_bytes(path, data, data)
        self.assertEqual(path.stat().st_mtime_ns, before)

    def test_atomic_rejects_concurrent_bytes(self):
        path = self.base / "Cargo.lock"
        data = path.read_bytes()
        with self.assertRaisesRegex(ValueError, "Concurrent"):
            build.atomic_bytes(path, b"replacement", b"different original")
        self.assertEqual(path.read_bytes(), data)

    def test_integration_keeps_dirty_outside_file_and_index(self):
        out, source, _ = self.prepared()
        worktree = self.root / "worktree"
        shutil.copytree(self.base, worktree)
        def git(*args):
            return subprocess.check_output(["git", "-C", str(worktree), *args], stderr=subprocess.STDOUT)
        git("init", "-q")
        git("add", "--", "Cargo.toml", "Cargo.lock", "crates/dock-preview/Cargo.toml",
            "crates/capture-editor/Cargo.toml", "crates/capture-editor/src/lib.rs")
        git("-c", "user.name=Harbor QA", "-c", "user.email=harbor-qa@example.invalid", "-c", "gc.auto=0",
            "commit", "-qm", "owned fixture")
        dirty = worktree / "Cargo.toml"
        dirty.write_text(dirty.read_text("utf8") + "# retained independent edit\n", encoding="utf8")
        git("add", "--", "Cargo.toml")
        index = git("diff", "--cached", "--raw")
        original = dirty.read_bytes()
        result = build.integrate(source, worktree, out / "integration.json", self.plan)
        self.assertEqual(dirty.read_bytes(), original)
        self.assertEqual(git("diff", "--cached", "--raw"), index)
        self.assertEqual(result["outside_allowed"], [])
        self.assertEqual(result["files"], [row["path"] for row in self.plan["overlay"]])
        self.assertNotIn("0.6.0-preview.37", (worktree / "Cargo.lock").read_text("utf8"))

    def test_product_only_metadata_never_overwrites_dirty_worktree(self):
        self.metadata_overlay()
        out, source, _ = self.prepared()
        worktree = self.root / "worktree-product-only"
        shutil.copytree(self.base, worktree)
        subprocess.check_call(["git", "-C", str(worktree), "init", "-q"])
        lock = worktree / "Cargo.lock"
        lock.write_bytes(b"independent in-progress lockfile, not the frozen product\n")
        original = lock.read_bytes()
        result = build.integrate(source, worktree, out / "integration.json", self.plan)
        self.assertEqual(lock.read_bytes(), original)
        self.assertEqual(result["product_only_paths"], self.plan["product_only_paths"])
        self.assertNotIn("Cargo.lock", result["files"])
        self.assertEqual((worktree / "crates/capture-editor/src/lib.rs").read_bytes(),
                         (source / "crates/capture-editor/src/lib.rs").read_bytes())

    def mock_executor(self, fail_calls=()):
        out, source, files = self.prepared()
        cache = self.root / "cache"
        (cache / "debug").mkdir(parents=True)
        (cache / "debug/HarborDock.exe").write_bytes(b"owned mock executable; never executed")
        cargo_home = self.root / "registry"
        cargo_home.mkdir()
        chain = self.root / "toolchain"
        (chain / "bin").mkdir(parents=True)
        (chain / "bin/rustc.exe").write_bytes(b"owned mock rustc; never executed")
        linker = chain / "lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe"
        linker.parent.mkdir(parents=True)
        linker.write_bytes(b"owned mock linker; never executed")
        calls = []
        def fake_run(_source, _target, folder, _timeout, *, command, **_):
            calls.append(list(command))
            version = command[0].endswith("HarborDock.exe")
            (folder / "stdout.log").write_text("HarborDesk Dock 0.6.0-preview.37\n" if version else "", encoding="utf8")
            (folder / "stderr.log").write_bytes(b"")
            return dict(exit_code=1 if len(calls) in fail_calls else 0, natural_exit=True,
                        job_empty_before_close=True, isolation_checks_passed=True, input_desktop_unchanged=True)
        return out, source, files, cache, cargo_home, chain, calls, fake_run

    def test_completed_product_is_idempotent_and_checks_logs(self):
        out, source, files, cache, registry, chain, calls, fake_run = self.mock_executor()
        with patch.object(build.SHARED, "tool", side_effect=lambda name: str(chain / "bin" / (name + ".exe"))), \
                patch.object(build.SHARED, "compiler_proxy", return_value=(chain / "bin/proxy.exe", {"passed": True})), \
                patch.object(build, "run", side_effect=fake_run):
            first = build.execute(source, files, out, cache, registry, self.plan, "0" * 64)
            self.assertTrue(first["passed"])
            self.assertEqual(len(calls), 2)
            second = build.execute(source, files, out, cache, registry, self.plan, "0" * 64)
            self.assertEqual(first, second)
            self.assertEqual(len(calls), 2)
            (out / "version/stdout.log").write_bytes(b"changed owned log")
            with self.assertRaisesRegex(ValueError, "logs"):
                build.execute(source, files, out, cache, registry, self.plan, "0" * 64)

    def test_build_success_retains_pending_qualification(self):
        self.plan["pending_qualifications"] = [self.gap()]
        out, source, files, cache, registry, chain, calls, fake_run = self.mock_executor()
        with patch.object(build.SHARED, "tool", side_effect=lambda name: str(chain / "bin" / (name + ".exe"))), \
                patch.object(build.SHARED, "compiler_proxy", return_value=(chain / "bin/proxy.exe", {"passed": True})), \
                patch.object(build, "run", side_effect=fake_run):
            result = build.execute(source, files, out, cache, registry, self.plan, "0" * 64)
        self.assertTrue(result["passed"])
        self.assertFalse(result["release_qualification"])
        self.assertEqual(result["verification_scope"], "core_development")
        self.assertEqual(result["pending_qualifications"], [self.gap()])
        self.assertEqual(len(calls), 2)

    def test_successful_retry_stage_is_reused_after_later_failure(self):
        out, source, files, cache, registry, chain, calls, fake_run = self.mock_executor(fail_calls=(1, 3))
        with patch.object(build.SHARED, "tool", side_effect=lambda name: str(chain / "bin" / (name + ".exe"))), \
                patch.object(build.SHARED, "compiler_proxy", return_value=(chain / "bin/proxy.exe", {"passed": True})), \
                patch.object(build, "run", side_effect=fake_run):
            with self.assertRaisesRegex(ValueError, "Stage failed"):
                build.execute(source, files, out, cache, registry, self.plan, "0" * 64)
            with self.assertRaisesRegex(ValueError, "Stage failed"):
                build.execute(source, files, out, cache, registry, self.plan, "0" * 64)
            result = build.execute(source, files, out, cache, registry, self.plan, "0" * 64)
            self.assertTrue(result["passed"])
            self.assertEqual(len(calls), 4)
            self.assertEqual(result["stages"]["build"]["receipt"], "build-attempt-2/receipt.json")
            self.assertTrue((out / "build/receipt.json").is_file())
            self.assertTrue((out / "version/receipt.json").is_file())

    def test_execution_rejects_changed_frozen_source(self):
        out, source, files = self.prepared()
        (source / "Cargo.toml").write_bytes(b"changed owned source")
        with self.assertRaisesRegex(ValueError, "Frozen source"):
            build.execute(source, files, out, self.root / "unused", self.root / "unused2", self.plan, "0" * 64)


if __name__ == "__main__":
    unittest.main(verbosity=2)
