"""离线契约夹具。所有产品/回执为临时测试数据，不产生真实发布资格。"""
from __future__ import annotations

import argparse
import copy
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

sys.dont_write_bytecode = True
import contracts as C
import git_release as G
import publication as P
import transport as T
import make_spec as M
import evidence as E

TEST_ROOT = Path(os.environ.get("HARBOR_PUBLICATION_TEST_ROOT", str(Path(__file__).parent / "tests-local")))


def put(path, data):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    return path


def dump(path, value):
    return put(path, (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf8"))


def pinned(path, **extras):
    return {"path": str(Path(path).resolve()), "sha256": C.file_sha(path), "bytes": Path(path).stat().st_size, **extras}


def zip_bytes(entries):
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w", zipfile.ZIP_DEFLATED) as z:
        for name, value in entries.items():
            z.writestr(name, value)
    return data.getvalue()


def execution():
    return {"test_command_passed": True, "natural_exit": True, "job_empty_before_close": True,
            "job_empty_after_cleanup": True, "isolation_checks_passed": True, "assigned_before_resume": True,
            "input_desktop_never_activated": True, "input_desktop_unchanged": True, "exit_code": 0,
            "timed_out": False, "termination_reason": None, "error_type": None, "cleanup_errors": [],
            "timeout_seconds": 60, "idle_timeout_seconds": 30}


FEATURE = {45: "crates/icon-collections/src/lib.rs", 46: "crates/update-panel/src/lib.rs",
           47: "crates/music-panel/src/online.rs", 48: "crates/calendar-widget/src/schedule.rs"}
PENDING = [{"id": "real-platform", "status": "pending_execution_conditions", "condition": "contract fixture"}]
REBUILD_SCRIPT = b'''import argparse, pathlib, zipfile
p=argparse.ArgumentParser();p.add_argument('archive');p.add_argument('output');p.add_argument('--source-only',action='store_true');a=p.parse_args()
assert a.source_only
o=pathlib.Path(a.output);o.mkdir()
with zipfile.ZipFile(a.archive) as z:
    z.extractall(o)
'''


def fixture(folder, number):
    """完整输入契约夹具：本地临时文件、可辨认非PE EXE，不执行它们。"""
    root = folder / {45: "product45-2", 46: "product46-8"}.get(number, f"product{number}-contract")
    base = folder / "base-product"
    for product in (root, base):
        product.mkdir()
    base_data = {"Cargo.toml": b"[workspace]\n", "common/lib.rs": b"pub fn old() {}\n"}
    current_data = {**base_data, FEATURE[number]: b"pub fn current() {}\n"}
    for index in range({45: 19, 46: 31}.get(number, 0)):
        current_data[f"{C.PREFIXES[number][0]}fixture{index}.rs"] = f"// contract {index}\n".encode()
    for name, raw in base_data.items():
        put(base / "source" / name, raw)
    for name, raw in current_data.items():
        put(root / "source" / name, raw)
    before, after = C.inventory(base / "source"), C.inventory(root / "source")
    delta = [{"path": name, "before_sha256": before.get(name), "after_sha256": after[name]}
             for name in sorted(after) if name not in before]
    stages = sorted(C.COMMON_STAGES | ({"organizer45", "organizer45-native"} if number >= 45 else set()) |
                    ({"update46", "update46-tools", "update46-native"} if number >= 46 else set()) |
                    ({"media47-tools", "media47-native"} if number >= 47 else set()) |
                    ({"calendar48", "calendar48-tools", "calendar48-native", "calendar48-material-contracts"}
                     if number >= 48 else set()))
    manifest = {"schema": 1, "version": f"0.6.0-preview.{number}", "base_version": f"0.6.0-preview.{number-1}",
                "base_files": len(before), "base_tree_sha256": C.tree_digest(before), "overlay": delta,
                "product_only_paths": [], "pending_qualifications": PENDING,
                "stages": [{"name": name, "timeout_seconds": 60, "idle_timeout_seconds": 30} for name in stages]}
    manifest_path = dump(folder / "manifest.json", manifest)
    for product, n, rows, changes in ((root, number, after, delta), (base, number - 1, before, [])):
        source_meta = {"schema": 1, "version": f"0.6.0-preview.{n}", "base_version": f"0.6.0-preview.{n-1}",
                       "files": len(rows), "tree": C.tree_digest(rows), "baseline_preserved": True,
                       "outside_allowed": [], "changes": changes, "base_tree_sha256": C.tree_digest(before),
                       "manifest_sha256": C.file_sha(manifest_path)}
        dump(product / "source.json", source_meta)
        exe = put(product / "HarborDock.exe", f"CONTRACT ONLY NON-PE {n}".encode())
        summaries = {}
        for name in stages:
            logs = {leaf: C.file_sha(put(product / name / leaf, b"contract log\n")) for leaf in ("stdout.log", "stderr.log")}
            raw = {"schema": 1, "passed": True, "version": f"HarborDesk Dock 0.6.0-preview.{n}", "stage": name,
                   "tested_tree": C.tree_digest(rows), "tested_files": len(rows), "tested_tree_preserved": True,
                   "manifest_sha256": C.file_sha(manifest_path), "execution": execution(), "logs": logs}
            if name == "workspace":
                raw["audit"] = {"top_level_summary": {"passed": 1, "failed": 0, "ignored": 5}, "top_level_completed_targets": 1}
            receipt = dump(product / name / "receipt.json", raw)
            summaries[name] = {"passed": True, "natural_exit": True, "receipt": name + "/receipt.json",
                               "receipt_sha256": C.file_sha(receipt)}
            if name == "workspace":
                summaries[name].update(counts={"passed": 1, "failed": 0, "ignored": 5}, targets=1)
        verified = {"schema": 1, "kind": "hash_pinned_cumulative_rust_batch", "passed": True,
                    "version": f"HarborDesk Dock 0.6.0-preview.{n}", "base_version": f"0.6.0-preview.{n-1}",
                    "source_preserved": True, "release_qualification": False, "files": len(rows),
                    "tree": C.tree_digest(rows), "exe_sha256": C.file_sha(exe), "stages": summaries,
                    "manifest_sha256": C.file_sha(manifest_path), "base_tree_sha256": C.tree_digest(before),
                    "pending_qualifications": PENDING}
        dump(product / "verified.json", verified)
    delivery = dump(folder / "delivery.json", {"passed": True, "release_qualification": False,
                    "product_sha256": C.file_sha(root / "HarborDock.exe"), "base_sha256": C.file_sha(base / "HarborDock.exe"),
                    "source_tree": C.tree_digest(after), "source_files": len(after),
                    "verified_sha256": C.file_sha(root / "verified.json"), "pending_qualifications": PENDING,
                    "natural_exit": True, "jobs_empty": True, "forced_cleanup": False, "execution": execution()})
    pins = {"manifest": pinned(manifest_path), "verified": pinned(root / "verified.json"),
            "source": pinned(root / "source.json"), "base_verified": pinned(base / "verified.json"),
            "base_source": pinned(base / "source.json"), "delivery": pinned(delivery)}
    if number in (45, 46):
        integration = dump(root / "integration.json", {"schema": 1, "version": f"0.6.0-preview.{number}",
                           "files": [r["path"] for r in delta], "file_hashes": {r["path"]: r["after_sha256"] for r in delta},
                           "outside_allowed": [], "index_preserved": True})
        pins["integration"] = pinned(integration)
    spec = {"schema": 1, "version": number, "repository": C.REMOTE, "branch": C.BRANCH,
            "expected_head": "1" * 40, "product_root": str(root), "base_root": str(base), **pins,
            "delivery_claims": {key: "/" + key for key in ("product_sha256", "base_sha256", "source_tree", "source_files",
                                "verified_sha256", "pending_qualifications", "natural_exit", "jobs_empty", "forced_cleanup")},
            "release_qualification": False, "support_source_paths": [], "published_receipts": [], "release_files": [],
            "delivery_sessions": [pinned(delivery, selectors=["/execution"])],
            "archive_claims": {role: "/archives/" + role for role in ("trial", "source", "tools")},
            "artifacts": {"exe": pinned(root / "HarborDock.exe")}, "archives": []}
    if number >= 46:
        installer = put(root / "harbor-update-installer.exe", b"CONTRACT INSTALLER")
        spec["artifacts"]["installer"] = pinned(installer)
        target = folder / "external-target"
        target.mkdir()
        target_artifacts = {role: pinned(put(target / Path(pin["path"]).name, Path(pin["path"]).read_bytes()))
                            for role, pin in spec["artifacts"].items()}
        receipts = {}
        for role in ("build", "native"):
            rp = dump(folder / "artifact-qa" / (role + ".json"), {"passed": True, "tested_tree": C.tree_digest(after),
                      "manifest_sha256": pins["manifest"]["sha256"], "execution": execution(), "target_root": str(target),
                      "exe_sha256": pins["verified"] and C.file_sha(root / "HarborDock.exe"),
                      "installer_sha256": C.file_sha(installer)})
            receipts[role] = pinned(rp, target_pointer="/target_root", exe_sha256_pointer="/exe_sha256",
                                    installer_sha256_pointer="/installer_sha256")
        evidence = dump(folder / "artifact-evidence.json", {"schema": 1, "kind": "same_target_product_artifacts",
                        "passed": True, "version": number, "manifest_sha256": pins["manifest"]["sha256"],
                        "source_tree": C.tree_digest(after), "verified_sha256": pins["verified"]["sha256"],
                        "exe_sha256": C.file_sha(root / "HarborDock.exe"), "installer_sha256": C.file_sha(installer),
                        "target_root": str(target), "target_artifacts": target_artifacts, "receipts": receipts})
        spec["artifact_evidence"] = pinned(evidence)
        pins["artifact_evidence"] = spec["artifact_evidence"]
    for kind, row in pins.items():
        name = f"tools/preview{number}/receipts/{kind}.json"
        spec["published_receipts"].append({**row, "repository_path": name})
        spec["release_files"].append({"path": name, "origin": row["path"], "sha256": row["sha256"], "bytes": row["bytes"]})
    trial = {"current/HarborDock.exe": (root / "HarborDock.exe").read_bytes(), "old/HarborDock.exe": (base / "HarborDock.exe").read_bytes()}
    if number >= 46:
        trial["current/harbor-update-installer.exe"] = (root / "harbor-update-installer.exe").read_bytes()
    script_member = f"tools/preview{number}/rebuild_source.py"
    for role, entries in (("trial", trial), ("source", {"HarborDesk/" + n: r for n, r in current_data.items()}),
                           ("tools", {script_member: REBUILD_SCRIPT})):
        archive = put(folder / (role + ".zip"), zip_bytes(entries))
        name = f"docs/downloads/HarborDock-preview{number}-{role}-contract.zip"
        row = pinned(archive, role=role, repository_path=name, source_prefix="HarborDesk/" if role == "source" else "")
        spec["archives"].append(row)
        spec["release_files"].append({"path": name, "origin": row["path"], "sha256": row["sha256"], "bytes": row["bytes"]})
    delivery_data = C.load(delivery)
    delivery_data["archives"] = {r["role"]: r["sha256"] for r in spec["archives"]}
    dump(delivery, delivery_data)
    spec["delivery"] = pinned(delivery)
    spec["delivery_sessions"] = [pinned(delivery, selectors=["/execution"])]
    for row in spec["published_receipts"]:
        if row["path"] == str(delivery):
            row.update(pinned(delivery))
    for row in spec["release_files"]:
        if row["origin"] == str(delivery):
            row.update(sha256=C.file_sha(delivery), bytes=delivery.stat().st_size)
    script_file = put(folder / "carrier" / script_member, REBUILD_SCRIPT)
    spec["release_files"].append({"path": script_member, "origin": str(script_file),
                                  "sha256": C.sha(REBUILD_SCRIPT), "bytes": len(REBUILD_SCRIPT)})
    spec["rebuild"] = {"member": script_member, "sha256": C.sha(REBUILD_SCRIPT),
                       "args": ["{source_zip}", "{output}", "--source-only"], "source_subdir": "HarborDesk", "timeout_seconds": 60}
    block = put(folder / "readme-block.md", f"<!-- cumulative-release -->\n0.6.0-preview.{number}\n<!-- /cumulative-release -->".encode())
    spec["readme_block"] = pinned(block)
    path = dump(folder / "spec.json", spec)
    return path, spec


class LocalCase(unittest.TestCase):
    def setUp(self):
        TEST_ROOT.mkdir(parents=True, exist_ok=True)
        self.folder = Path(tempfile.mkdtemp(prefix="contract-", dir=TEST_ROOT)).resolve()
        # 每个测试夹具及预期拒收响应都保留；测试失败也不会删除原件。

    def make(self, number=45):
        return fixture(self.folder, number)

    def rejects(self, fn):
        with self.assertRaises(C.Error):
            fn()

    def mutate(self, path, **values):
        d = C.load(path)
        d.update(values)
        dump(path, d)
        return d


class InputTests(LocalCase):
    def test_explicit_request_generator_and_pure_check_cli(self):
        p, s = self.make()
        request = {k: s[k] for k in ("version", "expected_head", "product_root", "base_root", "delivery_claims", "support_source_paths",
                                    "delivery_sessions", "archive_claims")}
        request.update(manifest=s["manifest"]["path"], delivery=s["delivery"]["path"],
                       readme_block=s["readme_block"]["path"], archives=s["archives"],
                       release_files=[s["release_files"][-1]], rebuild=s["rebuild"])
        built = M.build(request)
        generated = dump(self.folder / "generated-spec.json", built)
        C.check_spec(generated)
        self.assertEqual(P.main(["check", "--spec", str(generated), "--out", str(self.folder / "input-check")]), 0)
        self.assertTrue(C.load(self.folder / "input-check/verified.json")["passed"])

    def test_all_four_complete_specs_accept(self):
        for n in (45, 46, 47, 48):  # Original complete fixtures; 49 has its own input suite.
            with self.subTest(version=n):
                sub = self.folder / str(n)
                sub.mkdir()
                path, spec = fixture(sub, n)
                result = C.check_spec(path)
                self.assertEqual(result["version"], n)
                self.assertFalse(result["release_qualification"])
                self.assertEqual(result["pending_qualifications"], PENDING)

    def test_version_and_real_product_identity(self):
        p, s = self.make()
        s["version"] = 44
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))
        s["version"] = 45
        s["product_root"] = s["base_root"]
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_pinned_receipt_hash_and_source_tree(self):
        p, s = self.make()
        put(Path(s["product_root"]) / "source" / FEATURE[45], b"changed")
        self.rejects(lambda: C.check_spec(p))

    def test_manifest_hash_changed(self):
        p, s = self.make()
        put(s["manifest"]["path"], b"{}")
        self.rejects(lambda: C.check_spec(p))

    def test_source_extra_file_rejected(self):
        p, s = self.make()
        put(Path(s["product_root"]) / "source" / "unlisted.rs", b"extra")
        self.rejects(lambda: C.check_spec(p))

    def test_incomplete_cumulative_rejected(self):
        p, s = self.make()
        verified = C.load(s["verified"]["path"])
        del verified["stages"]["build"]
        dump(s["verified"]["path"], verified)
        s["verified"] = pinned(s["verified"]["path"])
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_natural_exit_false_cannot_be_overridden_by_summary(self):
        p, s = self.make()
        raw_path = Path(s["product_root"]) / "settings/receipt.json"
        raw = C.load(raw_path)
        raw["execution"]["natural_exit"] = False
        dump(raw_path, raw)
        v = C.load(s["verified"]["path"])
        v["stages"]["settings"]["receipt_sha256"] = C.file_sha(raw_path)
        dump(s["verified"]["path"], v)
        s["verified"] = pinned(s["verified"]["path"])
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_stage_log_byte_change_rejected(self):
        p, s = self.make()
        put(Path(s["product_root"]) / "settings/stdout.log", b"forged pass")
        self.rejects(lambda: C.check_spec(p))

    def test_wrong_base_version_rejected(self):
        p, s = self.make()
        v = self.mutate(s["base_verified"]["path"], version="HarborDesk Dock 0.6.0-preview.42")
        s["base_verified"] = pinned(s["base_verified"]["path"])
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_release_qualification_and_pending_preserved(self):
        p, s = self.make()
        s["release_qualification"] = True
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))
        s["release_qualification"] = False
        self.mutate(s["delivery"]["path"], pending_qualifications=[])
        s["delivery"] = pinned(s["delivery"]["path"])
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_delivery_cannot_be_rebound_to_other_exe(self):
        p, s = self.make()
        self.mutate(s["delivery"]["path"], product_sha256="0" * 64)
        s["delivery"] = pinned(s["delivery"]["path"])
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_release_files_root_collision_and_unrelated_crate(self):
        p, s = self.make()
        original = copy.deepcopy(s)
        for name in ("Cargo.toml", "crates/unrelated/src/lib.rs", s["release_files"][0]["path"]):
            with self.subTest(path=name):
                s = copy.deepcopy(original)
                row = dict(s["release_files"][0], path=name)
                s["release_files"].append(row)
                dump(p, s)
                self.rejects(lambda: C.check_spec(p))

    def test_support_source_is_same_prefix_only(self):
        p, s = self.make()
        s["support_source_paths"] = ["common/lib.rs"]
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_missing_installer_and_wrong_same_target(self):
        p, s = self.make(46)
        original = copy.deepcopy(s)
        del s["artifacts"]["installer"]
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))
        s = original
        evidence_path = s["artifact_evidence"]["path"]
        e = C.load(evidence_path)
        e["target_artifacts"]["installer"]["sha256"] = "0" * 64
        dump(evidence_path, e)
        s["artifact_evidence"] = pinned(evidence_path)
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_rebuild_member_and_args_exact(self):
        p, s = self.make()
        s["rebuild"]["args"] = ["--build"]
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_failure_receipt_output_cannot_write_frozen_source(self):
        p, s = self.make()
        output = Path(s["product_root"]) / "source" / "new-qa"
        self.assertEqual(P.main(["check", "--spec", str(p), "--out", str(output)]), 2)
        self.assertFalse(output.exists())

    def test_explicit_feature_release_and_exact_extra_tool(self):
        p, s = self.make()
        feature = Path(s["product_root"]) / "source" / FEATURE[45]
        s["release_files"].append({"path": FEATURE[45], "origin": str(feature),
                                  "sha256": C.file_sha(feature), "bytes": feature.stat().st_size})
        tool = put(self.folder / "precise-input.py", b"# exact input tool\n")
        row = {"path": "tools/cumulative-batch/input-audit45.py", "origin": str(tool),
               "sha256": C.file_sha(tool), "bytes": tool.stat().st_size}
        s["extra_input_tools"] = [row]
        s["release_files"].append(row)
        dump(p, s)
        full = C.check_spec(p)
        self.assertEqual(len(full["integration_hashes"]), 20)
        self.assertIn(row["path"], full["payloads"])
        s["extra_input_tools"] = []
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_integration_hash_path_and_missing_feature_rejected(self):
        p, s = self.make(46)
        root = Path(s["product_root"])
        original = C.load(root / "integration.json")
        result = C.check_spec(p)
        self.assertEqual(len(result["integration_hashes"]), 32)
        original["files"].pop()
        dump(root / "integration.json", original)
        s["integration"] = pinned(root / "integration.json")
        dump(p, s)
        self.rejects(lambda: C.check_spec(p))

    def test_session_natural_wrong_exit_and_forced_cleanup_rejected(self):
        good = {"desktop": "owned_never_activated", "activated": False, "forced_cleanup": False,
                "job_empty": True, "active_before_cleanup": 0, "input_desktop_unchanged": True,
                "desktop_handle_released": True,
                "processes": [{"natural_exit": True, "exit_code": 101, "expected_exit": 101}]}
        receipt = dump(self.folder / "delivery-sessions.json", {"passed": True, "native": good})
        spec = {"delivery_sessions": [pinned(receipt, selectors=["/native"])]}
        self.assertEqual(E.check_delivery_sessions(spec, {})["processes"], 1)
        for key, value in (("forced_cleanup", True), ("job_empty", False)):
            changed = copy.deepcopy(good)
            changed[key] = value
            dump(receipt, {"passed": True, "native": changed})
            spec["delivery_sessions"] = [pinned(receipt, selectors=["/native"])]
            self.rejects(lambda: E.check_delivery_sessions(spec, {}))

    def test_source_only_two_position_arguments_are_supported(self):
        p, s = self.make()
        s["rebuild"]["args"] = ["{source_zip}", "{output}"]
        dump(p, s)
        self.assertEqual(C.check_spec(p)["spec"]["rebuild"]["args"], ["{source_zip}", "{output}"])

    def test_legacy_native_zero_requires_real_job_close_and_explicit_false_rejected(self):
        native = {"desktop": "owned_never_activated", "activated": False, "forced_cleanup": False,
                  "active_before_cleanup": 0, "input_desktop_unchanged": True, "desktop_handle_released": True,
                  "handle_close_results": [{"kind": "job", "returned": True}],
                  "processes": [{"natural_exit": True, "exit_code": 1, "expected_exit": "nonzero", "exit_matched": True}]}
        def check(value):
            p = dump(self.folder / "legacy.json", {"passed": True, "native": value})
            return E.check_delivery_sessions({"delivery_sessions": [pinned(p, selectors=["/native"])]},
                                             {"checks": {"native_sessions": 1}})
        self.assertEqual(check(native)["legacy_zero_and_job_closed_sessions"], 1)
        for field, val in (("job_empty", False), ("active_before_cleanup", 1), ("active_before_cleanup", False),
                           ("handle_close_results", []), ("desktop_handle_released", False)):
            with self.subTest(field=field, value=val):
                self.rejects(lambda: check({**native, field: val}))
        bad = copy.deepcopy(native)
        bad["processes"][0]["exit_code"] = 0
        self.rejects(lambda: check(bad))

    def test_same_target_native_links_reject_missing_build_provenance(self):
        p, s = self.make(46)
        full = C.check_spec(p)
        e = {"schema": 1, "kind": "cumulative_target_artifact_links", "version": 46,
             "target_root": str(self.folder / "external-target"), "build_runs": {},
             "target_artifacts": C.load(s["artifact_evidence"]["path"])["target_artifacts"]}
        self.rejects(lambda: E.check_cumulative_artifacts(e, s, full["product"], full["base"], full["installer_sha256"]))

    def test_tools_new_identity_accepts_only_six_exact_document_links(self):
        targets = ["docs/downloads/trial-1.zip", "docs/downloads/source-1.zip", "docs/downloads/tools-2.zip",
                   "tools/preview46/rebuild_source.py", "tools/preview46/receipts/delivery.json"]
        oldraw = b"\n".join(f"[link{i}](file:///private/qa/archive{i}.zip)".encode() for i in range(5))
        newraw = oldraw
        replacements = []
        for i, target in enumerate(targets):
            old = f"file:///private/qa/archive{i}.zip"
            new = target[5:] if target.startswith("docs/") else "../" + target
            replacements.append({"before": old, "after": new, "count": 1})
            newraw = newraw.replace(old.encode(), new.encode())
        oldreadme, newreadme = b"Use tools-1.zip.", b"Use tools-2.zip."
        oldzip = put(self.folder / "tools-1.zip", zip_bytes({"docs/preview-46.md": oldraw, "tools/preview46/README.md": oldreadme}))
        newzip = put(self.folder / "tools-2.zip", zip_bytes({"docs/preview-46.md": newraw, "tools/preview46/README.md": newreadme}))
        a = dump(self.folder / "adaptation.json", {"schema": 1, "kind": "exact_carrier_link_adaptation", "version": 46,
                "delivery_sha256": "a" * 64, "tools_sha256": C.file_sha(newzip), "original_tools": pinned(oldzip),
                "edits": [{"member": "docs/preview-46.md", "before_sha256": C.sha(oldraw), "after_sha256": C.sha(newraw),
                           "replacements": replacements},
                          {"member": "tools/preview46/README.md", "before_sha256": C.sha(oldreadme), "after_sha256": C.sha(newreadme),
                           "replacements": [{"before": "tools-1.zip", "after": "tools-2.zip", "count": 1}]}]})
        s = {"version": 46, "delivery": {"sha256": "a" * 64}, "archive_adaptation": pinned(a),
             "archives": [{"role": "trial", "sha256": "t", "repository_path": targets[0]},
                          {"role": "source", "sha256": "s", "repository_path": targets[1]},
                          {"role": "tools", **pinned(newzip), "repository_path": targets[2]}],
             "published_receipts": [{"repository_path": targets[4]}], "rebuild": {"member": targets[3]},
             "archive_claims": {role: "/" + role for role in ("trial", "source", "tools")}}
        records = {"tools": C.zip_inventory(newzip.read_bytes())}
        E.check_archive_bindings(s, {"trial": "t", "source": "s", "tools": C.file_sha(oldzip)}, records)
        for bad in ("https://example.com/else.zip", "downloads/other.zip", "../../private/qa/file.zip"):
            self.rejects(lambda: E.adaptation_target(bad, "docs/preview-46.md", s))
        v = C.load(a)
        v["edits"][0]["replacements"][0]["count"] = 2
        dump(a, v)
        s["archive_adaptation"] = pinned(a)
        self.rejects(lambda: E.check_archive_bindings(s, {"trial": "t", "source": "s", "tools": C.file_sha(oldzip)}, records))


