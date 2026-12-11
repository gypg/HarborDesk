import json
from pathlib import Path
import sys
import tempfile
import unittest

from match_lume_visible import observe, supervised
from p7_visible.metrics import metrics, return_metrics


class MatchedUpstream(unittest.TestCase):
    def setUp(self):
        temp=tempfile.TemporaryDirectory();self.addCleanup(temp.cleanup);self.root=Path(temp.name)
        self.m=dict(frequency=1000,start=10,end=100,leave=200,idle=240,turns=[51]); self.save('marks.json',self.m)

    def save(self,name,data):
        (self.root/name).write_text(json.dumps(data),encoding='utf8')

    def replay(self,stop):
        rows=[(t,1,int(10<=t<100 or t==214)) for t in range(0,stop,2)]
        m=self.m
        self.values=dict(metrics(rows,1000,10,100,m['turns'],240),**return_metrics(rows,1000,200,240),
                         foreground_preserved=True,physical_dpi=96)
        self.save('result.json',self.values)
        (self.root/'composed.csv').write_text('READY 1000\n'+''.join(f'{t},{a},{v}\n' for t,a,v in rows))

    def test_actual_idle_samples_and_observed_motion(self):
        self.replay(250);r=observe(self.root,'lume');self.assertEqual((r['idle_samples'],r['idle_changes'],r['changes']),(5,0,45))
        self.replay(226);r=observe(self.root,'rust');self.assertEqual((r['idle_samples'],r['idle_changes']),(0,None))

    def test_stale_values_wrong_clock_or_failures_are_not_a_comparison(self):
        self.replay(250)
        for change in (dict(foreground_preserved=False),dict(p95_ms=123),dict(leave_changes=0)):
            self.save('result.json',dict(self.values,**change))
            with self.subTest(change=change),self.assertRaises(ValueError):observe(self.root,'rust')
        self.save('result.json',self.values);self.save('marks.json',dict(self.m,frequency=100))
        with self.assertRaisesRegex(ValueError,'frequency'):observe(self.root,'lume')

    @unittest.skipUnless(sys.platform=='win32','real Windows process/job lifecycle')
    def test_supervisor_naturally_reaps_or_exclusively_stops_its_own_test_job(self):
        clean=supervised([sys.executable,'-B','-c','print(123)'],self.root/'normal.log',10)
        self.assertEqual(clean['driver_exit'],0);self.assertFalse(clean['timed_out']);self.assertEqual(clean['remaining_before_cleanup'],0)
        timeout=supervised([sys.executable,'-B','-c','import time; time.sleep(30)'],self.root/'slow.log',0.25)
        self.assertTrue(timeout['timed_out']);self.assertIsNone(timeout['driver_exit']);self.assertGreaterEqual(timeout['remaining_before_cleanup'],1)
