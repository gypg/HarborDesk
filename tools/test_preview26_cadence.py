import copy
import json
from pathlib import Path
import tempfile
import unittest

from edge_visible_series import HOT, assess
from p7_visible.metrics import metrics, return_metrics
from preview26_cadence import ATTEMPTS, admission, digest, no_measurement, qualify
from verify_visible_release import ORDER


def save(path, data):
    raw = json.dumps(data, sort_keys=True).encode()
    path.write_bytes(raw)
    return digest(raw)


def admitted():
    return dict(scope='ordinary_desktop', state='verified_pass', quiet_window_met=True,
                release_gates_passed=True, complete=True, driver_claimed_pass=True, attempts_started=1,
                series_exit=0, preflight=[dict(clear=True,cpu=24)] + [dict(clear=True,cpu=20) for _ in range(15)],
                max_wait_seconds=300, cpu_monitor_errors=[], series_cpu=[51,53], series_ordinary_input=[True]*4)


class Admission(unittest.TestCase):
    def test_quiet_window_is_an_admission_rule_not_a_ceiling_during_motion(self):
        r = admission(admitted())
        self.assertEqual((r['preflight_seconds'],r['maximum_admission_cpu_percent'],r['series_cpu_percent_median']),
                         (16,20,52))

    def test_absence_interruptions_and_extra_attempts_are_not_passes(self):
        for key, value in [('state','not_measured_no_quiet_window'), ('scope','private_desktop'),
                           ('quiet_window_met',1), ('attempts_started',True), ('attempts_started',2), ('series_exit',False),
                           ('cpu_monitor_errors',['ValueError']), ('max_wait_seconds',15), ('series_cpu',[]),
                           ('series_ordinary_input',[True,False,True,True]), ('series_ordinary_input',[True,True])]:
            with self.subTest(key=key,value=value), self.assertRaises(ValueError):
                admission(dict(admitted(), **{key:value}))

    def test_cpu_cursor_and_desktop_admission_must_be_continuous_and_stop_at_first_streak(self):
        for value in [dict(clear=False,cpu=3), dict(clear=True,cpu=20.001), dict(clear=1,cpu=2),
                      dict(clear=True,cpu=float('nan')), dict(clear=True,cpu=False)]:
            doc=admitted();doc['preflight'][-2]=value
            with self.subTest(value=value), self.assertRaises(ValueError): admission(doc)
        doc=admitted();doc['preflight'].append(dict(clear=True,cpu=0))
        with self.assertRaisesRegex(ValueError,'after admission'): admission(doc)