class PairedInstaller48Tests(LocalCase):
    def prepared(self):
        path, spec = self.make(48)
        root, base = Path(spec["product_root"]), Path(spec["base_root"])
        put(base / "harbor-update-installer.exe", b"CONTRACT OLD INSTALLER47")
        rows = []
        for number, product, key in ((47, base, "base_verified"), (48, root, "verified")):
            digest = C.file_sha(product / "harbor-update-installer.exe")
            native = dump(product / "update46-native/update46-product-verified.json", {
                "kind": "actual_cumulative_update46_product", "passed": True,
                "exe_sha256": C.file_sha(product / "HarborDock.exe"), "installer_sha256": digest,
                "fixture_sha256": {"harbor-update-installer.exe": digest},
                "side_by_side_installer": str(product / "harbor-update-installer.exe"), "direct_process_count": 1,
                "actual_processes": [{"label": "native", "command": [str(product / "HarborDock.exe"), "--updates-check"],
                                      "exit_code": 0, "natural_exit": True, "forced_cleanup": False}]})
            rows.append({"version": number, "member": f"{number}/harbor-update-installer.exe", "frozen_root": str(product),
                         "artifact": pinned(product / "harbor-update-installer.exe"), "verified": spec[key],
                         "native_stage": pinned(product / "update46-native/receipt.json"), "native": pinned(native)})
        proof = dump(self.folder / "public47-proof.json", {"kind": "harbordock_fixed_publication45_48", "version": 47,
            "repository": C.REMOTE, "branch": C.BRANCH, "commit": spec["expected_head"],
            "product_sha256": C.file_sha(base / "HarborDock.exe"), "installer_sha256": rows[0]["artifact"]["sha256"],
            "release_qualification": False})
        trial = next(r for r in spec["archives"] if r["role"] == "trial")
        self.entries = {f"{n}/{leaf}": (product / leaf).read_bytes() for n, product in ((47, base), (48, root))
                        for leaf in ("HarborDock.exe", "harbor-update-installer.exe")}
        archive = put(trial["path"], zip_bytes(self.entries))
        trial.update(pinned(archive), repository_path="docs/downloads/HarborDock-preview48-47-trial-1.zip",
                     paired_installers48={"schema": 1, "version": 48, "members": rows,
                                          "base_publication": {"commit": spec["expected_head"], "proof": pinned(proof)}})
        release = next(r for r in spec["release_files"] if r["origin"] == str(archive))
        release.update(path=trial["repository_path"], sha256=trial["sha256"], bytes=trial["bytes"])
        d = C.load(spec["delivery"]["path"])
        d["archives"]["trial"] = trial["sha256"]
        dump(spec["delivery"]["path"], d)
        spec["delivery"] = pinned(spec["delivery"]["path"])
        spec["delivery_sessions"] = [{**spec["delivery"], "selectors": ["/execution"]}]
        for r in spec["published_receipts"]:
            if r["path"] == spec["delivery"]["path"]:
                r.update(spec["delivery"])
        for r in spec["release_files"]:
            if r["origin"] == spec["delivery"]["path"]:
                r.update(sha256=spec["delivery"]["sha256"], bytes=spec["delivery"]["bytes"])
        dump(path, spec)
        return path, spec

    def verify(self, spec, entries=None):
        trial = spec["archives"][0]
        return C.verify_zip(zip_bytes(self.entries if entries is None else entries), trial, {},
            spec["artifacts"]["exe"]["sha256"], C.load(spec["base_verified"]["path"])["exe_sha256"],
            spec["artifacts"]["installer"]["sha256"])

    def test_48_two_frozen_installers_accept_make_spec_and_portable_archive_row(self):
        path, spec = self.prepared()
        full = C.check_spec(path)
        self.assertEqual(len(self.verify(spec)), 4)
        built = M.build(request_from_spec(spec))
        self.assertEqual(built["archives"], spec["archives"])
        C.check_spec(dump(self.folder / "generated48.json", built))
        # 原readback只携带archive row；此门禁只读下载字节及声明，不打开历史本地产品。
        trial = full["archives"][0]
        with patch.object(C, "pin", side_effect=AssertionError("readback must use carried pins")), \
             patch.object(C, "load", side_effect=AssertionError("readback must not read old products")):
            C.verify_zip(zip_bytes(self.entries), trial, {}, full["product"]["exe_sha256"], full["base"]["exe_sha256"], full["installer_sha256"])

    def test_two_installers_undeclared_and_45_46_47_declarations_rejected(self):
        _, original = self.prepared()
        spec = copy.deepcopy(original)
        del spec["archives"][0]["paired_installers48"]
        self.rejects(lambda: self.verify(spec))
        for n in (45, 46, 47):
            spec = copy.deepcopy(original)
            spec["version"] = n
            self.rejects(lambda: C.check_paired_installers48(spec, spec["archives"][0], {}, {}, "unused"))
            request = request_from_spec(spec)
            request["integration"] = spec["verified"]["path"]
            self.rejects(lambda: M.build(request))

    def test_wrong_member_version_root_hash_bytes_shape_rejected(self):
        _, original = self.prepared()
        for key, value in (("version", 46), ("member", "47/../harbor-update-installer.exe"),
                           ("frozen_root", str(self.folder)), ("extra", True)):
            spec = copy.deepcopy(original)
            spec["archives"][0]["paired_installers48"]["members"][0][key] = value
            self.rejects(lambda: self.verify(spec))
        for key, value in (("sha256", "0" * 64), ("bytes", 1), ("bytes", True), ("path", "relative.exe")):
            spec = copy.deepcopy(original)
            spec["archives"][0]["paired_installers48"]["members"][0]["artifact"][key] = value
            self.rejects(lambda: self.verify(spec))
            self.rejects(lambda: M.build(request_from_spec(spec)))
        for key, value in (("version", 47), ("members", []), ("extra", True)):
            spec = copy.deepcopy(original)
            spec["archives"][0]["paired_installers48"][key] = value
            self.rejects(lambda: self.verify(spec))

    def test_wrong_archive_role_path_missing_member_and_extra_exe_rejected(self):
        _, spec = self.prepared()
        for entries in ({k: v for k, v in self.entries.items() if not k.startswith("47/harbor-update")},
                        {**self.entries, "other.exe": b"not allowed"},
                        {**self.entries, "48/HarborDock.exe": b"wrong"},
                        {**self.entries, "47/harbor-update-installer.exe": b"wrong"}):
            self.rejects(lambda: self.verify(spec, entries))
        for key, value in (("role", "tools"), ("repository_path", "docs/downloads/HarborDock-preview47-46-trial-1.zip")):
            bad = copy.deepcopy(spec)
            bad["archives"][0][key] = value
            self.rejects(lambda: self.verify(bad))

    def test_wrong_native_stage_detail_and_public_proof_rejected(self):
        path, original = self.prepared()
        for member_index in (0, 1):
            row = original["archives"][0]["paired_installers48"]["members"][member_index]
            native = C.load(row["native"]["path"])
            for key, value in (("installer_sha256", "0" * 64), ("exe_sha256", "0" * 64),
                               ("side_by_side_installer", str(self.folder / "other.exe")), ("passed", False)):
                spec = copy.deepcopy(original)
                changed = dump(self.folder / f"detail-{member_index}-{key}.json", {**native, key: value})
                # 同一路径的真实detail原件在临时夹具中修改，更新pin后仍必须拒收。
                real = Path(row["native"]["path"])
                before = real.read_bytes()
                put(real, changed.read_bytes())
                spec["archives"][0]["paired_installers48"]["members"][member_index]["native"] = pinned(real)
                dump(path, spec)
                self.rejects(lambda: C.check_spec(path))
                put(real, before)
        spec = copy.deepcopy(original)
        spec["archives"][0]["paired_installers48"]["members"][0]["native_stage"] = original["verified"]
        dump(path, spec)
        self.rejects(lambda: C.check_spec(path))
        proof_path = Path(original["archives"][0]["paired_installers48"]["base_publication"]["proof"]["path"])
        proof = C.load(proof_path)
        dump(proof_path, {**proof, "installer_sha256": "0" * 64})
        spec = copy.deepcopy(original)
        spec["archives"][0]["paired_installers48"]["base_publication"]["proof"] = pinned(proof_path)
        dump(path, spec)
        self.rejects(lambda: C.check_spec(path))

    def test_exact_48_six_link_adapter_accepts_and_rejects_any_other_edit(self):
        leaves = ["HarborDock-preview48-47-trial-1.zip", "HarborDock-preview48-development-source-1.zip", "HarborDock-preview48-delivery-tools-2.zip"]
        old, new, edits = {}, {}, []
        for member in ("docs/preview-48.md", "tools/preview48/README.md"):
            doc = member.startswith("docs/")
            replacements = [{"before": ("../downloads/" if doc else "../../downloads/") + leaf.replace("tools-2.zip", "tools-1.zip"),
                "after": ("downloads/" if doc else "../../docs/downloads/") + leaf, "count": 1,
                "repository_path": "docs/downloads/" + leaf} for leaf in leaves]
            old[member] = "\n".join(r["before"] for r in replacements).encode()
            new[member] = "\n".join(r["after"] for r in replacements).encode()
            edits.append({"member": member, "before_sha256": C.sha(old[member]), "after_sha256": C.sha(new[member]), "replacements": replacements})
        old["unchanged.txt"] = new["unchanged.txt"] = b"preserve"
        old_zip = put(self.folder / "HarborDock-preview48-delivery-tools-1.zip", zip_bytes(old))
        new_zip = put(self.folder / leaves[2], zip_bytes(new))
        adaptation = {"schema": 1, "kind": "exact_carrier_link_adaptation", "version": 48, "delivery_sha256": "a" * 64,
                       "original_tools": pinned(old_zip), "tools_sha256": C.file_sha(new_zip), "edits": edits}
        a = dump(self.folder / "adaptation48.json", adaptation)
        spec = {"version": 48, "delivery": {"sha256": "a" * 64}, "archive_adaptation": pinned(a),
                "archives": [{"role": role, "repository_path": "docs/downloads/" + leaf,
                              **(pinned(new_zip) if role == "tools" else {"sha256": role})}
                             for role, leaf in zip(("trial", "source", "tools"), leaves)],
                "archive_claims": {r: "/" + r for r in ("trial", "source", "tools")}}
        delivery = {"trial": "trial", "source": "source", "tools": C.file_sha(old_zip)}
        inv = {"tools": C.zip_inventory(new_zip.read_bytes())}
        E.check_archive_bindings(spec, delivery, inv)
        for key, value in (("count", 2), ("after", "https://example.com/download.zip"), ("before", "unrelated")):
            bad = copy.deepcopy(adaptation)
            bad["edits"][0]["replacements"][0][key] = value
            dump(a, bad)
            spec["archive_adaptation"] = pinned(a)
            self.rejects(lambda: E.check_archive_bindings(spec, delivery, inv))
        dump(a, adaptation)
        spec["archive_adaptation"] = pinned(a)
        changed_inv = {"tools": {**inv["tools"], "unchanged.txt": "0" * 64}}
        self.rejects(lambda: E.check_archive_bindings(spec, delivery, changed_inv))


