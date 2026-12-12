"""Pinned .47 delivery identities; all runtime outputs must be outside inputs."""
import hashlib
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
CARRIER = HERE.parents[1]
VERSION = '0.6.0-preview.47'
VERSION_TEXT = 'HarborDesk Dock ' + VERSION
BASE_VERSION = 'HarborDesk Dock 0.6.0-preview.46'
NEW_SHA = '362f598aea14fb87ea95ca4f3734b76e809b41bbee58a3d60d676e759a836d2d'
OLD_SHA = '816a5a0d6d39215d7b4184ad5baa8a010917cef00b361629666b69b1f6f1c7f2'
INSTALLER_SHA = 'f49907f60c16b74b4ce1bcf3dd4cf9a7e30b1cbf0ea78462db0563fea949c7df'
SOURCE_FILES = 1064
SOURCE_TREE = '33ea5bc9b7d17f32136d223f33b903cdc5817d8dd26635a842131a4cd16e0630'
OLD_FILES = 1046
OLD_TREE = 'a3985a3edcbe7e0117b07ee58fc029152d89cea238caf811eefa488df5280205'
UPDATE_RECEIPT = 'update46-native/update46-product-verified.json'
MEDIA_RECEIPT = 'media47-native/media47-cumulative-native.json'
CLASS = 'HarborDesk.SettingsPanel.v1'
GENERAL_CLASS = 'HarborDesk.ApplicationSettings.v2'
CONTROL_IDS = (*range(6800,6805), *range(6810,6815), *range(6820,6829),
               *range(6830,6833), *range(6900,6907))
OLD_CONTROL_IDS = tuple(i for i in CONTROL_IDS if i != 6832)
SETTINGS_CASES = (
    'controls_hidden_tab_order','edit_focus_cancel_reload_zero_write',
    'explicit_save_all_fields_and_qa_startup','english_dark_scale_actual_consumer',
    'traditional_simplified_and_light_actual_consumer','five_scales_and_native_scroll_reachability',
    'invalid_draft_save_failure_reverts_ui','qa_disable_and_neighbor_preservation',
    'external_file_guard_and_reload_recovery','foreign_startup_preserved_and_failure_visible',
    'original_settings_consume_shared_language_theme_scale','escape_cancel_fonts_brush_released','qa_key_cleanup')
SETTINGS_PRODUCT = 'PASS hidden unified settings panel: application preferences, language/theme/scale, explicit startup transactions and grouped saves'
CHECKS = {
    'ClockCheck':'PASS clock rules, native controls and in-window expiry',
    'CalendarCheck':'PASS calendar rules and hidden native controls',
    'CaptureCheck':'PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save',
    'CountdownCheck':'PASS countdown-days rules, storage and hidden native controls',
    'OrganizerCheck':'图标收纳检查完成：QaReport { model_cases: 19, file_cases: 12, storage_cases: 6, crash_cases: 3, native_cases: 10, foreground_preserved: true, input_desktop_preserved: true, fixture_bytes_preserved: true }',
    'TaskbarCheck':'PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters',
    'PerformanceCheck':'PASS hidden performance panel: CPU, physical memory, GPU and network, shared sampling, pause and resume',
    'WidgetStyleCheck':'calendar42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed\ncountdown42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed\nPASS widget-style42 native matrices and lifecycle',
    'SettingsCheck':'PASS settings43: 13 native cases, language/theme/scale consumers, own HKCU cleanup and natural product exit',
    'AccountCheck':'PASS hidden account panel: native controls, isolated profile, timer and worker shutdown',
    'UpdatesCheck':'PASS hidden update panel: explicit check, version offers, failure recovery and close',
}
OPEN_MODES = dict(Clock='--clock',Calendar='--calendar',Capture='--capture',Countdown='--countdown-days',
                  Organizer='--icon-collections',Taskbar='--taskbar',Performance='--performance',
                  Settings='--settings',Account='--account',Updates='--updates')
COMMANDS = {'Start-47.cmd':'','Rollback-46.cmd':'',
    **{name+'-47.cmd':name for name in OPEN_MODES},
    **{name.removesuffix('Check')+'-Check-47.cmd':name for name in CHECKS},
    'Version-47.cmd':'VersionOnly','Version-46.cmd':'VersionOnly','Helper-Check-47.cmd':'HelperCheck'}
