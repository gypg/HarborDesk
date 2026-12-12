"""Lightweight copy/apply fixtures; real public-tree receipts are retained separately."""
import copy
import json
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

import replay_fix
import replay_support as support

HERE = Path(__file__).resolve().parent


class PublishedTreeReplayTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="music-hidden-replay-")
        self.root = Path(self.temp.name).resolve()
        self.assertTrue(self.root.is_relative_to(Path(tempfile.gettempdir()).resolve()))
        self.assertTrue(self.root.name.startswith("music-hidden-replay-"))
        self.addCleanup(self.temp.cleanup)
        self.source = self.root / "中文源码"
        self.source.mkdir()
        self.bundle = self.root / "工具副本"
        self.bundle.mkdir()
        patch_file = HERE / "music-hidden-only.patch"
        shutil.copyfile(patch_file, self.bundle / patch_file.name)
        text = patch_file.read_text("utf-8")
        old_members = {}
        current = None
        in_hunk = False
        for line in text.splitlines(keepends=True):
            if line.startswith("--- a/"):
                current = line[6:].strip()
                old_members[current] = []
                in_hunk = False
            elif line.startswith("@@"):
                in_hunk = True
            elif in_hunk and line[:1] in (" ", "-"):
                old_members[current].append(line[1:])
        for name, lines in old_members.items():
            target = self.source / name
            target.parent.mkdir(parents=True, exist_ok=True)
            content = "".join(lines)
            if name == replay_fix.MEMBER:
                content = "fn unchanged_interactive() {\n" + content + "    Ok(())\n}\n"
            target.write_text(content, "utf-8", newline="\n")
        dock = self.source / "crates/dock-preview/Cargo.toml"
        dock.parent.mkdir(parents=True)
        dock.write_text('[package]\nname="fixture"\nversion="0.6.0-preview.30"\n', "utf-8")
        (self.source / "邻接文件.txt").write_text("保持原字节\n", "utf-8")
        self.before = support.inventory(self.source)
        gold = self.root / "expected"
        shutil.copytree(self.source, gold)
        support.apply_patch(gold, patch_file)
        after = support.inventory(gold)
        pins = json.loads((HERE / "baselines.json").read_text("utf-8"))
        pin = copy.deepcopy(pins["versions"]["0.6.0-preview.30"])
        pin.update(file_count=len(self.before), source_digest=support.content_digest(self.before),
                   before={n: self.before[n] for n in old_members}, after={n: after[n] for n in old_members})
        pins["versions"] = {"0.6.0-preview.30": pin}
        (self.bundle / "baselines.json").write_text(json.dumps(pins), "utf-8")
        self.local = patch.object(replay_fix, "HERE", self.bundle)
        self.local.start()
        self.addCleanup(self.local.stop)

    def replay(self, output=None, **kwargs):
        return replay_fix.run_tree(self.source, output or self.root / "新输出", "0.6.0-preview.30", **kwargs)

    def test_real_two_file_patch_copies_input_and_checks_all_hashes(self):
        result = self.replay()
        self.assertEqual(result["result"], "PASS")
        self.assertEqual(result["changed_files"], sorted([replay_fix.MEMBER, replay_fix.DEPENDENCIES]))
        self.assertTrue(result["scope"]["all_existing_self_check_assertions_identical"])
        self.assertEqual(support.inventory(self.source), self.before)
        self.assertEqual((self.root / "新输出/邻接文件.txt").read_bytes(), (self.source / "邻接文件.txt").read_bytes())
        self.assertFalse(result["build_executed"])
        self.assertNotIn(str(self.root), json.dumps(result))

    def test_added_missing_and_changed_source_are_refused_before_copy(self):
        neighbor = self.source / "邻接文件.txt"
        initial = neighbor.read_bytes()
        for mode in ("add", "missing", "change"):
            with self.subTest(mode=mode):
                neighbor.write_bytes(initial)
                extra = self.source / "extra.txt"
                if extra.exists():
                    extra.unlink()
                if mode == "add":
                    extra.write_bytes(b"extra")
                elif mode == "missing":
                    neighbor.unlink()
                else:
                    neighbor.write_bytes(b"changed")
                with self.assertRaisesRegex(ValueError, "inventory/digest mismatch"):
                    self.replay()
                self.assertFalse((self.root / "新输出").exists())

    def test_existing_output_and_receipt_are_immutable(self):
        output = self.root / "used"
        output.mkdir()
        sentinel = output / "sentinel"
        sentinel.write_bytes(b"original")
        with self.assertRaisesRegex(ValueError, "already exists"):
            self.replay(output)
        self.assertEqual(sentinel.read_bytes(), b"original")
        receipt = self.root / "新输出-replay.json"
        receipt.write_bytes(b'{"result":"FAIL"}\n')
        with self.assertRaisesRegex(ValueError, "already exists"):
            self.replay()
        self.assertEqual(receipt.read_bytes(), b'{"result":"FAIL"}\n')

    def test_wrong_patch_sha_tampered_patch_and_unknown_version_fail(self):
        with self.assertRaisesRegex(ValueError, "untrusted patch"):
            self.replay(patch_sha="0" * 64)
        with self.assertRaisesRegex(ValueError, "unsupported version"):
            replay_fix.run_tree(self.source, self.root / "new", "0.6.0-preview.99")
        patch_file = self.bundle / "music-hidden-only.patch"
        patch_file.write_bytes(patch_file.read_bytes() + b"tampered\n")
        with self.assertRaisesRegex(ValueError, "SHA256 mismatch"):
            self.replay()
        self.assertFalse((self.root / "新输出").exists())

    def test_source_output_and_target_overlap_are_refused(self):
        with self.assertRaisesRegex(ValueError, "overlap"):
            self.replay(self.source / "new-output")
        with self.assertRaisesRegex(ValueError, "overlap"):
            self.replay(target=self.source / "target")
        self.assertEqual(support.inventory(self.source), self.before)

    def test_digest_is_utf8_and_order_independent(self):
        self.assertEqual(support.content_digest(self.before), support.content_digest(dict(reversed(list(self.before.items())))))
        self.assertEqual(len(support.content_digest(self.before)), 64)


if __name__ == "__main__":
    unittest.main()