class PathZipTests(LocalCase):
    def test_path_traversal_and_windows_names(self):
        for name in ("../x", "/x", "a/../b", "a//b", "a\\b", "A:x", "a/*", "a/NUL.txt", ".git/config", "a./b", "a\n"):
            with self.subTest(name=name):
                self.rejects(lambda: C.safe_path(name))

    def test_case_and_parent_collisions(self):
        for names in (("a", "A"), ("a", "a/b"), ("a/x", "A")):
            self.rejects(lambda: C.unique_paths(names))

    def test_zip_duplicate_case_and_symlink(self):
        for entries in ({"a": b"a", "A": b"b"}, {"../escape": b"x"}):
            self.rejects(lambda: C.zip_inventory(zip_bytes(entries)))
        data = io.BytesIO()
        with zipfile.ZipFile(data, "w") as z:
            i = zipfile.ZipInfo("link")
            i.external_attr = (0o120777 << 16)
            z.writestr(i, "outside")
        self.rejects(lambda: C.zip_inventory(data.getvalue()))

    def test_zip_crc_is_actually_checked(self):
        data = bytearray(zip_bytes({"one.txt": b"distinct payload abcdef"}))
        z = zipfile.ZipFile(io.BytesIO(data))
        i = z.getinfo("one.txt")
        start = i.header_offset + 30 + len(i.filename.encode())
        data[start + 3] ^= 0x41
        self.rejects(lambda: C.zip_inventory(bytes(data)))

    def test_source_zip_extra_member_and_wrong_bytes(self):
        rows = {"a.rs": C.sha(b"a")}
        ar = {"role": "source", "source_prefix": "HarborDesk/"}
        for entries in ({"HarborDesk/a.rs": b"b"}, {"HarborDesk/a.rs": b"a", "extra": b"x"}):
            self.rejects(lambda: C.verify_zip(zip_bytes(entries), ar, rows, "current", "base"))

    def test_trial_two_unique_exes_and_installer_exact(self):
        cur, old, inst = C.sha(b"cur"), C.sha(b"old"), C.sha(b"installer")
        entries = {"new/HarborDock.exe": b"cur", "old/HarborDock.exe": b"old", "new/harbor-update-installer.exe": b"installer"}
        C.verify_zip(zip_bytes(entries), {"role": "trial"}, {}, cur, old, inst)
        for mutation in ({**entries, "third/HarborDock.exe": b"cur"},
                         {**entries, "new/harbor-update-installer.exe": b"other"}):
            self.rejects(lambda: C.verify_zip(zip_bytes(mutation), {"role": "trial"}, {}, cur, old, inst))


