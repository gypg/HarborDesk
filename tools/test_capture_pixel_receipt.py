from copy import deepcopy
import hashlib
from pathlib import Path
import tempfile
import unittest

from PIL import Image
from capture_pixel_receipt import decoded_png, rgba_digest, verify


SIZE=(7,5)
COLOURS=[(5,90,210),(200,65,11),(33,30,110),(0,0,0)]
SHA='a'*64


def expected_image():
    im=Image.new('RGBA',SIZE)
    for y in range(5):
        for x in range(7):
            im.putpixel((x,y),(*COLOURS[2*int(y>=2)+int(x>=3)],255))
    return im


def record():
    checks=('passed','fixture_covered_monitor','editor_occluded_fixture','real_capture_preview_matched','real_save_as','unicode_filename',
            'entire_png_matches_fixture','normal_exit','input_desktop_restored','foreground_restored',
            'temporary_profile_removed','export_file_removed','binary_unchanged')
    return dict(dict.fromkeys(checks,True),kind='real_capture_and_export',exe_sha256=SHA,
                version='HarborDesk Dock 0.6.0-preview.27',monitor_pixels=list(SIZE),pixels_compared=35,
                synthetic_palette_rgb=COLOURS,decoded_rgba_sha256=hashlib.sha256(expected_image().tobytes()).hexdigest(),
                fixture_png_sha256='b'*64,job_active_after_close=0,save_confirmation='native_idok_button_bm_click',
                sample_checks={**{k:{z:[1,2,3,4] for z in ('centre','outer')}
                    for k in ('fixture_window','composed_fixture','returned_preview')},
                    'composed_editor_before_capture':{'centre':[8]*4,'outer':[1,2,3,4]}})


class CapturePixelReceipt(unittest.TestCase):
    def test_entire_odd_size_card_from_a_real_png(self):
        with tempfile.TemporaryDirectory() as path:
            p=Path(path)/'现场色卡.png';im=expected_image();im.save(p)
            self.assertEqual(decoded_png(p,SIZE,COLOURS),hashlib.sha256(im.tobytes()).hexdigest())
            im.putpixel((6,4),(0,0,0,254));im.save(p)  # An outer pixel far away from every centre sample.
            with self.assertRaisesRegex(ValueError,'differs'): decoded_png(p,SIZE,COLOURS)

    def test_rejects_wrong_mode_and_file_encoding(self):
        with tempfile.TemporaryDirectory() as path:
            p=Path(path)/'test.png'; im=expected_image();im.convert('RGB').save(p)
            with self.assertRaises(ValueError): decoded_png(p,SIZE,COLOURS)
            im.save(p,format='BMP')
            with self.assertRaises(ValueError): decoded_png(p,SIZE,COLOURS)

    def test_reject_dimensions_alpha_and_indistinguishable_tiles(self):
        for size in ((True,12),(1,9),(65536,10),(16000,16000)):
            with self.subTest(size=size), self.assertRaises(ValueError): rgba_digest(size,COLOURS)
        for cols in ([COLOURS[0]]*4,COLOURS[:3],[(True,0,0),*COLOURS[1:]],[(0,0,0,255),*COLOURS[1:]]):
            with self.assertRaises(ValueError): rgba_digest(SIZE,cols)

    def test_complete_receipt(self):
        proof=verify(record(),SHA)
        self.assertEqual(proof['pixels_compared'],35)
        self.assertTrue(proof['editor_excluded_from_export'])
        self.assertNotIn('sample_checks',proof)

    def test_diagnostics_missing_cleanup_and_other_binary_rejected(self):
        for changed in ({'exe_sha256':'c'*64},{'kind':'editor_transition_diagnostic'}, {'kind':'hide_diagnostic'},
                        {'transition_diagnostic':{}},{'normal_exit':False},{'foreground_restored':False},
                        {'temporary_profile_removed':False},{'real_save_as':False},{'real_capture_preview_matched':1}):
            proof=record();proof.update(changed)
            with self.subTest(changed=changed), self.assertRaises(ValueError): verify(proof,SHA)

    def test_sampled_centres_do_not_substitute_for_the_entire_export(self):
        for changed in ({'pixels_compared':8},{'decoded_rgba_sha256':'a'*64},{'fixture_png_sha256':None}):
            proof=record();proof.update(changed)
            with self.assertRaises(ValueError): verify(proof,SHA)
        for region in ('centre','outer'):
            for bad in ([1,2,3,8],[True,2,3,4],[]):
                proof=deepcopy(record());proof['sample_checks']['returned_preview'][region]=bad
                with self.assertRaises(ValueError): verify(proof,SHA)

    def test_uncovered_fixture_unreadable_pixels_and_live_jobs_do_not_certify_self_exclusion(self):
        for centre in ([1,2,3,4],[8,2,8,8],[5,5,5,5],[True,8,8,8],[]):
            proof=record();proof['sample_checks']['composed_editor_before_capture']['centre']=centre
            with self.subTest(centre=centre), self.assertRaises(ValueError): verify(proof,SHA)
        for change in ({'job_active_after_close':1},{'job_active_after_close':False},{'export_file_removed':False},
                       {'save_confirmation':None},{'editor_occluded_fixture':False}):
            with self.subTest(change=change), self.assertRaises(ValueError): verify(dict(record(),**change),SHA)


if __name__=='__main__':
    unittest.main()
