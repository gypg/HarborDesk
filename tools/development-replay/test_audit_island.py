"""Small files, real git apply, full member equality and preserved original failures."""
import copy
import difflib
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import audit_island as audit


def original_summary():
    hidden=[]
    for name,sha in (('old30',audit.ORIGINAL_OLD),('new31',audit.ORIGINAL_NEW)):
        hidden.append(dict(name=name,exe_sha256=sha,result='FAIL',operation='--music-check',
            operation_outcome='timeout_25s_before_natural_exit',failure='owned_window_message_timeout:16',
            forced_owned_cleanup=True,private_desktop_closed=True,physical_foreground_unchanged=True,
            seconds=27.25,native_playback_marker_reached=True))
    return dict(schema=1,version='0.6.0-preview.31',status=audit.STATUS,released=False,
        binary_sha256=audit.ORIGINAL_NEW,baseline_exe_sha256=audit.ORIGINAL_OLD,
        native=dict(checks_passed=18,normal_exit_count=19,forced_cleanup=False,surface='private_desktop_never_activated'),
        hidden_self_check=hidden)


class OriginalSourceAudit(unittest.TestCase):
    def fixture(self,root):
        base=root/'base';base.mkdir();original=root/'original';original.mkdir();manifest=[];diff=[];changes=[]
        with zipfile.ZipFile(original/'island31-source.zip','w') as z:
            for n in range(836):
                name=f'file{n:04}.txt';old=b'old\n' if n<822 else b''
                new=f'new {n}\n'.encode() if n<9 or n>=822 else old
                if n<822:(base/name).write_bytes(old)
                if new!=old:
                    changes.append(name)
                    diff.extend(difflib.unified_diff(old.decode().splitlines(keepends=True),new.decode().splitlines(keepends=True),
                        fromfile='a/'+name if old else '/dev/null',tofile='b/'+name))
                z.writestr('HarborDesk/'+name,new)
                manifest.append(dict(path=name,sha256=hashlib.sha256(new).hexdigest()))
        (original/'integration.patch').write_bytes(''.join(diff).encode())
        def write(name,value):(original/name).write_text(json.dumps(value),encoding='utf8')
        write('source31-manifest.json',dict(files=manifest));write('summary31.json',original_summary())
        readback=dict(result='PASS',baseline_files=822,source_files=836,full_inventory_matches=True,zip_readback_matches=True,
            integration_patch_sha256=audit.archive.digest(original/'integration.patch'),
            source_zip_sha256=audit.archive.digest(original/'island31-source.zip'),
            source_manifest_sha256=audit.archive.digest(original/'source31-manifest.json'),
            files_after={r['path']:r['sha256'] for r in manifest},changed_files=changes)
        write('patch-readback.json',readback)
        inputs={name:audit.archive.digest(original/name) for name in audit.INPUTS}
        count,digest=audit.inventory(base)
        return base,original,inputs,[dict(files=count,source_digest=digest)]

    def test_original_patch_applies_without_normalizing_and_every_file_matches(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);base,original,inputs,reference=self.fixture(root);before=audit.files(base)
            with patch.object(audit,'plan',return_value=reference),patch.dict(audit.INPUTS,inputs,clear=True):
                proof=audit.audit(base,original,root/'new')
            self.assertEqual(proof['matching_files'],836);self.assertEqual(len(proof['changed_files']),23)
            self.assertTrue(proof['patch_byte_identical_to_original'])
            self.assertEqual((root/'new/island31.patch').read_bytes(),(original/'integration.patch').read_bytes())
            self.assertEqual(before,audit.files(base))
            self.assertEqual(inputs,{name:audit.archive.digest(original/name) for name in inputs})
            self.assertEqual([r['result'] for r in proof['original_hidden_music_checks']],['FAIL','FAIL'])

    def test_bad_input_hash_rejected_before_creating_output(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);base,original,inputs,reference=self.fixture(root)
            with (original/'integration.patch').open('ab') as f:f.write(b'changed')
            with patch.object(audit,'plan',return_value=reference),patch.dict(audit.INPUTS,inputs,clear=True):
                with self.assertRaisesRegex(ValueError,'input SHA256'):audit.audit(base,original,root/'new')
            self.assertFalse((root/'new').exists())

    def test_self_consistent_but_different_archive_is_rejected_by_complete_inventory(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);base,original,inputs,reference=self.fixture(root)
            path=original/'island31-source.zip';payload={}
            with zipfile.ZipFile(path) as z:
                payload={i.filename:z.read(i) for i in z.infolist()}
            payload['HarborDesk/file0100.txt']=b'substituted\n'
            with zipfile.ZipFile(path,'w') as z:
                for name,data in payload.items():z.writestr(name,data)
            inputs[path.name]=audit.archive.digest(path)
            readback=original/'patch-readback.json';obj=json.loads(readback.read_bytes())
            obj['source_zip_sha256']=inputs[path.name];readback.write_text(json.dumps(obj),encoding='utf8')
            inputs[readback.name]=audit.archive.digest(readback)
            with patch.object(audit,'plan',return_value=reference),patch.dict(audit.INPUTS,inputs,clear=True):
                with self.assertRaisesRegex(ValueError,'archive differs'):audit.audit(base,original,root/'new')

    def test_hidden_failure_cannot_be_promoted_or_changed_to_another_pair(self):
        for mutate in (lambda r:r.update(status='PASS'),lambda r:r.update(binary_sha256='1'*64),
                       lambda r:r['hidden_self_check'][0].update(result='PASS'),
                       lambda r:r['hidden_self_check'][1].update(forced_owned_cleanup=False),
                       lambda r:r['hidden_self_check'][0].update(failure='different'),
                       lambda r:r['hidden_self_check'][0].update(seconds=0)):
            value=copy.deepcopy(original_summary());mutate(value)
            with self.assertRaises(ValueError):audit.failures(value)


if __name__=='__main__':unittest.main()