def request_from_spec(spec):
    request = {key: copy.deepcopy(spec[key]) for key in
               ("version", "expected_head", "product_root", "base_root", "delivery_claims",
                "delivery_sessions", "archive_claims", "archives", "rebuild", "support_source_paths")}
    for key in ("manifest", "delivery", "readme_block", "artifact_evidence", "integration"):
        if key in spec:
            request[key] = spec[key]["path"]
    generated = {row["repository_path"] for row in spec["published_receipts"]} | {
        row["repository_path"] for row in spec["archives"]}
    request["release_files"] = [copy.deepcopy(row) for row in spec["release_files"] if row["path"] not in generated]
    if "standalone_rebuild" in spec:
        request["standalone_rebuild"] = copy.deepcopy(spec["standalone_rebuild"])
    return request


class StandaloneRebuildTests(LocalCase):
    def declared(self, number=47, folder=None):
        path, spec = fixture(folder or self.folder, number)
        origin = put((folder or self.folder) / f"rebuild_source{number}.py", REBUILD_SCRIPT)
        declaration = {"origin": str(origin), "repository_path": f"docs/downloads/rebuild_source{number}.py",
                       "sha256": C.file_sha(origin), "bytes": origin.stat().st_size}
        spec["standalone_rebuild"] = declaration
        spec["release_files"].append({"path": declaration["repository_path"], **{
            key: declaration[key] for key in ("origin", "sha256", "bytes")}})
        dump(path, spec)
        return path, spec

    def test_exact_47_48_pin_accepts_and_generator_preserves(self):
        for number in (47, 48):
            with self.subTest(version=number):
                folder = self.folder / str(number)
                folder.mkdir()
                path, spec = self.declared(number, folder)
                full = C.check_spec(path)
                self.assertTrue(full["standalone_rebuild"]["full_bytes_equal"])
                self.assertIn(spec["standalone_rebuild"]["repository_path"], full["payloads"])
                generated = M.build(request_from_spec(spec))
                self.assertEqual(generated["standalone_rebuild"], spec["standalone_rebuild"])
                C.check_spec(dump(folder / "generated.json", generated))

    def test_no_declaration_and_extra_download_python_rejected(self):
        path, spec = self.declared()
        original = copy.deepcopy(spec)
        del spec["standalone_rebuild"]
        dump(path, spec)
        self.rejects(lambda: C.check_spec(path))
        self.rejects(lambda: M.build(request_from_spec(spec)))
        for extra in ("docs/downloads/extra.py", "docs/downloads/extra.PY"):
            spec = copy.deepcopy(original)
            spec["release_files"].append({**spec["release_files"][-1], "path": extra})
            dump(path, spec)
            self.rejects(lambda: C.check_spec(path))

    def test_45_46_declaration_and_wrong_47_path_rejected(self):
        for number in (45, 46, 47):
            folder = self.folder / str(number)
            folder.mkdir()
            path, spec = self.declared(number, folder)
            for name in ((f"docs/downloads/rebuild_source{number}.py",) if number != 47 else
                         ("docs/downloads/rebuild_source48.py", "docs/downloads/rebuild_source47-other.py",
                          "docs/downloads/Rebuild_source47.py", "docs/downloads/../rebuild_source47.py")):
                spec["standalone_rebuild"]["repository_path"] = name
                spec["release_files"][-1]["path"] = name
                dump(path, spec)
                self.rejects(lambda: C.check_spec(path))
                self.rejects(lambda: M.build(request_from_spec(spec)))

    def test_wrong_hash_length_shape_and_origin_are_not_recomputed(self):
        path, original = self.declared()
        for key, value in (("sha256", "0" * 64), ("bytes", len(REBUILD_SCRIPT) + 1),
                           ("bytes", True), ("origin", "relative.py"), ("extra", "unapproved")):
            with self.subTest(field=key, value=value):
                spec = copy.deepcopy(original)
                spec["standalone_rebuild"][key] = value
                dump(path, spec)
                self.rejects(lambda: C.check_spec(path))
                self.rejects(lambda: M.build(request_from_spec(spec)))
        for key in ("origin", "sha256", "bytes", "repository_path"):
            spec = copy.deepcopy(original)
            del spec["standalone_rebuild"][key]
            dump(path, spec)
            self.rejects(lambda: C.check_spec(path))

    def test_different_full_bytes_and_wrong_tools_member_rejected(self):
        path, spec = self.declared()
        original = copy.deepcopy(spec)
        changed = REBUILD_SCRIPT.replace(b"assert a.source_only", b"assert a.source_onlz")
        self.assertEqual(len(changed), len(REBUILD_SCRIPT))
        put(spec["standalone_rebuild"]["origin"], changed)
        spec["standalone_rebuild"]["sha256"] = C.sha(changed)
        spec["release_files"][-1]["sha256"] = C.sha(changed)
        dump(path, spec)
        self.rejects(lambda: C.check_spec(path))
        self.rejects(lambda: M.build(request_from_spec(spec)))
        put(spec["standalone_rebuild"]["origin"], REBUILD_SCRIPT)
        spec = original
        spec["rebuild"]["member"] = "tools/preview48/rebuild_source.py"
        dump(path, spec)
        self.rejects(lambda: C.check_spec(path))
        self.rejects(lambda: C.check_standalone_rebuild(spec, REBUILD_SCRIPT))
        spec["rebuild"]["member"] = f"tools/preview47/rebuild_source.py"
        spec["rebuild"]["sha256"] = "0" * 64
        dump(path, spec)
        self.rejects(lambda: C.check_spec(path))

    def test_release_missing_wrong_binding_and_collision_rejected(self):
        path, original = self.declared()
        other = put(self.folder / "same-bytes-different-origin.py", REBUILD_SCRIPT)
        variants = []
        absent = copy.deepcopy(original)
        absent["release_files"].pop()
        variants.append(absent)
        for key, value in (("origin", str(other)), ("sha256", "0" * 64), ("bytes", len(REBUILD_SCRIPT) - 1)):
            changed = copy.deepcopy(original)
            changed["release_files"][-1][key] = value
            variants.append(changed)
        collision = copy.deepcopy(original)
        collision["release_files"].append(copy.deepcopy(collision["release_files"][-1]))
        variants.append(collision)
        for spec in variants:
            dump(path, spec)
            self.rejects(lambda: C.check_spec(path))


