"""Required .49/.48 input policy; expected values are never passing evidence."""
from __future__ import annotations
import hashlib
import json
from pathlib import Path, PurePosixPath

HERE = Path(__file__).resolve().parent
CARRIER = HERE.parents[1]
POLICY_PATH = HERE / 'input-policy.json'
POLICY = json.loads(POLICY_PATH.read_bytes())
OWNED_ROOT = Path(POLICY['owned_root'])
PRODUCT = Path(POLICY['product'])
ROLLBACK = Path(POLICY['rollback'])
VERSION = POLICY['current']['short_version']
VERSION_TEXT = POLICY['current']['version']
BASE_VERSION = POLICY['rollback_requirements']['version']
CLASS = 'HarborDesk.SettingsPanel.v1'
GENERAL_CLASS = 'HarborDesk.ApplicationSettings.v2'
CALENDAR_CLASS = 'HarborDesk.Calendar.v1'
CONTROL_IDS = (*range(6800,6805), *range(6810,6815), *range(6820,6829),
               *range(6830,6833), *range(6900,6907))
OLD_CONTROL_IDS = tuple(i for i in CONTROL_IDS if i != 6832)
SETTINGS_CASES = ('controls_hidden_tab_order','edit_focus_cancel_reload_zero_write',
 'explicit_save_all_fields_and_qa_startup','english_dark_scale_actual_consumer',
 'traditional_simplified_and_light_actual_consumer','five_scales_and_native_scroll_reachability',
 'invalid_draft_save_failure_reverts_ui','qa_disable_and_neighbor_preservation',
 'external_file_guard_and_reload_recovery','foreign_startup_preserved_and_failure_visible',
 'original_settings_consume_shared_language_theme_scale','escape_cancel_fonts_brush_released','qa_key_cleanup')
SETTINGS_PRODUCT = 'PASS hidden unified settings panel: application preferences, language/theme/scale, explicit startup transactions and grouped saves'
CHECKS = {
 'MusicCheck':'PASS isolated local music queue and native controls',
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
 Settings='--settings',Account='--account',Updates='--updates',Music='--music',MusicOnline='--music-online')
COMMANDS = {'Start-50.cmd':'','Rollback-49.cmd':'',
 **{name+'-50.cmd':name for name in OPEN_MODES},
 **{name.removesuffix('Check')+'-Check-50.cmd':name for name in CHECKS},
 'Version-50.cmd':'VersionOnly','Version-49.cmd':'VersionOnly',
 'Helper-Check-50.cmd':'HelperCheck','Helper-Check-49.cmd':'HelperCheck'}
TRIAL_NAME='HarborDock-preview50-49-trial-2.zip'
SOURCE_NAME='HarborDock-preview50-development-source-2.zip'
TOOLS_NAME='HarborDock-preview50-delivery-tools-2.zip'
GUI_SPECS=(('Calendar-50.cmd','50','--calendar'),('Start-50.cmd','50','--windowed'),
           ('Rollback-49.cmd','49','--windowed'),('Updates-50.cmd','50','--updates'))
AUXILIARY49=json.loads(Path(POLICY['auxiliary_manifest']).read_bytes())
AUXILIARY_MEMBERS={r['member']:Path(r['artifact']['path']).read_bytes() for r in AUXILIARY49['members']}
TRIAL_MEMBERS=14+len(COMMANDS)+len(AUXILIARY_MEMBERS)
NEW_SHA=OLD_SHA=INSTALLER_SHA=OLD_INSTALLER_SHA=''
SOURCE_FILES=OLD_FILES=0
SOURCE_TREE=OLD_TREE=''

def need(ok, reason):
    if not ok: raise ValueError(reason)

def sha(path):
    with Path(path).open('rb') as stream: return hashlib.file_digest(stream,'sha256').hexdigest()

def digest(data): return hashlib.sha256(data).hexdigest()

def write_json(path,value):
    with Path(path).open('x',encoding='utf8',newline='\n') as stream:
        json.dump(value,stream,ensure_ascii=False,indent=2);stream.write('\n')

def read(path): return json.loads(Path(path).read_bytes())

def inventory(root):
    rows={}
    for p in sorted(Path(root).rglob('*')):
        need(not p.is_symlink() and not getattr(p.lstat(),'st_file_attributes',0)&0x400,'unexpected_reparse_point:'+str(p))
        if p.is_file(): rows[p.relative_to(root).as_posix()]=sha(p)
    need(len(rows)==len({n.casefold() for n in rows}),'casefold_source_collision')
    return rows

