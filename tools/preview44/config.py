""".44 发布固定输入；只有显式绑定已通过 product44-3 才能启动真实验收。"""
import hashlib
import json
from pathlib import Path
import stat

HERE = Path(__file__).resolve().parent
VERSION = '0.6.0-preview.44'
VERSION_TEXT = 'HarborDesk Dock ' + VERSION
BASE_VERSION = 'HarborDesk Dock 0.6.0-preview.43'
SOURCE_TREE = '9c986459bef09cedd40f5706ec8fb8a41cbc4650aedb9f253cfc74239d753cdd'
SOURCE_FILES = 1011
MANIFEST_SHA = '9d4b5ccf7e2c03f3adb4bb85b2fd3240fe56f86857c0bf36eb6e8e105d17756c'
OLD_TREE = 'd541256d57b054b0787eb996db44db29f43c27e13bb781519b6095ef977c2dec'
OLD_FILES = 979
OLD_SHA = '8ed152e2015483f96e99fcdc0036861c5154957ea46e3ac9adcd4d3573faba76'
EXPECTED_NEW_SHA = 'd2bc19c8c6b8317ed8af61b144eee5ddc96f924e9228fc907056d651164c4b46'
IDENTITY = json.loads((HERE/'identity.json').read_bytes()) if (HERE/'identity.json').exists() else None
NEW_SHA = IDENTITY['exe_sha256'] if IDENTITY else None
CLASS = 'HarborDock.Account44.Native'
CONTROL_IDS = (101,102,103,104,105,110,111,112,120,121,130,131,132,133,134,140,141,142,144)
CLOCK_CHECK = 'PASS clock rules, native controls and in-window expiry'
STYLE_LINES = (
    'calendar42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed',
    'countdown42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed',
    'PASS widget-style42 native matrices and lifecycle',
)
SETTINGS_CHECK = 'PASS settings43: 13 native cases, language/theme/scale consumers, own HKCU cleanup and natural product exit'
SETTINGS_PRODUCT = 'PASS hidden unified settings panel: application preferences, language/theme/scale, explicit startup transactions and grouped saves'
SETTINGS_CASES = (
    'controls_hidden_tab_order','edit_focus_cancel_reload_zero_write','explicit_save_all_fields_and_qa_startup',
    'english_dark_scale_actual_consumer','traditional_simplified_and_light_actual_consumer',
    'five_scales_and_native_scroll_reachability','invalid_draft_save_failure_reverts_ui',
    'qa_disable_and_neighbor_preservation','external_file_guard_and_reload_recovery',
    'foreign_startup_preserved_and_failure_visible','original_settings_consume_shared_language_theme_scale',
    'escape_cancel_fonts_brush_released','qa_key_cleanup',
)
ACCOUNT_CHECK = 'PASS hidden account panel: native controls, isolated profile, timer and worker shutdown'
CHECKS = {
    'ClockCheck': CLOCK_CHECK,
    'CalendarCheck':'PASS calendar rules and hidden native controls',
    'CaptureCheck':'PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save',
    'CountdownCheck':'PASS countdown-days rules, storage and hidden native controls',
    'OrganizerCheck':'图标收纳检查完成：QaReport { model_cases: 19, file_cases: 12, storage_cases: 6, crash_cases: 3, native_cases: 10, foreground_preserved: true, input_desktop_preserved: true, fixture_bytes_preserved: true }',
    'TaskbarCheck':'PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters',
    'PerformanceCheck':'PASS hidden performance panel: CPU, physical memory, GPU and network, shared sampling, pause and resume',
    'WidgetStyleCheck':'\n'.join(STYLE_LINES),
    'SettingsCheck':SETTINGS_CHECK,
    'AccountCheck':ACCOUNT_CHECK,
}
OLD_CHECKS = {k:v for k,v in CHECKS.items() if k!='AccountCheck'}
OPEN_MODES = dict(Clock='--clock',Calendar='--calendar',Capture='--capture',Countdown='--countdown-days',
                  Organizer='--icon-collections',Taskbar='--taskbar',Performance='--performance',
                  Settings='--settings',Account='--account')
COMMANDS = {'Start-44.cmd':'','Rollback-43.cmd':'',
    'Clock-44.cmd':'Clock','Clock-Check-44.cmd':'ClockCheck',
    'Calendar-44.cmd':'Calendar','Calendar-Check-44.cmd':'CalendarCheck',
    'Capture-44.cmd':'Capture','Capture-Check-44.cmd':'CaptureCheck',
    'Countdown-44.cmd':'Countdown','Countdown-Check-44.cmd':'CountdownCheck',
    'Organizer-44.cmd':'Organizer','Organizer-Check-44.cmd':'OrganizerCheck',
    'Taskbar-44.cmd':'Taskbar','Check-44.cmd':'TaskbarCheck',
    'Performance-44.cmd':'Performance','Performance-Check-44.cmd':'PerformanceCheck',
    'Widget-Style-Check-44.cmd':'WidgetStyleCheck',
    'Settings-44.cmd':'Settings','Settings-Check-44.cmd':'SettingsCheck',
    'Account-44.cmd':'Account','Account-Check-44.cmd':'AccountCheck'}