class PublishedReceiptTests(LocalCase):
    def prepared(self):
        _, spec = self.make(47)
        request = request_from_spec(spec)
        request["receipt_paths"] = {"verified": "tools/preview47/receipts/cumulative-verified.json"}
        origin = dump(self.folder / "carrier-total.json", {"schema": 1, "passed": True, "kind": "contract_only"})
        row = pinned(origin, repository_path="tools/preview47/receipts/verified.json")
        request["published_receipts"] = [row]
        request["release_files"].append({"path": row["repository_path"], "origin": row["path"],
                                         "sha256": row["sha256"], "bytes": row["bytes"]})
        return request

    def test_extra_public_receipt_pin_keeps_unique_exact_release(self):
        request = self.prepared()
        spec = M.build(request)
        self.assertEqual(spec["published_receipts"][-1], request["published_receipts"][0])
        full = C.check_spec(dump(self.folder / "with-total.json", spec))
        name = request["published_receipts"][0]["repository_path"]
        self.assertEqual(full["payloads"][name]["sha256"], request["published_receipts"][0]["sha256"])
        self.assertEqual(sum(row["path"] == name for row in spec["release_files"]), 1)

    def test_extra_public_receipt_wrong_pin_missing_and_conflict_rejected(self):
        original = self.prepared()
        other = put(self.folder / "same-receipt-other-origin.json", Path(original["published_receipts"][0]["path"]).read_bytes())
        for key, value in (("sha256", "0" * 64), ("bytes", 0), ("path", str(other)),
                           ("repository_path", "tools/preview47/receipts/missing.json")):
            request = copy.deepcopy(original)
            request["published_receipts"][0][key] = value
            self.rejects(lambda: M.build(request))
        request = copy.deepcopy(original)
        request["release_files"].pop()
        self.rejects(lambda: M.build(request))
        request = copy.deepcopy(original)
        request["published_receipts"].append(copy.deepcopy(request["published_receipts"][0]))
        self.rejects(lambda: M.build(request))
        request = copy.deepcopy(original)
        request["release_files"][-1]["sha256"] = "0" * 64
        self.rejects(lambda: M.build(request))

    def test_complete_spec_receipt_length_and_duplicate_path_rejected(self):
        original = M.build(self.prepared())
        for key, value in (("bytes", original["published_receipts"][-1]["bytes"] + 1), ("sha256", "0" * 64)):
            spec = copy.deepcopy(original)
            spec["published_receipts"][-1][key] = value
            path = dump(self.folder / (key + ".json"), spec)
            self.rejects(lambda: C.check_spec(path))
        original["published_receipts"].append(copy.deepcopy(original["published_receipts"][-1]))
        self.rejects(lambda: C.check_spec(dump(self.folder / "duplicate.json", original)))