def tree_digest(rows):
    return digest(json.dumps(sorted(rows.items()),ensure_ascii=False,separators=(',',':')).encode())

def relative_path(name):
    p=PurePosixPath(name)
    need(p.parts and not p.is_absolute() and '..' not in p.parts and p.as_posix()==name
         and not any(c in name for c in ('\\',':','\x00')),'unsafe_relative_path:'+name)
    return p

def owned_output(path, *, fresh=True):
    path=Path(path).resolve()
    need(path.is_relative_to(OWNED_ROOT.resolve()) and path!=OWNED_ROOT.resolve()
         and not path.is_relative_to(CARRIER.resolve()),'output_outside_owned_QA_or_inside_carrier')
    if fresh: need(not path.exists() and path.parent.is_dir(),'fresh_output_and_existing_parent_required')
    return path

def binding(path):
    p=Path(path).resolve(strict=True)
    return dict(path=str(p),sha256=sha(p),bytes=p.stat().st_size)

def check_frozen(batch):
    value=read(Path(batch)/'input.json')
    need(inventory(CARRIER)==value['carrier_files'],'carrier_changed_after_freeze')
    for row in value['product_context']['raw_evidence']:
        need(sha(row['path'])==row['sha256'],'bound_raw_evidence_changed:'+row['path'])
    for row in value['provenance']:
        need(sha(row['path'])==row['sha256'],'bound_readonly_provenance_changed:'+row['path'])
    for tag in ('current','rollback'):
        root=Path(value['product_context'][tag]['path'])
        need(sha(root/'HarborDock.exe')==value['product_context'][tag]['exe_sha256']
             and sha(root/'harbor-update-installer.exe')==value['product_context'][tag]['installer_sha256'],
             'bound_product_binary_changed')
        files=inventory(root/'source')
        need(len(files)==value['product_context'][tag]['files'] and tree_digest(files)==value['product_context'][tag]['tree'],
             'bound_frozen_source_changed')
    apply_binding(value['product_context'])
    return value

def clean(session):
    return bool(session.get('job_empty') and session.get('active_before_cleanup')==0
      and not session.get('forced_cleanup') and session.get('input_desktop_unchanged')
      and session.get('desktop_handle_released') and not session.get('hard_timeout_triggered')
      and all(x['returned'] for x in session.get('handle_close_results',[])))

def apply_binding(context):
    global NEW_SHA,OLD_SHA,INSTALLER_SHA,OLD_INSTALLER_SHA,SOURCE_FILES,SOURCE_TREE,OLD_FILES,OLD_TREE
    NEW_SHA=context['current']['exe_sha256'];OLD_SHA=context['rollback']['exe_sha256']
    INSTALLER_SHA=context['current']['installer_sha256']
    OLD_INSTALLER_SHA=context['rollback']['installer_sha256']
    SOURCE_FILES=context['current']['files'];SOURCE_TREE=context['current']['tree']
    OLD_FILES=context['rollback']['files'];OLD_TREE=context['rollback']['tree']
    return {key:globals()[key] for key in ('NEW_SHA','OLD_SHA','INSTALLER_SHA','OLD_INSTALLER_SHA','SOURCE_FILES','SOURCE_TREE','OLD_FILES','OLD_TREE')}

def verify_inputs(product,old):
    from input_contract import verify_products
    old=Path(old)
    rollback=old.parent if old.name=='HarborDock.exe' else old
    result=verify_products(Path(product),rollback)
    apply_binding(result)
    return result

def load_batch(batch):
    batch=Path(batch).resolve(strict=True)
    need(batch.is_relative_to(OWNED_ROOT.resolve()),'batch_outside_owned_root')
    value=read(batch/'input.json')
    need(value['kind']=='preview50_complete_delivery_input' and value['products_verified'] is True,'not_verified_batch_input')
    need(inventory(CARRIER)==value['carrier_files'],'carrier_changed_after_freeze')
    current=verify_inputs(value['product'],value['rollback'])
    need(current==value['product_context'],'product_input_changed_after_freeze')
    return value

def require_release(batch):
    value=load_batch(batch)
    permit=Path(batch)/'explicit-release.json'
    row=read(permit)
    need(row.get('phase')=='actual-pair-package-source-only' and row.get('explicit_mainline_release') is True
         and row.get('input_sha256')==sha(Path(batch)/'input.json'),'explicit_mainline_release_required')
    return value
