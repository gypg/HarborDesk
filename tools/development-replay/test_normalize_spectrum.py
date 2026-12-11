"""Exercise the exact CRLF failure with real git and reject changed original bytes."""
import difflib
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import normalize_spectrum as norm


class ByteNormalization(unittest.TestCase):
    def fixture(self,root):
        base=root/'base';base.mkdir();rows=[];record=[];src=root/'source.zip'
        with zipfile.ZipFile(src,'w') as z:
            for number in range(31):
                name=f'file{number:02}.txt';old=b'old\r\n';new=f'new {number}\n'.encode()
                (base/name).write_bytes(old);z.writestr('HarborDesk/'+name,new)
                record.append(dict(path=name,sha256=hashlib.sha256(new).hexdigest()))
                rows.append(f'diff --git a/{name} b/{name}\n')
                rows.extend(difflib.unified_diff(['old\n'],new.decode().splitlines(keepends=True),
                                                fromfile='a/'+name,tofile='b/'+name))
        original=root/'original.patch';original.write_bytes(''.join(rows).encode())
        manifest=root/'manifest.json';manifest.write_text(json.dumps(dict(files=record)),encoding='utf8')
        count,digest=norm.inventory(base)
        return base,src,original,manifest,[dict(files=count,source_digest=digest)]

    def test_universal_newline_original_is_retained_and_every_target_byte_matches(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);base,src,original,manifest,reference=self.fixture(root)
            before=original.read_bytes()
            with patch.object(norm,'plan',return_value=reference):
                proof=norm.normalize(base,src,original,manifest,root/'out')
            self.assertTrue(proof['original_patch_regenerated_byte_for_byte'])
            self.assertNotEqual(proof['original_patch_sha256'],proof['normalized_patch_sha256'])
            self.assertEqual(proof['original_check']['exit_code'],1)
            self.assertEqual(proof['matching_files'],31)
            self.assertTrue(all(r['archive_sha256']==r['readback_sha256'] for r in proof['files']))
            self.assertEqual(original.read_bytes(),before)
            self.assertTrue(all(p.read_bytes()==b'old\r\n' for p in base.iterdir()))

    def test_same_filenames_with_altered_original_patch_are_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);base,src,original,manifest,reference=self.fixture(root)
            original.write_bytes(original.read_bytes().replace(b'+new 0\n',b'+substituted\n',1))
            with patch.object(norm,'plan',return_value=reference),self.assertRaisesRegex(ValueError,'original patch bytes'):
                norm.normalize(base,src,original,manifest,root/'out')


if __name__=='__main__':unittest.main()
