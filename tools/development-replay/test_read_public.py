"""Offline public-reader regressions; fixture patches use the real git consumer."""
import difflib
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import read_public as public
import replay


COMMIT='9f03ae4bae88d7c40b97f3556ecf4e6feed8193e'


class PublicPrefix(unittest.TestCase):
    def setUp(self):
        self.spec=json.loads((replay.HERE/'steps.json').read_bytes())

    def test_old_manifest_and_whitespace_match_current_three_step_prefix(self):
        old=dict(self.spec,steps=self.spec['steps'][:3])
        for data in (json.dumps(old).encode(),json.dumps(old,indent=4).encode()):
            self.assertEqual(public.public_prefix(data,29,replay.plan(29)),replay.plan(29))

    def test_new_endpoint_is_unavailable_from_old_commit(self):
        old=dict(self.spec,steps=self.spec['steps'][:3])
        with self.assertRaisesRegex(ValueError,'target is not'):
            public.public_prefix(json.dumps(old),30,replay.plan(30))

    def test_selected_metadata_cannot_be_substituted(self):
        for key,value in (('sha256','1'*64),('source_digest','2'*64),('files',1),('patch','other27.patch')):
            spec=json.loads(json.dumps(self.spec));spec['steps'][0][key]=value
            with self.assertRaises(ValueError):public.public_prefix(json.dumps(spec),29,replay.plan(29))
        for value in (dict(self.spec,base_commit='f'*40),dict(self.spec,scope='release')):
            with self.assertRaises(ValueError):public.public_prefix(json.dumps(value),29,replay.plan(29))

    def test_tail_is_not_used_for_a_historical_endpoint(self):
        spec=dict(self.spec,steps=self.spec['steps'][:3]+[None])
        self.assertEqual(public.public_prefix(json.dumps(spec),29,replay.plan(29)),replay.plan(29))


class AnonymousOfflineConsumer(unittest.TestCase):
    def fixture(self):
        initial=b'base\n';before=initial;steps=[];artifacts={}
        for number,name in zip(range(27,32),('capture27','settings28','theme29','spectrum30','island31')):
            after=f'development {number}\n'.encode()
            data=''.join(difflib.unified_diff(before.decode().splitlines(keepends=True),
                after.decode().splitlines(keepends=True),fromfile='a/state.txt',tofile='b/state.txt')).encode()
            signature=hashlib.sha256(json.dumps([['state.txt',hashlib.sha256(after).hexdigest()]],
                ensure_ascii=False,separators=(',',':')).encode()).hexdigest()
            filename=name+'.patch';artifacts[filename]=data
            steps.append(dict(preview=number,patch=filename,sha256=hashlib.sha256(data).hexdigest(),files=1,source_digest=signature))
            before=after
        stream=io.BytesIO()
        with zipfile.ZipFile(stream,'w') as z:z.writestr('HarborDesk-'+replay.BASE+'/state.txt',initial)
        artifacts['base.zip']=stream.getvalue()
        spec=dict(scope='development_source_only',base_commit=replay.BASE,steps=steps)
        return spec,artifacts

    def consume(self,through=None,published_steps=4,corrupt=None):
        spec,artifacts=self.fixture();artifacts['steps.json']=json.dumps(dict(spec,steps=spec['steps'][:published_steps])).encode()
        if corrupt:artifacts[corrupt]+=b'corruption'
        fetched=[]
        def fetch(url,path,limit):
            self.assertTrue(url.startswith('https://codeload.github.com/gypg/HarborDesk/zip/'+replay.BASE)
                or url.startswith('https://raw.githubusercontent.com/gypg/HarborDesk/'+COMMIT+'/tools/development-replay/'))
            name='base.zip' if 'codeload.github.com' in url else url.rsplit('/',1)[1]
            fetched.append(name);self.assertLessEqual(len(artifacts[name]),limit)
            with path.open('xb') as f:f.write(artifacts[name])
        with tempfile.TemporaryDirectory() as d,patch.object(public,'fetch',fetch),patch.object(public,'plan',lambda v:replay.select_steps(spec,v)):
            args=() if through is None else (through,)
            result=public.check(COMMIT,Path(d)/'new',*args)
            self.assertEqual(json.loads((Path(d)/'new/public-receipt.json').read_bytes()),result)
            return result,fetched

    def test_default_historical_commit_fetches_only_three_patches(self):
        result,fetched=self.consume(published_steps=3)
        self.assertEqual(result['matching_versions'],[27,28,29]);self.assertEqual(len(fetched),5)
        self.assertNotIn('spectrum30.patch',fetched)

    def test_new_manifest_still_defaults_to_old_three_steps(self):
        result,fetched=self.consume(published_steps=5)
        self.assertEqual(result['matching_versions'],[27,28,29]);self.assertNotIn('spectrum30.patch',fetched)
        self.assertNotIn('island31.patch',fetched)

    def test_explicit_four_step_endpoint_applies_real_patches(self):
        result,fetched=self.consume(30)
        self.assertEqual(result['matching_versions'],[27,28,29,30]);self.assertEqual(fetched[-1],'spectrum30.patch')

    def test_explicit_five_step_endpoint_applies_real_patches_and_keeps_old_prefix(self):
        result,fetched=self.consume(31,published_steps=5)
        self.assertEqual(result['matching_versions'],[27,28,29,30,31]);self.assertEqual(fetched[-1],'island31.patch')
        result,fetched=self.consume(30,published_steps=5)
        self.assertEqual(result['matching_versions'],[27,28,29,30]);self.assertNotIn('island31.patch',fetched)
        with self.assertRaisesRegex(ValueError,'target is not'):self.consume(31,published_steps=4)
        with self.assertRaisesRegex(ValueError,'different public patch'):
            self.consume(31,published_steps=5,corrupt='island31.patch')

    def test_selected_patch_corruption_and_unavailable_endpoint_fail(self):
        with self.assertRaisesRegex(ValueError,'different public patch'):self.consume(30,corrupt='spectrum30.patch')
        with self.assertRaisesRegex(ValueError,'target is not'):self.consume(30,published_steps=3)

    def test_existing_output_is_preserved(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);(root/'sentinel').write_bytes(b'keep')
            with patch.object(public,'fetch') as fetch,self.assertRaises(ValueError):public.check(COMMIT,root)
            fetch.assert_not_called();self.assertEqual((root/'sentinel').read_bytes(),b'keep')


if __name__=='__main__':unittest.main()
