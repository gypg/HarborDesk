"""发布工具契约；合成数据仅用于工具拒收测试，产品通过取真实回执。"""
import argparse
import io
import json
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

import config
import package
import pair
import rebuild_source

ROOT = Path(os.environ["HARBOR_BATCH_TEST_ROOT"]).resolve(strict=True)
PRODUCT = Path(os.environ["HARBOR_PRODUCT40_ROOT"]).resolve(strict=True)
OLD = PRODUCT.parent / "product39-2/HarborDock.exe"


class PackageTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.expected = package.members(PRODUCT, OLD)

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="clock40-contract-", dir=ROOT)
        self.root = Path(self.temp.name).resolve(strict=True)
        self.addCleanup(self.temp.cleanup)

    def test_real_binary_identities(self):
        self.assertEqual(config.product_identity(PRODUCT, OLD)["exe_sha256"], config.NEW_SHA)

    def test_exact_inventory_and_existing_entries(self):
        self.assertEqual(len(self.expected), 25)
        self.assertEqual(set(name for name in self.expected if name.endswith(".cmd")), set(config.COMMANDS))

    def test_launcher_checksum_coverage(self):
        sums = {row.split("  ",1)[1]:row.split("  ",1)[0] for row in self.expected["SHA256SUMS"].decode().splitlines()}
        self.assertEqual(sums, {name:config.digest(data) for name,data in self.expected.items() if name != "SHA256SUMS"})

    def test_template_modes_and_encoding(self):
        script = self.expected["Start-Trial.ps1"].decode("utf-8-sig")
        for text in ("conflicting_modes", "unexpected_trial_executable", "StandardOutputEncoding", "StandardErrorEncoding",
                     "collections_directory_requires_organizer", "FileShare]::Read", "120000", "'39'", "'40'"):
            self.assertIn(text, script)
        for mode in config.CHECKS:
            self.assertIn("[switch]$"+mode, script)

    def test_raw_cmd_routes(self):
        for name,mode in config.COMMANDS.items():
            text = self.expected[name].decode("ascii")
            self.assertIn("DisableDelayedExpansion", text)
            self.assertIn("WildcardPattern]::Escape", text)
            self.assertIn("-Version '39'" if name == "Rollback-39.cmd" else "-Version '40'", text)
            if mode:
                self.assertIn("-"+mode, text)

    def test_original_open_items_preserved(self):
        proof = json.loads((PRODUCT/"verified.json").read_bytes())
        evidence = json.loads(self.expected["evidence.json"])
        for key in ("pending_qualifications", "functional_parity_remaining", "verification_scope"):
            self.assertEqual(evidence[key],proof[key])
        self.assertFalse(evidence["release_qualification"])

    def test_control_ids_match_frozen_source(self):
        text = (PRODUCT/"source/crates/clock-widget/src/win32/ui.rs").read_text("utf8")
        self.assertIn("ids.extend(5300..5308)", text)
        self.assertEqual(len(set(config.CONTROL_IDS)), 23)
        self.assertEqual(set(config.CONTROL_IDS), {*config.BASE_CONTROL_IDS, *range(5200,5210), *range(5300,5308)})

    def test_future_fixture_has_real_wire_structure(self):
        profile = self.root/"future"
        protected=pair.seed(profile,"future")
        clock=pair.clock_root(profile)
        self.assertEqual(len(protected),7)
        a=json.loads((clock/"clock-appearance-v1.json").read_bytes())
        self.assertEqual((a["version"],len(a["lume"]),len(a["glass_board"])), (99,12,13))
        self.assertEqual(len(json.loads((clock/"clock-instances-v1.json").read_bytes())["slots"]),16)

    def test_corrupt_fixture_exact_bytes(self):
        protected=pair.seed(self.root/"corrupt","corrupt")
        self.assertEqual(len(protected),7)
        self.assertTrue(all(pair.fingerprint(Path(name)) == value for name,value in protected.items()))

    def test_legacy_paused_wire(self):
        profile=self.root/"legacy"
        pair.seed(profile,"legacy")
        value=json.loads((pair.clock_root(profile)/"clock-v1.json").read_bytes())
        self.assertEqual(value["timer"],dict(phase="paused",remaining_ms=90125))
        self.assertEqual(value["version"],1)

    def test_unknown_fixture_rejected(self):
        with self.assertRaises(Exception):pair.seed(self.root/"bad","unknown")

    def test_old_version_snapshot_excludes_compatible_timer(self):
        profile=self.root/"snap"
        root=pair.clock_root(profile);root.mkdir(parents=True)
        (root/"clock-v1.json").write_bytes(b"timer")
        (root/"clock-appearance-v1.json").write_bytes(b"appearance")
        self.assertEqual(list(pair.new_state(profile)),["clock-appearance-v1.json"])

    def test_safe_extract_preserves_bytes(self):
        archive=self.root/"trial.zip"
        package.write_zip({"a/file":b"owned"},archive)
        target=self.root/"extract"
        package.extract(archive,target,{"a/file":b"owned"})
        self.assertEqual((target/"a/file").read_bytes(),b"owned")

    def test_member_traversal_rejected(self):
        archive=self.root/"unsafe.zip"
        package.write_zip({"../outside":b"owned"},archive)
        with self.assertRaisesRegex(ValueError,"非法"):
            package.extract(archive,self.root/"extract",{"../outside":b"owned"})

    def test_case_collision_rejected(self):
        archive=self.root/"collision.zip"
        package.write_zip({"A":b"a","a":b"b"},archive)
        with self.assertRaisesRegex(ValueError,"集合"):
            package.extract(archive,self.root/"extract",{"A":b"a","a":b"b"})

    def test_changed_member_rejected(self):
        archive=self.root/"changed.zip"
        package.write_zip({"file":b"changed"},archive)
        with self.assertRaisesRegex(ValueError,"字节"):
            package.extract(archive,self.root/"extract",{"file":b"original"})

    def test_ps_literal_unicode_and_brackets(self):
        script=Path("F:/owned [40] & 'x'/Start-Trial.ps1")
        args=package.ps_args(script,self.root,"40","ClockCheck")
        self.assertEqual(args[3:5], ["-File", str(script)])
        self.assertEqual(args[5:], ["-TrialDirectory",str(self.root),"-Version","40","-ClockCheck"])

    def test_unregistered_mode_rejected(self):
        with self.assertRaises(ValueError):package.ps_args(self.root,self.root,"40","Clock; exit 0")

    def test_unregistered_cmd_rejected(self):
        with self.assertRaises(ValueError):package.cmd_args("Start-40.cmd & echo injected")

    def test_source_only_pins_real_936(self):
        self.assertEqual((rebuild_source.FILES,rebuild_source.TREE_SHA),(936,config.SOURCE_TREE))
        self.assertEqual(rebuild_source.inventory(PRODUCT/"source"),(936,config.SOURCE_TREE))

    def test_source_zip_identity_rejected_before_output(self):
        archive=self.root/"wrong-source.zip";archive.write_bytes(b"owned invalid source")
        with self.assertRaises(ValueError):rebuild_source.unpack(archive,self.root/"extract")
        self.assertFalse((self.root/"extract").exists())

    def test_rebuild_proxy_carries_direct_fixture_lld(self):
        self.assertIn('"linker-flavor=lld-link"',rebuild_source.PROXY)
        self.assertIn('"linker="',rebuild_source.PROXY)
        self.assertIn("HARBOR_QA_REAL_RUSTC",rebuild_source.PROXY)

    def test_only_explicit_shell_cache_permitted(self):
        self.assertTrue(package.permitted_check_output("profile/common/Microsoft/Windows/Caches/cversions.2.db"))
        self.assertTrue(package.permitted_check_output("profile/temp/organizer-a/result.json"))
        self.assertFalse(package.permitted_check_output("profile/common/unexpected.exe"))
        self.assertFalse(package.permitted_check_output("Microsoft/Windows/PowerShell/ModuleAnalysisCache"))
        run = SimpleNamespace(profile=self.root, env={}, receipt={})
        package.isolate_host_cache(run)
        self.assertEqual(run.env["PSModuleAnalysisCachePath"], str(self.root/"ps-cache/ModuleAnalysisCache"))
        self.assertEqual(run.receipt["powershell_module_analysis_cache"], run.env["PSModuleAnalysisCachePath"])

    def test_original_trial_member_change_rejected(self):
        (self.root/"file").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError,"原成员"):
            package.preserved_members(self.root,{"file":b"original"})

    def test_unregistered_extra_file_rejected(self):
        (self.root/"extra").write_bytes(b"extra")
        with self.assertRaisesRegex(ValueError,"未登记"):
            package.preserved_members(self.root,{})


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out",type=Path)
    args=parser.parse_args()
    out=args.out.resolve();out.mkdir(exist_ok=False)
    with (out/"tests.log").open("x",encoding="utf8") as log:
        result=unittest.TextTestRunner(stream=log,verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(PackageTests))
    config.write_json(out/"verified.json",dict(schema=1,kind="preview40_package_contracts",passed=result.wasSuccessful(),
        tests=result.testsRun,failed=len(result.failures),errors=len(result.errors),log_sha256=config.sha(out/"tests.log"),
        synthetic_products_executed=0))
    print((out/"tests.log").read_text("utf8"),flush=True)
    raise SystemExit(0 if result.wasSuccessful() else 1)
