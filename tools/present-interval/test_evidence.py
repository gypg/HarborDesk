import json
from pathlib import Path
import tempfile
import unittest
import zipfile

import evidence as e

ARCH = Path(__file__).resolve().parents[2]/'docs/downloads/present-interval-diagnostic-1.zip'


class IntervalEvidence(unittest.TestCase):
    def test_original(self):
        r=e.audit(ARCH)
        self.assertEqual([(x['interval'],x['layout_percent']) for x in r['runs']],e.ORDER)
        self.assertEqual([x['p95_ms'] for x in r['runs']],[33.4,26.519,29.609,29.974])
        self.assertFalse(r['release_qualification'])

    def test_changed_or_extra_input(self):
        with zipfile.ZipFile(ARCH) as z:
            raw={n:z.read(n) for n in z.namelist()}
        variants=[{'5-1-100/summary.json':b'{}'}, {'device.json':b'{}'}, {'1-0-100/1-rust/composed.csv':b'READY 1\n'},
                  {'1-0-100/summary.json':b'{}'}, {'result.json':json.dumps({'complete':True}).encode()}]
        with tempfile.TemporaryDirectory() as d:
            for i,updates in enumerate(variants):
                p=Path(d,f'{i}.zip')
                with zipfile.ZipFile(p,'x') as out:
                    for n,blob in (raw|updates).items():out.writestr(n,blob)
                with self.subTest(i=i), self.assertRaises(ValueError):e.audit(p)

    def test_live_branch_receipt(self):
        if __import__('os').name!='nt':self.skipTest('Win32 capture marker reader')
        from capture_interval import check_marker
        check_marker('23 1 00000000\r\n',23,1)
        for t in ('24 1 00000000\n','23 0 00000000\n','23 1 087a0001\n','23 1 00000000\n24 1 00000000\n',''):
            with self.subTest(t=t),self.assertRaises(ValueError):check_marker(t,23,1)


if __name__=='__main__':unittest.main()
