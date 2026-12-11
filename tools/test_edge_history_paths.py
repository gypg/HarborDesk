"""Compile the actual harness path syntax under the filenames used by an extracted source kit."""
import os
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path


@unittest.skipUnless(os.name == 'nt', 'Windows native harness')
class HarnessPathTests(unittest.TestCase):
    def test_unicode_space_and_non_bmp_rust_and_toml(self):
        from edge_history_smoke import source_literal
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            folder = root / '源码 空格 🎵'
            folder.mkdir()
            source = folder / '模块.rs'
            source.write_text('pub fn answer() -> i32 { 42 }\n', encoding='utf8')
            literal = source_literal(source)
            self.assertEqual(Path(tomllib.loads('path = ' + literal)['path']), source)
            wrapper = root / 'main.rs'
            wrapper.write_text(f'#[path={literal}] mod owned; fn main() {{ assert_eq!(owned::answer(), 42); }}', encoding='utf8')
            exe = root / 'proof.exe'
            subprocess.run(['rustc', '--edition=2021', wrapper, '-o', exe], check=True, timeout=60)
            subprocess.run([exe], check=True, timeout=10)


if __name__ == '__main__':
    unittest.main()
