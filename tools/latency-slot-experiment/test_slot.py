import unittest

from read_slot import transactions


def trace(mode, *operations):
    rows=[]; revision=0
    def put(stage,value=0,phase=1):
        n=len(rows);rows.append(dict(seq=n,ticks=n*10,lane='ui',ticket=1,generation=1,phase=phase,stage=stage,value=value))
    put('slot_chain',int(mode=='slot'))
    for op in operations:
        if op=='step':revision+=1;put('slot_pose',revision)
        elif op in ('wake','stale'):put('slot_'+op,1)
        else:
            put('draw_begin')
            if op=='defer':put('slot_defer',revision)
            elif op=='submit':
                if mode=='slot':put('slot_admit',revision)
                for name in ('painter_begin','painter_end','present_begin','present_end'):put(name)
                put('slot_submitted',revision)
            put('draw_end')
    return rows


class SlotAnalysis(unittest.TestCase):
    def test_original_does_not_consume(self):
        r=transactions(trace('control','step','submit'),'control',10_000)
        self.assertEqual((r['moving_presents'],r['deferred_draws'],r['final_pose_delivered']),(1,0,True))

    def test_many_steps_single_final_wake(self):
        r=transactions(trace('slot','step','defer','step','defer','stale','wake','submit'),'slot',10_000)
        self.assertEqual((r['delivered_pose'],r['moving_presents'],r['slot_wakes'],r['deferred_draws']),(2,1,1,2))

    def test_missing_final_pose_not_called_complete(self):
        r=transactions(trace('slot','step','submit','step','defer'),'slot',10_000)
        self.assertTrue(r['still_pending_at_close']);self.assertFalse(r['final_pose_delivered'])

    def test_other_chain_rejected(self):
        with self.assertRaises(ValueError):transactions(trace('slot','step','submit'),'control',1)

    def test_busy_does_not_count_as_present(self):
        rows=trace('slot','step','submit','step','defer')
        rows[-1]['stage']='present_begin'
        with self.assertRaises(ValueError):transactions(rows,'slot',1)

    def test_wrong_revision_or_hr_or_missing_stage(self):
        for stage in ('slot_submitted','slot_admit','present_end','painter_end'):
            with self.subTest(stage=stage):
                rows=trace('slot','step','submit');r=next(r for r in rows if r['stage']==stage)
                if stage=='painter_end':r['stage']='unrelated'
                else:r['value']=23
                with self.assertRaises(ValueError):transactions(rows,'slot',1)

    def test_fake_gate_readback_and_gdi_cannot_count(self):
        for stage in ('slot_fixture','backend_gdi','slot_status','slot_fault'):
            rows=trace('slot','step','defer','stale','wake','submit')
            next(r for r in rows if r['stage']=='slot_stale')['stage']=stage
            with self.assertRaises(ValueError):transactions(rows,'slot',1)

    def test_duplicate_wake_without_pending(self):
        with self.assertRaises(ValueError):transactions(trace('slot','step','submit','wake'),'slot',1)

    def test_cross_ticket_and_reverse_qpc(self):
        for field,value in [('ticket',4),('generation',3),('phase',2),('ticks',0)]:
            rows=trace('slot','step','submit');next(r for r in rows if r['stage']=='present_begin')[field]=value
            with self.assertRaises(ValueError):transactions(rows,'slot',1)

    def test_incomplete_even_if_a_prior_draw_was_successful(self):
        rows=trace('slot','step','submit','step','defer')[:-1]
        with self.assertRaises(ValueError):transactions(rows,'slot',1)

    def test_idle_attempts_remain_observable(self):
        rows=trace('slot','step','submit','step','defer')
        for r in rows[-4:]:r['phase']=3
        result=transactions(rows,'slot',100)
        self.assertEqual((result['idle_steps'],result['idle_gate_attempts'],result['idle_submissions']),(1,1,0))


if __name__=='__main__':unittest.main()