TRIAL_NAME = 'HarborDock-preview47-46-trial-1.zip'
SOURCE_NAME = 'HarborDock-preview47-development-source-1.zip'
TOOLS_NAME = 'HarborDock-preview47-delivery-tools-1.zip'
REBUILD_NAME = 'rebuild_source47.py'
TRIAL_MEMBERS = 12 + len(COMMANDS)

def need(ok, reason):
    if not ok:
        raise ValueError(reason)

def sha(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream,'sha256').hexdigest()

def digest(data):
    return hashlib.sha256(data).hexdigest()

def write_json(path, value):
    with Path(path).open('x',encoding='utf8',newline='\n') as stream:
        json.dump(value,stream,ensure_ascii=False,indent=2)
        stream.write('\n')

def inventory(root):
    rows = {}
    for path in Path(root).rglob('*'):
        need(not path.is_symlink() and not getattr(path.lstat(),'st_file_attributes',0)&0x400,
             'unexpected_reparse_point:'+str(path))
        if path.is_file():
            rows[path.relative_to(root).as_posix()] = sha(path)
    return rows

def tree_digest(rows):
    return digest(json.dumps(sorted(rows.items()),ensure_ascii=False,separators=(',',':')).encode())

def verify_inputs(product, old):
    product, old = Path(product).resolve(strict=True), Path(old).resolve(strict=True)
    need(product.name=='product47-2' and old.parent.name=='product46-8', 'unexpected_product_input')
    proofs = []
    for root,version,count,tree,exesha,tests,targets in (
        (product,VERSION_TEXT,SOURCE_FILES,SOURCE_TREE,NEW_SHA,1301,116),
        (old.parent,BASE_VERSION,OLD_FILES,OLD_TREE,OLD_SHA,1289,113)):
        proof = json.loads((root/'verified.json').read_bytes())
        need(proof['passed'] is True and proof['source_preserved'] is True
             and proof['version']==version and proof['files']==count and proof['tree']==tree
             and proof['exe_sha256']==exesha and sha(root/'HarborDock.exe')==exesha,'product_identity_mismatch')
        files = inventory(root/'source')
        need(len(files)==count and tree_digest(files)==tree,'frozen_source_mismatch')
        for stage in proof['stages'].values():
            need(stage['passed'] and stage['natural_exit'] and stage['input_desktop_unchanged']
                 and sha(root/stage['receipt'])==stage['receipt_sha256'],'stage_receipt_mismatch')
        work = proof['stages']['workspace']
        need(work['counts']['passed']==tests and work['counts']['failed']==0 and work['targets']==targets,
             'cumulative_test_identity_mismatch')
        proofs.append(proof)
    update = json.loads((product/UPDATE_RECEIPT).read_bytes())
    need(sha(product/'harbor-update-installer.exe')==INSTALLER_SHA
         and update['passed'] and update['installer_sha256']==INSTALLER_SHA
         and update['exe_sha256']==NEW_SHA and update['old_exe_sha256']==OLD_SHA,
         'installer_cumulative_binding_mismatch')
    need(len(proofs[0]['stages'])==31 and len(proofs[1]['stages'])==28,'cumulative_stage_count')
    need(proofs[0]['stages']['doctests']['counts']['passed']==3
         and proofs[0]['stages']['doctests']['targets']==61,'doctest_identity')
    media = json.loads((product/MEDIA_RECEIPT).read_bytes())
    results = product/'media47-native/media47/results.json'
    rows = json.loads(results.read_bytes())
    need(media['passed'] and media['route']=='--music-online'
         and media['owned_loopback_contracts']==45 and media['native_ui_lifecycles']==5
         and media['results_sha256']==sha(results) and len(rows)==50 and all(r['passed'] for r in rows)
         and media['input_sha256'][str(product/'HarborDock.exe')]==NEW_SHA
         and media['public_platform_qualification']=='pending','media_cumulative_binding_mismatch')
    return proofs[0]

def clean(session):
    return bool(session.get('job_empty') and session.get('active_before_cleanup')==0
        and not session.get('forced_cleanup') and session.get('input_desktop_unchanged')
        and session.get('desktop_handle_released') and not session.get('hard_timeout_triggered')
        and all(x['returned'] for x in session.get('handle_close_results',[])))