def staged_fixture(full, folder):
    raws = {n: Path(row["origin"]).read_bytes() for n, row in full["payloads"].items()}
    raws["README.md"] = b"<!-- cumulative-release -->\nrelease\n<!-- /cumulative-release -->"
    files = G.rows_for(raws)
    stage = {"schema": 1, "kind": "harbordock_exact_raw_index", "passed": True, "version": full["version"],
             "spec_sha256": full["spec_sha256"], "parent": "1" * 40, "repo": str(folder / "repo"),
             "index": str(put(folder / "raw.index", b"CONTRACT INDEX")), "protected": {},
             "files": files, "changed_paths": sorted(raws), "normalization_paths": []}
    stage["index_sha256"] = C.file_sha(stage["index"])
    return stage, raws


class GitTests(LocalCase):
    def test_real_isolated_git_raw_index_and_worktree_guard(self):
        repo = self.folder / "isolated-repo"
        repo.mkdir()
        G.git(repo, "init", "--initial-branch=" + C.BRANCH)
        G.git(repo, "remote", "add", "origin", C.REMOTE)
        G.git(repo, "config", "core.autocrlf", "false")
        G.git(repo, "config", "core.safecrlf", "false")
        original = {"README.md": b"prefix\n<!-- cumulative-release -->\nold\n<!-- /cumulative-release -->\nsuffix\n",
                    ".gitattributes": b"*.txt text\n", "dirty.rs": b"tracked\n", "Cargo.toml": b"[workspace]\n"}
        for name, raw in original.items():
            put(repo / name, raw)
            blob = G.text(repo, "hash-object", "-w", "--stdin", data=raw)
            G.git(repo, "update-index", "--add", "--cacheinfo", "100644", blob, name)
        tree = G.text(repo, "write-tree")
        # 直接写合成的本地 Git object 作为测试父树；不执行 commit/commit-tree/push。
        raw_commit = (f"tree {tree}\nauthor Contract Fixture <fixture@local> 0 +0000\n"
                      f"committer Contract Fixture <fixture@local> 0 +0000\n\ncontract parent\n").encode()
        parent = G.text(repo, "hash-object", "-t", "commit", "-w", "--stdin", data=raw_commit)
        G.git(repo, "update-ref", "refs/heads/" + C.BRANCH, parent)
        G.empty_index(repo)
        put(repo / "dirty.rs", b"unrelated work in progress\r\n")
        put(repo / "README.md", b"concurrent dirty README stays byte exact\n")
        origin = put(self.folder / "payload-crlf.txt", b"one\r\ntwo\r\n")
        block = put(self.folder / "release-block.md", b"<!-- cumulative-release -->\nnew\n<!-- /cumulative-release -->")
        full = {"spec": {"expected_head": parent, "readme_block": pinned(block)}, "version": 45,
                "spec_sha256": "1" * 64, "payloads": {"docs/release.txt": {"origin": str(origin), "sha256": C.file_sha(origin), "bytes": origin.stat().st_size}}}
        staged = G.prepare_stage(full, repo, self.folder / "stage")
        self.assertEqual(staged["normalization_paths"], ["docs/release.txt"])
        G.check_stage(full, repo, self.folder / "stage/staged.json")
        self.assertEqual((repo / "dirty.rs").read_bytes(), b"unrelated work in progress\r\n")
        self.assertEqual((repo / "README.md").read_bytes(), b"concurrent dirty README stays byte exact\n")
        self.assertFalse((repo / "docs/release.txt").exists())
        self.assertEqual(G.git(repo, "cat-file", "blob", ":docs/release.txt", index=staged["index"]), origin.read_bytes())
        attrs = G.git(repo, "cat-file", "blob", ":.gitattributes", index=staged["index"])
        self.assertTrue(attrs.startswith(original[".gitattributes"]))
        self.assertIn(b'"docs/release.txt" -text whitespace=cr-at-eol\n', attrs)
        # Git reads attributes from W unless explicitly bound to a tree.  The
        # proposed raw index contains the precise CRLF rule; W intentionally
        # retains the parent rule and concurrent dirty bytes.
        stage_digest = C.file_sha(staged["index"])
        attribute_index = put(self.folder / "attribute-check.index", Path(staged["index"]).read_bytes())
        attribute_tree = G.text(repo, "write-tree", index=attribute_index)
        self.assertEqual(G.git(repo, "--attr-source=" + attribute_tree, "diff", "--cached", "--check",
                               index=staged["index"]), b"")
        self.assertEqual(C.file_sha(staged["index"]), stage_digest)
        self.assertEqual((repo / ".gitattributes").read_bytes(), original[".gitattributes"])
        G.check_stage(full, repo, self.folder / "stage/staged.json")
        G.empty_index(repo)
        self.assertEqual(G.text(repo, "rev-parse", "HEAD"), parent)
        dump(self.folder / "real-git-result.json", {"passed": True, "synthetic_parent": parent,
             "stage": str(self.folder / "stage/staged.json"), "original_index_empty": True,
             "commit_command_executed": False, "push": False, "worktree_bytes_preserved": True})

    def test_readme_only_marked_block_changes(self):
        original = b"dirty prefix\r\n<!-- cumulative-release -->\r\nold\r\n<!-- /cumulative-release -->\r\ndirty suffix\r\n"
        result = G.patch_readme(original, b"<!-- cumulative-release -->\nnew\n<!-- /cumulative-release -->")
        self.assertTrue(result.startswith(b"dirty prefix\r\n"))
        self.assertTrue(result.endswith(b"\r\ndirty suffix\r\n"))
        self.rejects(lambda: G.patch_readme(b"no marker", b"x"))

    def test_verify_index_reads_every_blob_and_exact_paths(self):
        raws = {"a": b"one\r\n", "b": b"two\n"}
        files = G.rows_for(raws)
        def fake(repo, *args, **kw):
            if args[0] == "diff": return b"a\0b\0"
            if args[0] == "cat-file": return raws[args[-1][1:]]
            if args[0] == "ls-files": return b"100644 blob 0\tpath"
            raise AssertionError(args)
        with patch.object(G, "git", side_effect=fake) as calls:
            G.verify_index(self.folder, self.folder / "index", "1" * 40, files, ["a", "b"])
            self.assertEqual(sum(c.args[1] == "cat-file" for c in calls.call_args_list), 2)
        with patch.object(G, "git", return_value=b"a\0b\0outside\0"):
            self.rejects(lambda: G.verify_index(self.folder, "index", "1" * 40, files, ["a", "b"]))

    def test_index_wrong_blob_rejected(self):
        files = G.rows_for({"a": b"correct"})
        def fake(repo, *args, **kw):
            return b"a\0" if args[0] == "diff" else b"wrong"
        with patch.object(G, "git", side_effect=fake):
            self.rejects(lambda: G.verify_index(self.folder, "index", "1" * 40, files, ["a"]))

    def test_protected_dirty_deleted_and_untracked_target_state(self):
        put(self.folder / "dirty.rs", b"dirty original")
        protected = {"dirty.rs": G.path_state(self.folder / "dirty.rs"), "future.txt": G.path_state(self.folder / "future.txt")}
        G.guard(self.folder, protected)
        put(self.folder / "future.txt", b"concurrent")
        self.rejects(lambda: G.guard(self.folder, protected))
        (self.folder / "future.txt").unlink()
        (self.folder / "dirty.rs").unlink()
        self.rejects(lambda: G.guard(self.folder, protected))

    def test_original_index_nonempty_rejected(self):
        with patch.object(G, "git", return_value=b"staged unrelated"):
            self.rejects(lambda: G.empty_index(self.folder))

    def test_seal_audits_real_blobs_before_validate_all_versions(self):
        for n in (45, 46, 47, 48):  # Original complete fixtures; 49 has its own input suite.
            sub = self.folder / str(n)
            sub.mkdir()
            p, _ = fixture(sub, n)
            full = C.check_spec(p)
            staged, raw = staged_fixture(full, sub)
            audit = {"files": staged["files"], "changed_paths": staged["changed_paths"]}
            events = []
            real_validate = G.validate_proof
            def validate(proof, binding):
                events.append("validate")
                self.assertEqual(proof["files"], audit["files"])
                return real_validate(proof, binding)
            with patch.object(G, "check_stage", return_value=staged), \
                 patch.object(G, "audit_commit", side_effect=lambda *a: events.append("audit") or audit), \
                 patch.object(G, "empty_index"), patch.object(G, "validate_proof", side_effect=validate):
                proof = G.seal(full, sub / "repo", sub / "staged.json", "2" * 40, sub / "proof.json")
            self.assertEqual(events, ["audit", "validate"])
            self.assertEqual(proof["commit"], "2" * 40)

    def test_seal_failed_audit_never_writes_proof(self):
        p, _ = self.make()
        full = C.check_spec(p)
        with patch.object(G, "check_stage", return_value={"parent": "1" * 40, "files": [], "changed_paths": []}), \
             patch.object(G, "audit_commit", side_effect=C.Error("blob failure")):
            self.rejects(lambda: G.seal(full, self.folder / "repo", "staged", "2" * 40, self.folder / "proof.json"))
        self.assertFalse((self.folder / "proof.json").exists())

    def test_proof_symbolic_commit_and_tampered_paths_rejected(self):
        p, _ = self.make()
        full = C.check_spec(p)
        stage, raw = staged_fixture(full, self.folder)
        with patch.object(G, "check_stage", return_value=stage), patch.object(G, "empty_index"), \
             patch.object(G, "audit_commit", return_value={"files": stage["files"], "changed_paths": stage["changed_paths"]}):
            proof = G.seal(full, self.folder / "repo", "staged", "2" * 40, self.folder / "proof.json")
        proof["commit"] = "HEAD"
        self.rejects(lambda: G.validate_proof(proof, full))
        proof["commit"] = "2" * 40
        proof["files"][0]["path"] = "../outside"
        self.rejects(lambda: G.validate_proof(proof, full))