class FromRawFrames(unittest.TestCase):
    def setUp(self):
        temp=tempfile.TemporaryDirectory();self.addCleanup(temp.cleanup); self.root=Path(temp.name)
        self.binary='a'*64; observer='b'*64
        driver=self.root/'source/tools/edge_visible_series.py';driver.parent.mkdir(parents=True);driver.write_bytes(b'protocol')
        device=dict(displays=1,refresh_hz=60,system_dpi=96)
        protocol=dict(device=device,driver_sha256=digest(driver.read_bytes()),observer_sha256=observer)
        self.ledger=dict(binary_sha256=self.binary,ordinary_desktop_protocol=protocol,ordinary_desktop_series={})
        self.schedule=dict(exe_sha256=self.binary,scheduled_attempt='quiet-ordinary-1',expired_preflights=[])
        m=dict(frequency=6000,start=100,end=25000,turns=[18100],leave=25800,idle=26700)
        rows=[(t,1,int(100<=t<25000 or t==25800)) for t in range(0,28000,100)]
        drawn=metrics(rows,6000,100,25000,m['turns'],26700)
        drawn.update(return_metrics(rows,6000,25800,26700))
        raw='READY 6000\n'+''.join(f'{t},{a},{ch}\n' for t,a,ch in rows)
        for idx,label in enumerate(ATTEMPTS):
            group=dict(exe_sha256=self.binary, observer_sha256=observer, device=device, planned_pairs=3,
                       complete=True,passed=idx==2,runs=[],per_layout={})
            folder=self.root/label
            for i,(pair,pct) in enumerate(ORDER):
                h=folder/f'{pair}-{pct}'/'1-rust';h.mkdir(parents=True)
                v=dict(drawn,hot_slots=HOT,foreground_preserved=idx==2 or i!=idx,
                       dpi=round(96*pct/100),physical_dpi=96)
                row=dict(subject='rust',**v); gates=assess(v)
                save(h/'marks.json',m);save(h/'result.json',v);(h/'composed.csv').write_text(raw)
                (h/'submit.csv').write_text('phase,hot\n'+''.join(f'1,{x}\n' for x in HOT))
                save(h.parent/'summary.json',dict(full=True,edge=True,mode='liquid',runs=[row]))
                group['runs'].append(dict(pair=pair,layout_percent=pct,measured=True,exit=0,
                                          passed=all(gates.values()),values=row,checks=gates))
                group['per_layout'][str(pct)]=dict(measured_runs=3,planned_runs=3,cadence_range=[60,60],
                    cadence_median=60,largest_p95_ms=drawn['p95_ms'],intervals_above_25_ms=0,idle_changes=0)
            fingerprint=save(folder/'summary.json',group)
            if idx<2:
                self.ledger['ordinary_desktop_series'][('frozen_first','paired_candidate')[idx]]=dict(
                    exe_sha256=self.binary,passed=False,raw_summary_sha256=fingerprint)
            else:
                self.preflight=folder.parent/'preflight.json'
                self.doc=dict(admitted(),exe_sha256=self.binary,series_sha256=fingerprint,observer_sha256=observer,
                              driver_sha256=protocol['driver_sha256'])
                save(self.preflight,self.doc)

    def test_receipt_reopens_all_eighteen_runs_and_omits_local_state(self):
        proof=qualify(self.root,ATTEMPTS,self.binary,self.ledger,self.schedule)
        self.assertEqual(proof['admission_sha256'],digest(self.preflight.read_bytes()))
        self.assertEqual(len(proof['previous_failed_series']),2)
        self.assertNotIn(str(self.root),json.dumps(proof))
        bad=self.root/ATTEMPTS[-1]/'3-150/1-rust/composed.csv'
        bad.write_text(bad.read_text().replace('26700,1,0','26700,1,1'))
        with self.assertRaisesRegex(ValueError,'pixels'): qualify(self.root,ATTEMPTS,self.binary,self.ledger,self.schedule)

    def test_omitted_failure_changed_summary_or_swapped_tool_is_rejected(self):
        for labels in [ATTEMPTS[1:],ATTEMPTS[::-1],(*ATTEMPTS[:2],'isolated-pair-1/candidate')]:
            with self.subTest(labels=labels), self.assertRaisesRegex(ValueError,'predeclared'):
                qualify(self.root,labels,self.binary,self.ledger,self.schedule)
        ledger=copy.deepcopy(self.ledger);ledger['ordinary_desktop_series']['paired_candidate']['raw_summary_sha256']='0'*64
        with self.assertRaisesRegex(ValueError,'substituted'): qualify(self.root,ATTEMPTS,self.binary,ledger,self.schedule)
        for key in ['observer_sha256','driver_sha256','series_sha256','exe_sha256']:
            save(self.preflight,dict(self.doc,**{key:'0'*64}))
            with self.subTest(key=key), self.assertRaisesRegex(ValueError,'wrong series'):
                qualify(self.root,ATTEMPTS,self.binary,self.ledger,self.schedule)

    def test_a_later_measured_attempt_must_retain_the_true_expiry_and_be_scheduled(self):
        first=self.preflight.parent
        first.rename(self.root/'quiet-ordinary-2'); first.mkdir()
        protocol=self.ledger['ordinary_desktop_protocol']
        doc=dict(exe_sha256=self.binary,driver_sha256=protocol['driver_sha256'],observer_sha256=protocol['observer_sha256'],
                 attempts_started=0,scope='ordinary_desktop',state='not_measured_no_quiet_window',quiet_window_met=False,
                 max_wait_seconds=22,preflight=[dict(cpu=10,clear=True)]*14+[dict(cpu=22,clear=True)]*8)
        save(self.preflight,doc)
        measured=no_measurement(first,self.binary,protocol)
        self.assertEqual(measured['longest_streak_seconds'],14)
        labels=(*ATTEMPTS[:2],'quiet-ordinary-2/series')
        schedule=dict(self.schedule,expired_preflights=[measured],scheduled_attempt=None)
        with self.assertRaisesRegex(ValueError,'predeclared'): qualify(self.root,labels,self.binary,self.ledger,schedule)
        schedule['scheduled_attempt']='quiet-ordinary-2'
        proof=qualify(self.root,labels,self.binary,self.ledger,schedule)
        self.assertEqual(proof['expired_preflights'],[digest(self.preflight.read_bytes())])
        (first/'series').mkdir()
        with self.assertRaisesRegex(ValueError,'zero-start'): qualify(self.root,labels,self.binary,self.ledger,schedule)
        (first/'series').rmdir(); doc['preflight'][14]=dict(cpu=3,clear=True);save(self.preflight,doc)
        with self.assertRaisesRegex(ValueError,'contradicts'): no_measurement(first,self.binary,protocol)
