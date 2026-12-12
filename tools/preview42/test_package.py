"""发布工具契约；真实产品身份与源码固定，构造字节用于工具拒收测试。"""
import argparse
import base64
import io
import json
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
import zipfile

import config
import package
import pair
import rebuild_source

ROOT=Path(os.environ["HARBOR_BATCH_TEST_ROOT"]).resolve(strict=True)
PRODUCT=Path(os.environ["HARBOR_PRODUCT42_ROOT"]).resolve(strict=True)
OLD=PRODUCT.parent/"product41-1/HarborDock.exe"


class PackageTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.expected=package.members(PRODUCT,OLD)

    def setUp(self):
        self.temp=tempfile.TemporaryDirectory(prefix="style42-contract-",dir=ROOT)
        self.root=Path(self.temp.name).resolve(strict=True)
        self.addCleanup(self.temp.cleanup)

    def test_real_binary_identities(self):
        self.assertEqual(config.product_identity(PRODUCT,OLD)["exe_sha256"],config.NEW_SHA)

    def test_exact_inventory_and_existing_entries(self):
        self.assertEqual(len(self.expected),28)
        self.assertEqual(set(n for n in self.expected if n.endswith(".cmd")),set(config.COMMANDS))
        self.assertEqual(len(config.COMMANDS),17)

    def test_launcher_checksum_coverage(self):
        sums=dict((s.split("  ",1)[1],s.split("  ",1)[0]) for s in self.expected["SHA256SUMS"].decode().splitlines())
        self.assertEqual(sums,{n:config.digest(b) for n,b in self.expected.items() if n!="SHA256SUMS"})

    def test_template_modes_and_encoding(self):
        script=self.expected["Start-Trial.ps1"].decode("utf-8-sig")
        for text in ("conflicting_modes","unexpected_trial_executable","StandardOutputEncoding",
                     "StandardErrorEncoding","collections_directory_requires_organizer","FileShare]::Read",
                     "300000","540000","'41'","'42'","widget_style_check_requires_42"):
            self.assertIn(text,script)
        for mode in config.CHECKS:self.assertIn("[switch]$"+mode,script)

    def test_multiline_contract_is_exact(self):
        script=self.expected["Start-Trial.ps1"].decode("utf-8-sig").replace("\r\n","\n")
        self.assertIn(config.CHECKS["WidgetStyleCheck"],script)
        self.assertEqual(len(config.CHECKS["WidgetStyleCheck"].splitlines()),3)
        self.assertIn('$observed=$stdout.GetAwaiter().GetResult().Replace("`r`n","`n").Trim()',script)
        self.assertIn('$expected=$expected.Replace("`r`n","`n").Trim()',script)
        self.assertIn('$observed -cne $expected',script)

    def test_real_native_wrapper_same_lines(self):
        text=(PRODUCT/"source/tools/widget-style42-qa/batch_check.py").read_text("utf8")
        for line in config.STYLE_LINES:self.assertIn(line,text)

    def test_raw_cmd_routes(self):
        for name,mode in config.COMMANDS.items():
            text=self.expected[name].decode("ascii")
            self.assertIn("DisableDelayedExpansion",text)
            self.assertIn("WildcardPattern]::Escape",text)
            self.assertIn("-Version '41'" if name=="Rollback-41.cmd" else "-Version '42'",text)
            if mode:self.assertIn("-"+mode,text)

    def test_old_check_set_excludes_new_cli(self):
        self.assertEqual(set(config.OLD_CHECKS),set(config.CHECKS)-{"WidgetStyleCheck"})
        self.assertEqual(len(config.OLD_CHECKS),7)

    def test_original_open_items_preserved(self):
        proof=json.loads((PRODUCT/"verified.json").read_bytes())
        evidence=json.loads(self.expected["evidence.json"])
        for key in ("pending_qualifications","functional_parity_remaining","verification_scope"):
            self.assertEqual(evidence[key],proof[key])
        self.assertFalse(evidence["release_qualification"])

    def test_control_ids_match_frozen_source(self):
        text=(PRODUCT/"source/crates/calendar-widget/src/lib.rs").read_text("utf8")
        self.assertIn("pub const DAY_COUNT: usize = 42;",text)
        self.assertEqual(len(set(config.CONSUMERS["calendar"]["controls"])),70)
        self.assertEqual(config.CONSUMERS["countdown"]["controls"],tuple(range(4800,4817)))

    def test_future_fixture_real_wire(self):
        profile=self.root/"future"
        protected=pair.seed(profile,"future")
        self.assertEqual(len(protected),6)
        for name in config.CONSUMERS:
            state=json.loads(pair.sidecar(profile,name).read_bytes())
            self.assertEqual((state["version"],len(state["appearances"])),(99,config.CONSUMERS[name]["profiles"]))

    def test_corrupt_fixture_exact_bytes(self):
        protected=pair.seed(self.root/"corrupt","corrupt")
        self.assertEqual(len(protected),6)
        self.assertTrue(all(pair.fingerprint(Path(p))==v for p,v in protected.items()))

    def test_legacy_wire_is_preserved(self):
        profile=self.root/"legacy"
        pair.seed(profile,"legacy")
        pair.legacy_kept(profile,"legacy")
        self.assertEqual(json.loads((profile/"HarborDesk/Calendar/calendar-v1.json").read_bytes())["day"],29)

    def test_style_restart_has_independent_slots(self):
        profile=self.root/"style"
        pair.seed(profile,"style-restart")
        state=json.loads(pair.sidecar(profile,"calendar").read_bytes())
        self.assertEqual(state["appearances"][0]["panel_color"],0x234567)
        self.assertEqual(state["appearances"][3]["material"],"liquid-glass")

    def test_unknown_fixture_rejected(self):
        with self.assertRaises(Exception):pair.seed(self.root/"bad","unknown")

    def test_new_state_only_tracks_added_style(self):
        profile=self.root/"snapshot"
        pair.seed(profile,"legacy")
        self.assertEqual(pair.new_state(profile),{})
        path=pair.sidecar(profile,"calendar");path.write_bytes(b"owned style")
        self.assertEqual(set(pair.new_state(profile)),{"calendar"})

    def test_safe_extract_preserves_bytes(self):
        archive=self.root/"trial.zip"
        package.write_zip({"a/file":b"owned"},archive)
        package.extract(archive,self.root/"out",{"a/file":b"owned"})
        self.assertEqual((self.root/"out/a/file").read_bytes(),b"owned")

    def test_member_traversal_rejected(self):
        archive=self.root/"bad.zip";package.write_zip({"../outside":b"x"},archive)
        with self.assertRaisesRegex(ValueError,"非法"):package.extract(archive,self.root/"out",{"../outside":b"x"})

    def test_case_collision_rejected(self):
        archive=self.root/"bad.zip";package.write_zip({"A":b"a","a":b"b"},archive)
        with self.assertRaisesRegex(ValueError,"集合"):package.extract(archive,self.root/"out",{"A":b"a","a":b"b"})

    def test_changed_member_rejected(self):
        archive=self.root/"bad.zip";package.write_zip({"file":b"changed"},archive)
        with self.assertRaisesRegex(ValueError,"字节"):package.extract(archive,self.root/"out",{"file":b"original"})

    def test_ps_literal_unicode_and_brackets(self):
        script=Path("F:/自有 [42] & 'x'/Start-Trial.ps1")
        args=package.ps_args(script,self.root,"42","WidgetStyleCheck")
        self.assertEqual(args[3:5],["-File",str(script)])
        self.assertEqual(args[5:],["-TrialDirectory",str(self.root),"-Version","42","-WidgetStyleCheck"])

    def test_unregistered_mode_rejected(self):
        with self.assertRaises(ValueError):package.ps_args(self.root,self.root,"42","Clock; exit 0")

    def test_unregistered_cmd_rejected(self):
        with self.assertRaises(ValueError):package.cmd_args("Start-42.cmd & echo injected")

    def test_source_only_pins_real_964(self):
        self.assertEqual((rebuild_source.FILES,rebuild_source.TREE_SHA),(964,config.SOURCE_TREE))
        self.assertEqual(rebuild_source.inventory(PRODUCT/"source"),(964,config.SOURCE_TREE))

    def test_source_zip_identity_rejected_before_output(self):
        archive=self.root/"wrong.zip";archive.write_bytes(b"invalid source")
        with self.assertRaises(ValueError):rebuild_source.unpack(archive,self.root/"out")
        self.assertFalse((self.root/"out").exists())

    def test_embedded_helpers_are_this_batch(self):
        with zipfile.ZipFile(io.BytesIO(base64.b85decode(rebuild_source.HELPERS))) as z:
            self.assertEqual(len(z.namelist()),5)
            for name in z.namelist():self.assertEqual(z.read(name),(package.HERE/name).read_bytes())

    def test_rebuild_proxy_carries_direct_fixture_lld(self):
        for text in ('"linker-flavor=lld-link"','"linker="',"HARBOR_QA_REAL_RUSTC"):
            self.assertIn(text,rebuild_source.PROXY)

    def test_only_explicit_shell_cache_permitted(self):
        self.assertTrue(package.permitted_check_output("profile/common/Microsoft/Windows/Caches/cversions.2.db"))
        self.assertTrue(package.permitted_check_output("profile/temp/organizer-a/result.json"))
        self.assertFalse(package.permitted_check_output("profile/common/unexpected.exe"))
        self.assertFalse(package.permitted_check_output("Microsoft/Windows/PowerShell/ModuleAnalysisCache"))
        run=SimpleNamespace(profile=self.root,env={},receipt={})
        package.isolate_host_cache(run)
        self.assertEqual(run.env["PSModuleAnalysisCachePath"],str(self.root/"ps-cache/ModuleAnalysisCache"))

    def test_original_trial_member_change_rejected(self):
        (self.root/"file").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError,"原成员"):package.preserved_members(self.root,{"file":b"original"})

    def test_unregistered_extra_file_rejected(self):
        (self.root/"extra").write_bytes(b"extra")
        with self.assertRaisesRegex(ValueError,"未登记"):package.preserved_members(self.root,{})


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument("out",type=Path)
    out=parser.parse_args().out.resolve();out.mkdir(exist_ok=False)
    with (out/"tests.log").open("x",encoding="utf8") as log:
        result=unittest.TextTestRunner(stream=log,verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(PackageTests))
    config.write_json(out/"verified.json",dict(schema=1,kind="preview42_package_contracts",passed=result.wasSuccessful(),
        tests=result.testsRun,failed=len(result.failures),errors=len(result.errors),log_sha256=config.sha(out/"tests.log"),
        synthetic_products_executed=0))
    print((out/"tests.log").read_text("utf8"),flush=True)
    raise SystemExit(0 if result.wasSuccessful() else 1)