class TransportTests(LocalCase):
    def test_anonymous_headers_and_no_trace_credentials(self):
        env = {"GIT_TRACE": "0", "GIT_TRACE_CURL": "1", "GIT_CURL_VERBOSE": "0", "GIT_CONFIG_VALUE_9": "old-secret"}
        with patch.dict(os.environ, env):
            actual = T.push_environment("contract-secret")
        self.assertFalse(any(k.upper().startswith("GIT_TRACE") or k.upper() == "GIT_CURL_VERBOSE" for k in actual))
        self.assertNotIn("GIT_CONFIG_VALUE_9", actual)
        req = T.anonymous_request(C.RAW + "/" + "1" * 40 + "/README.md")
        self.assertFalse({k.lower() for k, _ in req.header_items()} & {"authorization", "cookie", "proxy-authorization"})
        cmd = T.build_push_command("git.exe", self.folder, "1" * 40)
        self.assertIn("http.sslBackend=openssl", cmd)
        self.assertIn("http.version=HTTP/1.1", cmd)
        self.assertEqual(cmd[-1], "1" * 40 + ":refs/heads/" + C.BRANCH)
        self.assertNotIn("contract-secret", " ".join(cmd))
        self.assertNotIn("--force", cmd)

    def test_existing_host_credential_is_used_only_for_fixed_repository(self):
        token = "contract-host-token"
        commit = "2" * 40
        proof = {"commit": commit, "transport": {"tls_backend": "openssl", "http_version": "HTTP/1.1"}}
        secret_header = []
        def fake(command, **kwargs):
            if command[-2:] == ["credential", "fill"]:
                self.assertIn("credential.useHttpPath=false", command)
                self.assertEqual(kwargs["input"], b"protocol=https\nhost=github.com\npath=gypg/HarborDesk.git\n\n")
                raw = ("protocol=https\nhost=github.com\nusername=contract-user\npassword=" + token + "\n\n").encode()
                return T.subprocess.CompletedProcess(command, 0, raw, b"")
            self.assertEqual(command[-1], commit + ":refs/heads/" + C.BRANCH)
            self.assertIn("credential.helper=", command)
            self.assertIn("credential.useHttpPath=true", command)
            self.assertNotIn("--force", command)
            header = kwargs["env"]["GIT_CONFIG_VALUE_0"].split("basic ", 1)[1]
            secret_header.append(header)
            self.assertFalse(any(k.upper().startswith("GIT_TRACE") for k in kwargs["env"]))
            return T.subprocess.CompletedProcess(command, 0, ("ok " + token + " " + header).encode(), b"")
        output = self.folder / "scoped-push"
        with patch.object(T.subprocess, "run", side_effect=fake) as calls:
            record = T.push_fixed(self.folder, proof, output)
        self.assertTrue(record["passed"])
        self.assertEqual(calls.call_count, 2)
        public = (output / "stdout.log").read_bytes()
        self.assertNotIn(token.encode(), public)
        self.assertNotIn(secret_header[0].encode(), public)
        self.assertEqual(public.count(b"[credential-redacted]"), 2)

    def test_push_worker_reports_only_completed_real_phases_and_keeps_bounds(self):
        spec, _ = self.make(45)
        full = C.check_spec(spec)
        staged, _ = staged_fixture(full, self.folder)
        proof_path = self.folder / "push-phase-proof.json"
        audit = {"files": staged["files"], "changed_paths": staged["changed_paths"]}
        with patch.object(G, "check_stage", return_value=staged), patch.object(G, "empty_index"), \
             patch.object(G, "audit_commit", return_value=audit):
            proof = G.seal(full, self.folder / "repo", "staged", "2" * 40, proof_path)
        output = self.folder / "push-worker"
        output.mkdir()
        options = argparse.Namespace(command="push", spec=spec, out=output, repo=self.folder / "repo", proof=proof_path)
        result = {"passed": True, "exit_code": 0, "natural_exit": True, "commit": proof["commit"]}
        stream = io.StringIO()
        with patch.dict(os.environ, {"HARBOR_ALMANAC_QA_DESKTOP": "contract-never-activated"}), \
             patch.object(P, "check_spec", return_value=full), patch.object(G, "snapshot", return_value={}), \
             patch.object(G, "empty_index"), patch.object(G, "guard"), \
             patch.object(G, "audit_commit", return_value=audit) as audits, \
             patch.object(T, "push_fixed", return_value=result) as pushes, patch("sys.stdout", stream):
            self.assertEqual(P.do_worker(options), 0)
        phases = [json.loads(line) for line in stream.getvalue().splitlines()]
        self.assertEqual([row["phase"] for row in phases],
                         ["commit_audited_before_push", "git_push_natural_result", "commit_audited_after_push"])
        self.assertTrue(all(row["commit"] == proof["commit"] for row in phases))
        self.assertTrue(phases[1]["passed"])
        self.assertEqual(phases[1]["exit_code"], 0)
        self.assertEqual(audits.call_count, 2)
        self.assertEqual(pushes.call_count, 1)
        self.assertEqual(P.TIMEOUTS["push"], (180, 120))
        self.assertEqual(C.load(output / "result.json"), result)

    def test_retry_keeps_each_failed_response(self):
        files = G.rows_for({"a.txt": b"correct"})
        count = 0
        def fake(url, length, path):
            nonlocal count
            count += 1
            return b"wrong" if count == 1 else b"correct"
        paths, result = T.fetch_all({"commit": "2" * 40, "files": files}, self.folder / "downloads", fake)
        self.assertEqual(result["threads"], 4)
        self.assertEqual((self.folder / "downloads/path-0000/attempt-1.raw").read_bytes(), b"wrong")
        self.assertFalse(C.load(self.folder / "downloads/path-0000/attempt-1.json")["passed"])
        self.assertEqual(paths["a.txt"].read_bytes(), b"correct")

    def test_all_failed_retries_retained(self):
        files = G.rows_for({"a.txt": b"correct"})
        self.rejects(lambda: T.fetch_all({"commit": "2" * 40, "files": files}, self.folder / "downloads", lambda *a: b"wrong"))
        self.assertEqual(len(list((self.folder / "downloads/path-0000").glob("attempt-*.raw"))), 3)
        self.assertFalse(C.load(self.folder / "downloads/downloads.json")["passed"])

    def test_readback_calls_downloaded_source_only_and_both_versions(self):
        p, _ = self.make(46)
        full = C.check_spec(p)
        stage, raws = staged_fixture(full, self.folder)
        with patch.object(G, "check_stage", return_value=stage), patch.object(G, "empty_index"), \
             patch.object(G, "audit_commit", return_value={"files": stage["files"], "changed_paths": stage["changed_paths"]}):
            proof = G.seal(full, self.folder / "repo", "staged", "2" * 40, self.folder / "proof.json")
        def fetcher(url, length, path):
            from urllib.parse import unquote
            return raws[unquote(url.split("/" + "2" * 40 + "/", 1)[1])]
        calls = []
        def capture(command, folder, timeout, cwd=None):
            calls.append((command, timeout))
            if command[-1] == "--source-only":
                self.assertEqual(Path(command[4]).read_bytes(), REBUILD_SCRIPT)
                # 实际执行匿名响应中下载的 Python source-only 脚本；不启动测试 EXE。
                return P.run_capture(command, folder, timeout, cwd)
            version = 46 if "current" in command[0] else 45
            put(Path(folder) / "stdout.log", f"HarborDesk Dock 0.6.0-preview.{version}\n".encode())
            put(Path(folder) / "stderr.log", b"")
            return {"passed": True, "natural_exit": True, "exit_code": 0, "contract_version_fixture": True}
        out = self.folder / "readback"
        out.mkdir()
        record = P.readback_worker(full, proof, out, fetcher, capture)
        self.assertTrue(record["passed"])
        self.assertEqual(len(calls), 3)
        self.assertEqual([p["version"] for p in record["natural_version_probes"]], [46, 45])
        self.assertFalse(record["release_qualification"])


def run_contract(output):
    output = Path(output).resolve()
    C.need(not output.exists(), "契约测试要求新输出目录")
    output.mkdir(parents=True)
    global TEST_ROOT
    TEST_ROOT = output / "temporary-fixtures"
    with (output / "unittest.log").open("x", encoding="utf8") as stream:
        suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
        result = unittest.TextTestRunner(stream=stream, verbosity=2).run(suite)
    source_invoked = any(C.load(p).get("passed") is True for p in TEST_ROOT.glob("*/readback/rebuild-execution/execution.json"))
    record = {"schema": 1, "kind": "offline_publication_contract_tests", "passed": result.wasSuccessful(),
              "tests": result.testsRun, "failures": len(result.failures), "errors": len(result.errors),
              "network": False, "main_worktree_written": False, "isolated_git_raw_index_tested": True,
              "git_commit_command": False, "git_push": False,
              "cargo": False, "product_executed": False, "real_release_qualified": False,
              "actual_source_only_python_invoked": source_invoked, "log_sha256": C.file_sha(output / "unittest.log")}
    C.save_new(output / "verified.json", record)
    print(json.dumps(record, ensure_ascii=False))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    raise SystemExit(run_contract(parser.parse_args().out))
