import unittest

from read_admission import BLOCK,BUSY,OUTER,TRY,transactions


def span(calls,ticket=42,offset=0):
    rows=[(OUTER[0],0)]
    for pair,hr in calls: rows.extend([(pair[0],0),(pair[1],hr)])
    rows.append((OUTER[1],rows[-1][1]))
    return [dict(stage=k,value=v,ticks=offset+i*10,seq=offset+i,ticket=ticket,generation=3,lane='ui',phase=1)
            for i,(k,v) in enumerate(rows)]


class PresentTransactions(unittest.TestCase):
    def test_busy_then_ok_and_ok_first_are_both_retained(self):
        a=span([(TRY,BUSY),(BLOCK,0)])+span([(TRY,0)],43,100)
        result=transactions(list(reversed(a)),1000,'try')
        self.assertEqual((result['still_drawing'],result['motion_transactions'],result['over_10ms_with_still_drawing']), (1,2,1))
        self.assertEqual(result['after_still_drawing_blocking_ms']['p95_ms'],10)

    def test_control_has_one_original_call(self):
        result=transactions(span([(BLOCK,0)]),1000,'control')
        self.assertEqual(result['still_drawing'],0)
        self.assertEqual(result['after_still_drawing_blocking_ms'],{'count':0})

    def test_busy_must_retry_once_and_only_busy_may_retry(self):
        for calls in [[(TRY,BUSY)],[(TRY,0),(BLOCK,0)],[(TRY,1),(BLOCK,0)],
                      [(TRY,-1)],[(TRY,BUSY),(BLOCK,-1)],[(TRY,BUSY),(BLOCK,0),(BLOCK,0)],[(BLOCK,0)]]:
            with self.subTest(calls=calls), self.assertRaises(ValueError): transactions(span(calls),1000,'try')

    def test_incomplete_wrong_clock_or_cross_ticket_never_count(self):
        for field,value in [('ticket',99),('phase',2),('lane','clock'),('ticks',-2)]:
            rows=span([(TRY,0)]); rows[2][field]=value
            with self.subTest(field=field),self.assertRaises(ValueError):transactions(rows,1000,'try')
        with self.assertRaises(ValueError): transactions(span([(TRY,0)])[:-1],1000,'try')
