"""Verify the .27 physical single-display colour-card export; publishes no desktop images."""
import hashlib
import re


def need(test, reason):
    if not test:
        raise ValueError(reason)


def rgba_digest(size, palette):
    need(type(size) in (list,tuple) and len(size)==2 and all(type(x) is int and 2 <= x <= 32768 for x in size)
         and size[0]*size[1] <= 64_000_000, 'invalid colour-card dimensions')
    need(type(palette) in (list,tuple) and len(palette)==4 and all(type(rgb) in (list,tuple) and len(rgb)==3
         and all(type(x) is int and 0 <= x <= 255 for x in rgb) for rgb in palette), 'invalid synthetic RGB palette')
    need(len({tuple(rgb) for rgb in palette}) == 4, 'the four tiles must be distinguishable')
    w,h = size; half_w,half_h = w//2,h//2
    pixels = [bytes((*rgb,255)) for rgb in palette]
    digest = hashlib.sha256()
    for i,n in ((0,half_h),(2,h-half_h)):
        row = pixels[i]*half_w + pixels[i+1]*(w-half_w)
        for _ in range(n): digest.update(row)
    return digest.hexdigest()


def decoded_png(path, size, palette):
    from PIL import Image
    expected = rgba_digest(size,palette)
    with Image.open(path) as image:
        need(image.format=='PNG' and image.size==tuple(size) and image.mode=='RGBA', 'wrong PNG format or dimensions')
        digest=hashlib.sha256()
        half_w,half_h=image.width//2,image.height//2
        pixels=[bytes((*rgb,255)) for rgb in palette]
        rows=[pixels[i]*half_w+pixels[i+1]*(image.width-half_w) for i in (0,2)]
        for top in range(0,image.height,64):
            bottom=min(top+64,image.height)
            actual=image.crop((0,top,image.width,bottom)).tobytes()
            wanted=b''.join(rows[int(y>=half_h)] for y in range(top,bottom))
            need(actual==wanted, 'exported PNG differs from the colour card')
            digest.update(actual)
    observed=digest.hexdigest()
    need(observed==expected, 'exported PNG differs from the colour card')
    return observed


def verify(report, binary):
    checks = ('passed','fixture_covered_monitor','editor_occluded_fixture','real_capture_preview_matched','real_save_as','unicode_filename',
              'entire_png_matches_fixture','normal_exit','input_desktop_restored','foreground_restored',
              'temporary_profile_removed','export_file_removed','binary_unchanged')
    need(report.get('kind')=='real_capture_and_export' and 'transition_diagnostic' not in report
         and all(report.get(k) is True for k in checks), 'requires a completed real capture, export, close and restore')
    need(isinstance(binary,str) and re.fullmatch('[a-f0-9]{64}',binary) and report.get('exe_sha256')==binary
         and report.get('version')=='HarborDesk Dock 0.6.0-preview.27', 'wrong capture candidate')
    need(type(report.get('job_active_after_close')) is int and report['job_active_after_close']==0
         and report.get('save_confirmation')=='native_idok_button_bm_click', 'missing native Save As or process cleanup')
    size=report.get('monitor_pixels'); palette=report.get('synthetic_palette_rgb'); expected=rgba_digest(size,palette)
    need(type(report.get('pixels_compared')) is int and report['pixels_compared']==size[0]*size[1]
         and report.get('decoded_rgba_sha256')==expected, 'pixel count or decoded PNG digest differs')
    png=report.get('fixture_png_sha256'); need(isinstance(png,str) and re.fullmatch('[a-f0-9]{64}',png), 'missing PNG digest')
    for key in ('fixture_window','composed_fixture','returned_preview'):
        samples=(report.get('sample_checks') or {}).get(key) or {}
        for crop in ('centre','outer'):
            tags=samples.get(crop)
            need(type(tags) is list and all(type(n) is int for n in tags) and tags==[1,2,3,4], 'incomplete physical '+key+' samples')
    before=report['sample_checks'].get('composed_editor_before_capture') or {}
    centres,outer=before.get('centre'),before.get('outer')
    # 5 is the fixture's failed GetPixel sentinel. A missing sample must never
    # count as proof that the actual editor was visible over the four tiles.
    need(type(centres) is list and len(centres)==4 and all(type(n) is int and n in (1,2,3,4,6,7,8)
         and n != i for i,n in enumerate(centres,1)) and type(outer) is list
         and all(type(n) is int for n in outer) and outer==[1,2,3,4], 'editor was not observed over the colour card')
    return dict(exe_sha256=binary,monitor_pixels=list(size),pixels_compared=size[0]*size[1],
                decoded_rgba_sha256=expected,synthetic_palette_rgb=palette,fixture_png_sha256=png,
                single_physical_display=True,native_save_as=True,editor_excluded_from_export=True,
                normal_exit=True,desktop_and_focus_restored=True,temporary_profile_removed=True,
                owned_processes_after_close=0,export_file_removed=True)