TRIAL_MEMBERS = 11 + len(COMMANDS)


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def sha(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream,'sha256').hexdigest()


def write_json(path, value):
    with Path(path).open('x',encoding='utf8',newline='\n') as stream:
        json.dump(value,stream,ensure_ascii=False,indent=2)
        stream.write('\n')


def inventory(root):
    result = {}
    for path in Path(root).rglob('*'):
        meta = path.lstat()
        need(not path.is_symlink() and not getattr(meta,'st_file_attributes',0)&0x400,'输入含链接：'+str(path))
        if stat.S_ISREG(meta.st_mode):
            result[path.relative_to(root).as_posix()] = sha(path)
    return result


def tree_digest(files):
    return digest(json.dumps(sorted(files.items()),ensure_ascii=False,separators=(',',':')).encode('utf8'))


def verify_inputs(product, old, manifest):
    product,old,manifest = Path(product).resolve(strict=True),Path(old).resolve(strict=True),Path(manifest).resolve(strict=True)
    need(product.name=='product44-3' and old.parent.name=='product43-1','只接收最终 product44-3 / product43-1')
    need(sha(manifest)==MANIFEST_SHA,'manifest-3 身份不符')
    proof = json.loads((product/'verified.json').read_bytes())
    source = json.loads((product/'source.json').read_bytes())
    base = json.loads((old.parent/'verified.json').read_bytes())
    for root,receipt,version,count,tree in (
        (product,proof,VERSION_TEXT,SOURCE_FILES,SOURCE_TREE),
        (old.parent,base,BASE_VERSION,OLD_FILES,OLD_TREE)):
        need(receipt.get('passed') is True and receipt.get('source_preserved') is True
             and receipt['version']==version and receipt['files']==count and receipt['tree']==tree,
             '累计产品最终回执未通过或身份不符')
        need(sha(root/'HarborDock.exe')==receipt['exe_sha256'],'EXE 哈希不符')
        rows=inventory(root/'source')
        need(len(rows)==count and tree_digest(rows)==tree,'冻结源码树不符')
        for stage in receipt['stages'].values():
            need(stage['passed'] and stage['natural_exit'] and stage['input_desktop_unchanged']
                 and sha(root/stage['receipt'])==stage['receipt_sha256'],'累计阶段回执/退出不符')
    need(sha(old)==OLD_SHA and proof['exe_sha256']==EXPECTED_NEW_SHA
         and proof['manifest_sha256']==source['manifest_sha256']==MANIFEST_SHA
         and source['files']==SOURCE_FILES and source['tree']==SOURCE_TREE,'manifest/source/EXE未一致')
    plan=json.loads(manifest.read_bytes())
    for row in plan['overlay']:
        data=(product/'source'/row['path']).read_bytes()
        # 累计构建工具只对这两个元数据中的Dock版本锚点从43升级44。
        if row['path']=='crates/dock-preview/Cargo.toml':
            data=data.replace(b'version = "0.6.0-preview.44"',b'version = "0.6.0-preview.43"',1)
        elif row['path']=='Cargo.lock':
            data=data.replace(b'name = "harbor-dock-preview"\nversion = "0.6.0-preview.44"',
                              b'name = "harbor-dock-preview"\nversion = "0.6.0-preview.43"',1)
        need(digest(data)==row['after_sha256'],'manifest overlay 字节不符：'+row['path'])
    need({row['path']:row['after_sha256'] for row in source['changes']}==
         {row['path']:sha(product/'source'/row['path']) for row in source['changes']},'source.json最终变更字节不符')
    need(proof['stages']['workspace']['counts']==dict(passed=1247,failed=0,ignored=5,measured=0,filtered_out=0)
         and proof['stages']['workspace']['targets']==107,'累计 Rust 结果不符')
    need(proof['stages']['doctests']['counts']['passed']==3 and proof['stages']['doctests']['targets']==59,
         '文档测试结果不符')
    need(proof['stages']['account']['counts']['passed']==28 and proof['stages']['account-native']['passed'],
         '账号 Rust/原生累计阶段未通过')
    return proof


def product_identity(product, old):
    need(IDENTITY is not None and IDENTITY.get('mainline_passed_notice_received') is True,
         '等待主线最终通过通知及 bind_product.py 显式绑定')
    need(Path(product).resolve()==Path(IDENTITY['product']) and Path(old).resolve()==Path(IDENTITY['old']),
         '运行输入不在本次显式绑定中')
    proof=verify_inputs(product,old,Path(IDENTITY['manifest']))
    need(proof['exe_sha256']==NEW_SHA and sha(Path(product)/'verified.json')==IDENTITY['verified_sha256'],
         '绑定后产品回执或EXE改变')
    return proof
