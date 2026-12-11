import contextlib
import ctypes as c
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

from build_update_catalog import ROOT, catalog, load
from qualify_update_channel import FLAGS, evidence, validate
import update_panel_smoke as smoke
from performance_panel_smoke import CliResult, GET_FOREGROUND_WINDOW, private_cli, profile_environment
from update_panel_smoke import live_result


def delayed_native_fixture():
    """Called only inside a private_cli child; real WM_CREATE remains in flight."""
    from p1_window_smoke import K, U, bind
    w = smoke.w
    proc_type = c.WINFUNCTYPE(c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
    class WindowClass(c.Structure):
        _fields_ = [('style', w.UINT), ('proc', proc_type), ('class_extra', c.c_int),
                    ('window_extra', c.c_int), ('instance', w.HINSTANCE), ('icon', w.HICON),
                    ('cursor', w.HANDLE), ('background', w.HBRUSH),
                    ('menu', w.LPCWSTR), ('name', w.LPCWSTR)]
    register = bind(U, 'RegisterClassW', w.ATOM, c.POINTER(WindowClass))
    unregister = bind(U, 'UnregisterClassW', w.BOOL, w.LPCWSTR, w.HINSTANCE)
    create = bind(U, 'CreateWindowExW', w.HWND, w.DWORD, w.LPCWSTR, w.LPCWSTR,
                  w.DWORD, c.c_int, c.c_int, c.c_int, c.c_int, w.HWND, w.HMENU,
                  w.HINSTANCE, c.c_void_p)
    default = bind(U, 'DefWindowProcW', c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
    destroy = bind(U, 'DestroyWindow', w.BOOL, w.HWND)
    quit_loop = bind(U, 'PostQuitMessage', None, c.c_int)
    get_message = bind(U, 'GetMessageW', c.c_int, c.POINTER(w.MSG), w.HWND, w.UINT, w.UINT)
    dispatch = bind(U, 'DispatchMessageW', c.c_ssize_t, c.POINTER(w.MSG))
    instance = bind(K, 'GetModuleHandleW', w.HMODULE, w.LPCWSTR)(None)
    current_thread = bind(K, 'GetCurrentThreadId', w.DWORD)
    disable_ime = bind(c.WinDLL('imm32', use_last_error=True), 'ImmDisableIME', w.BOOL, w.DWORD)
    started = threading.Event()
    state = dict(panel=0, errors=[], created=0, constructed=False)
    labels = {smoke.CURRENT_ID:'当前版本：0.6.0-preview.26', smoke.STATUS:'尚未检查',
              smoke.LAST:'上次成功：尚无成功检查'}

    @proc_type
    def callback(hwnd, msg, wp, lp):
        if msg == 1:  # WM_CREATE: expose parent, then create controls gradually.
            state['panel'] = hwnd
            started.set()
            try:
                time.sleep(0.1)
                for ident in smoke.CONTROL_IDS:
                    control = create(0, 'STATIC', '', 0x40000000,
                                     0, 0, 180, 20, hwnd, ident, instance, None)
                    if not control:
                        raise c.WinError(c.get_last_error())
                    state['created'] += 1
                    time.sleep(0.015)
                # Controls exist before initialization completes, just as in
                # the product's create_controls -> render sequence.
                time.sleep(0.1)
                for ident, text in labels.items():
                    value = c.create_unicode_buffer(text)
                    smoke.message(smoke.GET_CHILD(hwnd, ident), 0xC, 0, c.addressof(value))
                state['constructed'] = True
                return 0
            except Exception as error:
                state['errors'].append(type(error).__name__)
                return -1
        if msg == 0x10:
            destroy(hwnd)
            return 0
        if msg == 2:
            quit_loop(0)
            return 0
        return default(hwnd, msg, wp, lp)

    def worker():
        registered = False
        try:
            # The owned hidden fixture thread has no text input and must not
            # acquire an IME teardown dependency on the interactive desktop.
            smoke.need(disable_ime(current_thread()), 'fixture_ime_initialization_failed')
            wc = WindowClass()
            wc.proc, wc.instance, wc.name = callback, instance, smoke.PANEL_CLASS
            smoke.need(register(c.byref(wc)), 'fixture_register_failed')
            registered = True
            panel = create(0, smoke.PANEL_CLASS, 'Owned readiness fixture', 0xCF0000,
                           0, 0, 220, 320, None, None, instance, None)
            smoke.need(panel, 'fixture_create_failed')
            msg = w.MSG()
            while True:
                got = get_message(c.byref(msg), None, 0, 0)
                smoke.need(got != -1, 'fixture_message_failed')
                if not got:
                    break
                dispatch(c.byref(msg))
        except Exception as error:
            state['errors'].append(str(error) if isinstance(error, ValueError) else type(error).__name__)
            started.set()
        finally:
            if registered:
                unregister(smoke.PANEL_CLASS, instance)

    thread = threading.Thread(target=worker, daemon=True)
    thread.start()
    try:
        smoke.need(started.wait(4), 'fixture_parent_timeout')
        smoke.need(state['panel'] and not state['errors'], 'fixture_parent_failed')
        before, problems = smoke.native_controls(state['panel'], os.getpid())
        smoke.need(len(before) < 9 and problems.get('controls'), 'fixture_did_not_expose_construction_race')
        began = time.monotonic()
        controls = smoke.ready_controls(state['panel'], os.getpid(), began+smoke.OPEN_SECONDS)
        elapsed = round((time.monotonic()-began)*1000)
        smoke.need(state['constructed'], 'fixture_ready_before_constructed')
        smoke.need(all(smoke.caption(controls[ident]) == text for ident, text in labels.items()),
                   'fixture_text_read_before_render')
        visible = bind(U, 'IsWindowVisible', w.BOOL, w.HWND)
        smoke.need(not visible(state['panel']), 'fixture_became_visible')
    finally:
        if state['panel'] and smoke.IS_WINDOW(state['panel']):
            smoke.message(state['panel'], 0x10)
        thread.join(5)
    smoke.need(not thread.is_alive() and not state['errors'], 'fixture_thread_did_not_exit')
    smoke.need(not smoke.IS_WINDOW(state['panel']), 'fixture_window_survived')
    return dict(passed=True, controls=state['created'], parent_observed_during_create=True,
                texts_after_render=True, hidden=True, thread_released=True, elapsed_ms=elapsed)


class RealNativeReadinessTests(unittest.TestCase):
    def test_delayed_wm_create_on_private_desktop_preserves_foreground(self):
        foreground, environment = GET_FOREGROUND_WINDOW(), dict(os.environ)
        with tempfile.TemporaryDirectory(prefix='UpdateReadyNative-') as folder:
            env = profile_environment(Path(folder)/'独立配置')
            code = ('import sys,json;sys.path.insert(0,'+repr(str(Path(__file__).parent))+');'
                    'from test_update_panel_smoke import delayed_native_fixture;'
                    'print(json.dumps([delayed_native_fixture() for _ in range(3)]))')
            result = private_cli(Path(sys.executable), ('-B', '-X', 'utf8', '-c', code), env, timeout=15)
            self.assertEqual((result.code, result.stderr), (0, ''), result.stderr)
            rows = json.loads(result.stdout)
            self.assertEqual(len(rows), 3)
            for row in rows:
                self.assertTrue(row['passed'] and row['parent_observed_during_create'])
                self.assertTrue(row['texts_after_render'] and row['hidden'] and row['thread_released'])
                self.assertEqual(row['controls'], 9)
                self.assertGreaterEqual(row['elapsed_ms'], 200)
            self.assertFalse((Path(env['LOCALAPPDATA'])/'HarborDesk').exists())
        self.assertEqual(dict(os.environ), environment)
        self.assertEqual(GET_FOREGROUND_WINDOW(), foreground)


class ReadyClock:
    def __init__(self):
        self.now = 0.0

    def __call__(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class NativeReadinessTests(unittest.TestCase):
    def setUp(self):
        self.clock = ReadyClock()
        self.panel, self.pid = 300, 20
        self.children = {ident:ident+10000 for ident in smoke.CONTROL_IDS}
        self.ready_at = dict.fromkeys(smoke.CONTROL_IDS, 0)
        self.parents, self.pids, self.dead = {}, {}, set()
        self.alive = True
        self.enterContext(patch.object(smoke, 'GET_CHILD', side_effect=lambda _panel, ident:
                          self.children[ident] if self.clock.now >= self.ready_at[ident] else 0))
        self.enterContext(patch.object(smoke, 'IS_WINDOW', side_effect=lambda hwnd:
                          self.alive and hwnd not in self.dead))
        self.enterContext(patch.object(smoke, 'GET_PARENT', side_effect=lambda hwnd:
                          self.parents.get(hwnd, self.panel)))
        self.enterContext(patch.object(smoke, 'getpid', side_effect=self.getpid))
        def getclass(_hwnd, name, _size):
            name.value = smoke.PANEL_CLASS
            return len(name.value)
        self.enterContext(patch.object(smoke, 'getclass', side_effect=getclass))
        self.send = self.enterContext(patch.object(smoke, 'send', return_value=1))

    def getpid(self, hwnd, pointer):
        c.cast(pointer, c.POINTER(smoke.w.DWORD)).contents.value = self.pids.get(hwnd, self.pid)
        return 1

    def ready(self, deadline=12):
        return smoke.ready_controls(self.panel, self.pid, deadline,
                                    clock=self.clock, sleep=self.clock.sleep)

    def test_waits_for_every_delayed_child_before_any_message_or_text_read(self):
        for i, ident in enumerate(smoke.CONTROL_IDS):
            self.ready_at[ident] = (i+1)*0.05
        with patch.object(smoke, 'caption', side_effect=AssertionError('premature text read')):
            controls = self.ready()
        self.assertEqual(controls, self.children)
        self.assertGreaterEqual(self.clock.now, 0.45)
        self.assertEqual(len(controls), 9)
        self.send.assert_called_once()
        args = self.send.call_args.args
        self.assertEqual(args[:6], (self.panel, 0, 0, 0, 0x23, 100))

    def test_timeout_lists_exact_missing_and_wrong_ownership_ids(self):
        self.ready_at[smoke.SOURCE] = 99
        self.parents[self.children[smoke.SUMS]] = 999
        self.pids[self.children[smoke.LAST]] = 21
        self.dead.add(self.children[smoke.DETAILS])
        with self.assertRaisesRegex(ValueError, 'update_panel_ready_timeout') as failed:
            self.ready()
        detail = json.loads(str(failed.exception).split(' ', 1)[1])
        self.assertEqual(detail, dict(timeout_ms=12000, controls={
            str(smoke.SOURCE):'missing', str(smoke.SUMS):'wrong_parent',
            str(smoke.LAST):'wrong_process', str(smoke.DETAILS):'destroyed'}))
        self.assertEqual(self.clock.now, 12)
        self.send.assert_not_called()

    def test_each_of_nine_ids_is_mandatory(self):
        for ident in smoke.CONTROL_IDS:
            with self.subTest(ident=ident):
                self.clock.now = 0
                self.ready_at[ident] = 99
                with self.assertRaisesRegex(ValueError, f'"{ident}": "missing"'):
                    self.ready(deadline=0.05)
                self.ready_at[ident] = 0
        self.send.assert_not_called()

    def test_destroyed_or_reused_parent_cannot_accept_controls(self):
        for reason in ('destroyed', 'wrong_process', 'wrong_class'):
            with self.subTest(reason=reason):
                self.clock.now = 0
                self.alive = reason != 'destroyed'
                self.pids[self.panel] = 21 if reason == 'wrong_process' else self.pid
                def getclass(_hwnd, name, _size):
                    name.value = 'OtherWindow' if reason == 'wrong_class' else smoke.PANEL_CLASS
                    return len(name.value)
                with patch.object(smoke, 'getclass', side_effect=getclass):
                    with self.assertRaisesRegex(ValueError, '"panel": "'+reason+'"'):
                        self.ready(deadline=0.05)
        self.send.assert_not_called()

    def test_message_readiness_is_bounded_by_the_same_deadline(self):
        def busy(*args):
            self.clock.sleep(args[5]/1000)
            return 0
        self.clock.now = 11.98
        self.send.side_effect = busy
        with self.assertRaisesRegex(ValueError, 'message_roundtrip_incomplete'):
            self.ready()
        self.assertEqual(self.clock.now, 12)
        self.assertLessEqual(self.send.call_args.args[5], 20)

    def test_replacement_during_roundtrip_must_be_revalidated(self):
        def replace_once(*_args):
            if self.send.call_count == 1:
                self.children[smoke.CHECK] += 1
            return 1
        self.send.side_effect = replace_once
        controls = self.ready()
        self.assertEqual(controls, self.children)
        self.assertEqual(self.send.call_count, 2)

    def mock_open(self):
        state = {'closed':False}
        self.pids[100] = 10
        def message(hwnd, msg, *_args):
            if msg == 0x111:
                self.clock.sleep(3)
            if msg == 0x10:
                state['closed'] = True
                self.alive = False
        self.enterContext(patch.object(smoke, 'message', side_effect=message))
        self.enterContext(patch.object(smoke, 'windows', side_effect=lambda _desktop:
                          [self.panel] if self.clock.now >= 9 and not state['closed'] else []))
        self.enterContext(patch.object(smoke, 'open_process', return_value=123))
        self.enterContext(patch.object(smoke, '_process_image', return_value=Path('fixture.exe')))
        self.wait = self.enterContext(patch.object(smoke, 'wait', return_value=0))
        def exitcode(_handle, pointer):
            c.cast(pointer, c.POINTER(smoke.w.DWORD)).contents.value = 0
            return 1
        self.enterContext(patch.object(smoke, 'exitcode', side_effect=exitcode))
        self.release = self.enterContext(patch.object(smoke, 'release'))
        self.terminate = self.enterContext(patch.object(smoke, 'terminate'))

    def test_open_menu_parent_and_children_share_original_twelve_seconds(self):
        self.mock_open()
        self.ready_at[smoke.LINK_STATUS] = 11
        with smoke.opened(Path('fixture.exe'), 100, 200,
                          clock=self.clock, sleep=self.clock.sleep) as (panel, controls):
            self.assertEqual((panel, controls), (self.panel, self.children))
            self.assertGreaterEqual(self.clock.now, 11)
            self.assertLess(self.clock.now, 12)
        self.wait.assert_any_call(123, 7500)
        self.release.assert_called_once_with(123)
        self.terminate.assert_not_called()

    def test_construction_timeout_cleans_up_owned_process_without_resetting_budget(self):
        self.mock_open()
        self.ready_at[smoke.LINK_STATUS] = 12.5
        with self.assertRaisesRegex(ValueError, '"4609": "missing"'):
            with smoke.opened(Path('fixture.exe'), 100, 200,
                              clock=self.clock, sleep=self.clock.sleep):
                self.fail('yielded an incomplete panel')
        self.assertEqual(self.clock.now, 12)
        self.wait.assert_any_call(123, 7500)
        self.release.assert_called_once_with(123)
        self.terminate.assert_not_called()

    def test_readiness_ids_survive_a_second_cleanup_failure(self):
        self.mock_open()
        self.ready_at[smoke.CHECK] = 99
        self.wait.return_value = smoke.WAIT_TIMEOUT
        with self.assertRaisesRegex(ValueError, '"4603": "missing".*cleanup: panel close'):
            with smoke.opened(Path('fixture.exe'), 100, 200,
                              clock=self.clock, sleep=self.clock.sleep):
                self.fail('yielded an incomplete panel')
        self.terminate.assert_called_once_with(123, 1)
        self.release.assert_called_once_with(123)


class UpdateGateTests(unittest.TestCase):
    def setUp(self):
        self.entry=catalog('0.6.0-preview.25',load(ROOT/'docs/validation/portable-25.json'))
        self.sha,self.old='a'*64,'b'*64
        from test_qualify_updates import raw
        self.proof=raw()

    def test_offline_is_separate_from_real_request(self):
        self.assertNotIn('live_catalog',validate(self.proof,self.sha,self.old))
        with self.assertRaises(ValueError):validate(self.proof,self.sha,self.old,expected=self.entry)

    def test_failure_or_enabled_downgrade_cannot_pass(self):
        for message, buttons in [('检查失败',[False]*3),('目录版本早于当前版本，保留当前版本',[True,False,False])]:
            with self.assertRaises(ValueError):live_result(self.entry,message,'上次成功 '+message,'',buttons)

    def test_same_and_newer_offer_detail_must_match(self):
        entry={**self.entry,'version':'0.6.0-preview.26'}
        same='目录与当前版本相同'
        self.assertEqual(live_result(entry,same,'上次成功 '+same,'',[False]*3)['relation'],'same')
        entry={**self.entry,'version':'0.6.0-preview.27'}
        newer='发现较新候选版本 '+entry['version']; details=' '.join(entry[k] for k in ('version','artifact_commit','portable_sha256','source_sha256'))
        self.assertEqual(live_result(entry,newer,'上次成功 '+newer,details,[True]*3)['relation'],'newer')
        with self.assertRaises(ValueError):live_result(entry,newer,'上次成功 '+newer,details.replace(entry['source_sha256'],''),[True]*3)

    def test_real_receipt_bytes_and_two_panel_runs_required(self):
        older='目录版本早于当前版本，保留当前版本'; self.proof['live_catalog']=live_result(self.entry,older,'上次成功 '+older,'',[False]*3)
        with tempfile.TemporaryDirectory() as tmp:
            d=Path(tmp);(d/'result.json').write_text(json.dumps(self.proof),encoding='utf8')
            (d/'catalog.json').write_text(json.dumps(self.entry),encoding='utf8')
            self.assertEqual(evidence(d,self.sha,self.old)['live_catalog']['relation'],'older')
            (d/'catalog.json').write_text(json.dumps(self.entry|{'portable_sha256':'0'*64}),encoding='utf8')
            with self.assertRaises(ValueError):evidence(d,self.sha,self.old)
        with self.assertRaises(ValueError):validate(self.proof|{'new_panel_processes':1},self.sha,self.old,expected=self.entry)
        with self.assertRaises(ValueError):validate(self.proof,self.old,self.sha,expected=self.entry)


class CliObservationTests(unittest.TestCase):
    def test_reports_exact_stage_timeout_and_completed_cli_without_paths(self):
        with tempfile.TemporaryDirectory() as folder:
            env=profile_environment(Path(folder)/'独立配置')
            done=[{'stage':'candidate_version'}, {'stage':'previous_version'}]
            with patch.object(smoke,'private_cli',side_effect=AssertionError('cli_timeout')) as run:
                with self.assertRaises(smoke.CliFailure) as failed:
                    smoke.checked_cli(Path(folder)/'HarborDock.exe','--updates-check',env,
                        role='candidate',expected=smoke.SELF_CHECK,completed=done,
                        clock=iter([10.0,55.0]).__next__,timeout=45)
            row=failed.exception.detail
            self.assertEqual(row['stage'],'candidate_hidden_self_check')
            self.assertEqual(row['argument'],'--updates-check')
            self.assertEqual((row['timeout_ms'],row['elapsed_ms']),(45000,45000))
            self.assertEqual(row['reason'],'cli_timeout')
            self.assertEqual(row['completed_cli'],done)
            self.assertEqual(row['profile_before'],{'directory_exists':True,'harbordesk_exists':False})
            self.assertEqual(row['profile_after'],row['profile_before'])
            self.assertNotIn(folder,str(failed.exception))
            self.assertEqual(run.call_args.kwargs,{'timeout':45})

    def test_version_failure_identifies_candidate_or_previous(self):
        for role in ('candidate','previous'):
            with self.subTest(role=role),tempfile.TemporaryDirectory() as folder:
                env={'LOCALAPPDATA':folder}; done=[]
                with patch.object(smoke,'private_cli',return_value=CliResult(1,'private value','private error')):
                    with self.assertRaises(smoke.CliFailure) as failed:
                        smoke.checked_cli(Path(folder)/'a.exe','--version',env,
                            role=role,expected='expected',completed=done)
                row=failed.exception.detail
                self.assertEqual(row['stage'],role+'_version')
                self.assertEqual(row['reason'],'unexpected_cli_result')
                self.assertEqual(row['exit_code'],1)
                self.assertEqual(done,[])
                self.assertEqual(row['timeout_ms'],15000)
                self.assertNotIn('private value',str(failed.exception))
                self.assertNotIn('private error',str(failed.exception))

    def test_success_receipts_do_not_create_product_profile(self):
        with tempfile.TemporaryDirectory() as folder:
            local=Path(folder)/'new-profile'; env={'LOCALAPPDATA':str(local)}; done=[]
            with patch.object(smoke,'private_cli',return_value=CliResult(0,'expected','')):
                smoke.checked_cli(Path(folder)/'a.exe','--version',env,
                    role='candidate',expected='expected',completed=done)
            self.assertEqual(len(done),1)
            self.assertFalse(local.exists())
            self.assertEqual(done[0]['stdout_bytes'],8)
            self.assertEqual(done[0]['stderr_bytes'],0)

    def test_os_error_does_not_disclose_profile_or_image_path(self):
        with tempfile.TemporaryDirectory() as folder:
            with patch.object(smoke,'private_cli',side_effect=OSError('failed '+folder)):
                with self.assertRaises(smoke.CliFailure) as failed:
                    smoke.checked_cli(Path(folder)/'a.exe','--version',{'LOCALAPPDATA':folder},
                        role='candidate',expected='expected',completed=[])
            self.assertEqual(failed.exception.detail['reason'],'OSError')
            self.assertNotIn(folder,str(failed.exception))

    def test_real_timeout_releases_only_owned_child_and_preserves_environment(self):
        original=dict(os.environ); foreground=GET_FOREGROUND_WINDOW()
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder); env=profile_environment(root/'独立配置')
            pid_file=root/'owned-child.pid'
            code=f"import os,pathlib,time;pathlib.Path({str(pid_file)!r}).write_text(str(os.getpid()));time.sleep(30)"
            def fixture(_exe,_args,environment,timeout):
                return private_cli(Path(sys.executable),('-B','-X','utf8','-c',code),environment,timeout=timeout)
            with patch.object(smoke,'private_cli',side_effect=fixture):
                with self.assertRaises(smoke.CliFailure) as failed:
                    smoke.checked_cli(Path(folder)/'a.exe','--updates-check',env,role='candidate',
                        expected=smoke.SELF_CHECK,completed=[],timeout=0.4)
            self.assertTrue(pid_file.is_file())
            pid=int(pid_file.read_text())
            handle=smoke.open_process(0x100000,False,pid)
            if handle:
                try:self.assertEqual(smoke.wait(handle,0),0,'owned child still alive after timeout')
                finally:smoke.release(handle)
            self.assertEqual(failed.exception.detail['reason'],'cli_timeout')
            self.assertEqual(failed.exception.detail['stage'],'candidate_hidden_self_check')
            self.assertFalse((root/'独立配置'/'HarborDesk').exists())
            self.assertNotIn(folder,str(failed.exception))
        self.assertEqual(dict(os.environ),original)
        self.assertEqual(GET_FOREGROUND_WINDOW(),foreground)


class UpdatePairFixture:
    """Synthetic files and native ports exercise the runner, never a product EXE."""

    def setUp(self):
        temporary=tempfile.TemporaryDirectory(prefix='UpdatePairs-')
        self.addCleanup(temporary.cleanup)
        self.root=Path(temporary.name)
        self.exe,self.old=self.root/'候选 版本.exe',self.root/'回退 版本.exe'
        self.exe.write_bytes(b'candidate fixture; never executable')
        self.old.write_bytes(b'previous fixture; never executable')
        self.sha,self.oldsha=smoke.sha256(self.exe),smoke.sha256(self.old)
        self.manifest_dir=self.root/'docs'/'validation';self.manifest_dir.mkdir(parents=True)
        self.enterContext(patch.object(smoke,'ROOT',self.root))
        self.lifecycle=[];self.clicks=[];self.dock_runs=[];self.active=None
        self.status='尚未检查；点击“检查更新”连接候选目录。'
        self.last='上次成功：本次打开尚无成功检查'
        self.links=False;self.close_failure=False;self.mutate=None;self.menu_override=None
        self.select(25)
        self.cli=self.enterContext(patch.object(smoke,'private_cli',side_effect=self.fake_cli))
        self.docks=self.enterContext(patch.object(smoke,'run_dock',side_effect=self.fake_dock))
        self.enterContext(patch.object(smoke,'opened',side_effect=self.fake_opened))
        self.enterContext(patch.object(smoke,'menu_entries',side_effect=self.fake_menu))
        self.enterContext(patch.object(smoke,'windows',return_value=[]))
        self.enterContext(patch.object(smoke,'GET_CHILD',side_effect=lambda _panel,ident:ident))
        self.enterContext(patch.object(smoke,'caption',side_effect=self.fake_caption))
        self.enterContext(patch.object(smoke,'ENABLED',side_effect=lambda ident:ident==smoke.CHECK or self.links))
        self.enterContext(patch.object(smoke,'message',side_effect=self.fake_message))
        observe=smoke.observe_idle
        def fast_observe(controls,version):
            ticks=iter([0.0,0.125,0.25])
            return observe(controls,version,clock=ticks.__next__,sleep=lambda _seconds:None)
        self.idle=self.enterContext(patch.object(smoke,'observe_idle',side_effect=fast_observe))

    def select(self,previous_preview):
        self.previous_preview=previous_preview
        current,previous=smoke.pair_versions(previous_preview)
        self.versions={self.exe:'HarborDesk Dock '+current,self.old:'HarborDesk Dock '+previous}
        self.manifest=self.manifest_dir/f'preview-{previous_preview}.json'
        self.manifest.write_text(json.dumps(dict(version=self.versions[self.old],binary_sha256=self.oldsha)),encoding='utf8')

    def fake_cli(self,exe,args,_environment,timeout):
        if args==('--version',):return CliResult(0,self.versions[exe],'')
        self.assertEqual((exe,args,timeout),(self.exe,('--updates-check',),45))
        return CliResult(0,smoke.SELF_CHECK,'')

    def fake_dock(self,exe,local,args,action):
        self.assertEqual(args,('--windowed',))
        self.assertEqual(os.environ['LOCALAPPDATA'],str(local))
        self.dock_runs.append((exe,local))
        self.active=exe;self.status='尚未检查；点击“检查更新”连接候选目录。'
        self.last='上次成功：本次打开尚无成功检查';self.links=False
        action(100,200)
        if self.mutate:self.mutate(exe,local)

    @contextlib.contextmanager
    def fake_opened(self,exe,_dock,_desktop):
        self.assertEqual(exe,self.active)
        self.lifecycle.append(('open',exe))
        yield 300, {ident:ident for ident in smoke.CONTROL_IDS}
        if self.close_failure and exe==self.old:raise ValueError('previous panel did not exit')
        self.lifecycle.append(('closed',exe))

    def fake_menu(self,_dock):
        if self.menu_override is not None and self.active==self.old:return self.menu_override
        return [(164,'系统性能')] if self.active==self.old and self.previous_preview==25 else [(165,'检查更新')]

    def fake_caption(self,ident):
        return {
            smoke.CURRENT_ID:'当前版本：'+self.versions[self.active].removeprefix('HarborDesk Dock '),
            smoke.STATUS:self.status,smoke.LAST:self.last,smoke.DETAILS:'',
        }.get(ident,'')

    def fake_message(self,control,message,*_args):
        self.assertEqual((control,message),(smoke.CHECK,0x00F5),'only explicit catalog checks may click a control')
        self.clicks.append(self.active)
        self.status='目录版本早于当前版本，保留当前版本'
        self.last='上次成功 12:00：'+self.status



class AdjacentPairTests(UpdatePairFixture, unittest.TestCase):
    def test_default_26_25_retains_absent_165_and_historical_report_validation(self):
        original=dict(os.environ);before=self.manifest.read_bytes(),self.manifest.stat().st_mtime_ns
        proof=smoke.run(self.exe,self.old)
        self.assertTrue(proof['passed'])
        self.assertEqual((proof['candidate_version'],proof['previous_version']),(smoke.CURRENT,smoke.OLD))
        self.assertTrue(proof['rollback_update_menu_absent'])
        self.assertNotIn('rollback_update_menu_present',proof)
        self.assertNotIn('previous_preview',proof)
        self.assertNotIn('previous_proof',proof)
        self.assertEqual(proof['new_panel_processes'],2)
        self.assertEqual(self.lifecycle,[('open',self.exe),('closed',self.exe)]*2)
        self.assertEqual([exe for exe,_local in self.dock_runs],[self.exe,self.old,self.exe])
        self.assertEqual(len({local for _exe,local in self.dock_runs}),1)
        self.assertTrue(proof['profile_sentinel_preserved'] and proof['binaries_unchanged'])
        self.assertEqual(self.clicks,[])
        self.assertEqual([call.kwargs['timeout'] for call in self.cli.call_args_list],[15,15,45])
        self.assertNotIn('live_catalog',validate(proof,self.sha,self.oldsha))
        self.assertEqual(dict(os.environ),original)
        self.assertEqual((self.manifest.read_bytes(),self.manifest.stat().st_mtime_ns),before)

    def test_27_26_opens_both_owned_children_and_reports_bare_pair_versions(self):
        self.select(26)
        proof=smoke.run(self.exe,self.old,previous_preview=26)
        self.assertEqual((proof['candidate_version'],proof['previous_version']),('0.6.0-preview.27','0.6.0-preview.26'))
        self.assertEqual((proof['candidate_preview'],proof['previous_preview']),(27,26))
        self.assertEqual((proof['new_panel_processes'],proof['previous_panel_processes']),(2,1))
        self.assertTrue(proof['rollback_update_menu_present'] and proof['previous_closed_process_and_windows'])
        self.assertNotIn('rollback_update_menu_absent',proof)
        self.assertEqual(self.lifecycle,[('open',self.exe),('closed',self.exe),('open',self.old),
                                         ('closed',self.old),('open',self.exe),('closed',self.exe)])
        self.assertEqual(proof['previous_proof']['kind'],'published')
        self.assertEqual(proof['previous_proof']['binary_sha256'],self.oldsha)
        self.assertEqual(self.idle.call_count,3)
        self.assertEqual(self.clicks,[])
        self.assertIsNone(proof['live_catalog'])
        with self.assertRaises(ValueError):validate(proof,self.sha,self.oldsha)

    def test_explicit_freeze_works_before_public_26_proof_and_is_read_only(self):
        self.select(26);freeze=self.root/'显式封存.json';self.manifest.rename(freeze)
        before=freeze.read_bytes(),freeze.stat().st_mtime_ns
        proof=smoke.run(self.exe,self.old,previous_preview=26,previous_proof=freeze)
        self.assertTrue(proof['passed'])
        self.assertEqual(proof['previous_proof']['kind'],'explicit_freeze')
        self.assertEqual(proof['previous_proof']['document_sha256'],smoke.sha256(freeze))
        self.assertNotIn(str(self.root),json.dumps(proof))
        self.assertEqual((freeze.read_bytes(),freeze.stat().st_mtime_ns),before)
        self.assertFalse(self.manifest.exists())

    def test_missing_proof_never_accepts_version_label_or_autogenerates_a_hash(self):
        self.select(26);self.manifest.unlink()
        with self.assertRaisesRegex(ValueError,'previous proof unavailable'):
            smoke.run(self.exe,self.old,previous_preview=26)
        self.cli.assert_not_called();self.docks.assert_not_called()
        self.assertFalse(self.manifest.exists())

    def test_bad_proof_fails_before_any_cli_or_gui(self):
        self.select(26)
        base=dict(version=self.versions[self.old],binary_sha256=self.oldsha)
        for fields in ({'version':'HarborDesk Dock 0.6.0-preview.25'}, {'released':False}, {'released':'false'},
                       {'binary_sha256':'0'*64}, {'binary_sha256':'A'*64}, {'binary_sha256':None},
                       {'version':self.versions[self.old]+'-dev'}):
            with self.subTest(fields=fields):
                self.manifest.write_text(json.dumps(base|fields),encoding='utf8')
                with self.assertRaises(ValueError):smoke.run(self.exe,self.old,previous_preview=26)
        self.cli.assert_not_called();self.docks.assert_not_called()

    def test_duplicate_nonobject_nonfinite_oversize_proof_rejected(self):
        self.select(26)
        for raw in (b'{broken',b'[]',b'null',b'{"x":NaN}',b'{"x":Infinity}',
                    b'{"binary_sha256":"a","binary_sha256":"b"}',b' '* (smoke.PROOF_LIMIT+1)):
            with self.subTest(prefix=raw[:30]):
                self.manifest.write_bytes(raw)
                with self.assertRaises(ValueError):smoke.run(self.exe,self.old,previous_preview=26)
        self.cli.assert_not_called();self.docks.assert_not_called()

    def test_historical_proof_cannot_be_overridden_by_explicit_freeze(self):
        with self.assertRaises(ValueError):smoke.run(self.exe,self.old,previous_proof=self.manifest)
        self.cli.assert_not_called();self.docks.assert_not_called()

    def test_wrong_actual_27_or_26_version_never_opens_a_panel(self):
        self.select(26)
        for binary,bad in ((self.exe,'HarborDesk Dock 0.6.0-preview.26'),
                           (self.old,'HarborDesk Dock 0.6.0-preview.25')):
            with self.subTest(binary=binary.name):
                before=self.versions[binary];self.versions[binary]=bad
                with self.assertRaises(smoke.CliFailure):smoke.run(self.exe,self.old,previous_preview=26)
                self.versions[binary]=before
        self.docks.assert_not_called()

    def test_same_executable_is_rejected_before_any_cli_or_gui(self):
        self.exe.write_bytes(self.old.read_bytes())
        with self.assertRaisesRegex(ValueError,'distinct bytes'):smoke.run(self.exe,self.old)
        self.cli.assert_not_called();self.docks.assert_not_called()

    def test_both_new_mode_menus_and_previous_normal_exit_are_required(self):
        self.select(26)
        for menu in ([],[(165,'错误标题')],[(165,'检查更新'),(165,'检查更新')]):
            with self.subTest(menu=menu):
                self.menu_override=menu
                with self.assertRaises(ValueError):smoke.run(self.exe,self.old,previous_preview=26)
        self.menu_override=None;self.close_failure=True
        with self.assertRaisesRegex(ValueError,'previous panel did not exit'):
            smoke.run(self.exe,self.old,previous_preview=26)

    def test_historical_25_menu_must_remain_absent(self):
        self.menu_override=[(164,'系统性能'),(165,'检查更新')]
        with self.assertRaisesRegex(ValueError,'wrong .25 rollback menu'):smoke.run(self.exe,self.old)

    def test_previous_panel_displayed_version_must_match_actual_version(self):
        self.select(26)
        caption=self.fake_caption
        with patch.object(smoke,'caption',side_effect=lambda ident:
                          '当前版本：0.6.0-preview.25' if self.active==self.old and ident==smoke.CURRENT_ID
                          else caption(ident)):
            with self.assertRaisesRegex(ValueError,'wrong displayed version'):
                smoke.run(self.exe,self.old,previous_preview=26)

    def test_skipped_native_callbacks_cannot_claim_a_pass(self):
        self.select(26)
        self.docks.side_effect=lambda *_args,**_kwargs:None
        with self.assertRaisesRegex(ValueError,'candidate panel processes'):
            smoke.run(self.exe,self.old,previous_preview=26)

    def test_sentinel_or_either_executable_change_cannot_pass(self):
        self.select(26)
        original=self.exe.read_bytes(),self.old.read_bytes()
        changes=[lambda _exe,local:(local/'HarborDesk'/'profile-preservation.txt').write_bytes(b'changed'),
                 lambda _exe,_local:self.exe.write_bytes(b'changed candidate'),
                 lambda _exe,_local:self.old.write_bytes(b'changed rollback')]
        for change in changes:
            with self.subTest(change=changes.index(change)):
                self.exe.write_bytes(original[0]);self.old.write_bytes(original[1]);self.mutate=change
                with self.assertRaises(ValueError):smoke.run(self.exe,self.old,previous_preview=26)

    def test_live_check_is_explicit_and_only_first_candidate_panel_is_clicked(self):
        self.select(26)
        entry=catalog('0.6.0-preview.25',load(ROOT/'docs/validation/portable-25.json'))
        proof=smoke.run(self.exe,self.old,entry,previous_preview=26)
        self.assertEqual(self.clicks,[self.exe])
        self.assertEqual(proof['live_catalog']['relation'],'older')
        self.assertEqual(proof['previous_panel_processes'],1)


class PairInterfaceTests(unittest.TestCase):
    def test_versions_reject_cross_level_suffixes_and_unsupported_selectors(self):
        for previous in (25,26):
            current,old=smoke.pair_versions(previous)
            smoke.validate_versions('HarborDesk Dock '+current,'HarborDesk Dock '+old,previous_preview=previous)
            for pair in ((old,old),(current,current),(current+'-dev',old),(current,old+'+local'),
                         ('0.6.1-preview.'+str(previous+1),'0.6.1-preview.'+str(previous))):
                with self.subTest(pair=pair),self.assertRaises(ValueError):
                    smoke.validate_versions(*('HarborDesk Dock '+v for v in pair),previous_preview=previous)
        for previous in (24,27,None,True,'26',26.0):
            with self.subTest(previous=previous),self.assertRaises(ValueError):smoke.pair_versions(previous)

    def test_live_relation_uses_selected_current_version(self):
        entry=dict(version='0.6.0-preview.26')
        older='目录版本早于当前版本，保留当前版本'
        self.assertEqual(smoke.live_result(entry,older,'上次成功 '+older,'',[False]*3,
                         current_version='0.6.0-preview.27')['relation'],'older')
        with self.assertRaises(ValueError):smoke.live_result(entry,older,'上次成功 '+older,'',[False]*3)

    def test_implicit_check_during_idle_observation_is_rejected(self):
        controls={ident:ident for ident in range(smoke.CURRENT_ID,smoke.LINK_STATUS+1)}
        with patch.object(smoke,'idle_controls',side_effect=[('尚未检查','无成功'),('正在检查','无成功')]), \
                self.assertRaisesRegex(ValueError,'implicit update check'):
            smoke.observe_idle(controls,'0.6.0-preview.27',clock=lambda:0,sleep=lambda _seconds:None)

    def test_cli_preserves_default_and_forwards_new_selector_and_proof(self):
        for flags,previous,proof in (([],25,None),(['--previous-preview','25'],25,None),
                (['--previous-preview','26','--previous-proof','封存 目录/freeze.json'],26,Path('封存 目录/freeze.json'))):
            with self.subTest(flags=flags),patch.object(smoke,'run',return_value={'passed':True}) as run, \
                    contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(smoke.main(['候选.exe','--previous','回退.exe',*flags]),0)
            run.assert_called_once_with(Path('候选.exe'),Path('回退.exe'),None,
                                        previous_preview=previous,previous_proof=proof)
        for flags in (['--previous-preview','24'],['--previous-preview','27'],['--previous-preview','bad'],
                      ['--previous-proof','freeze.json']):
            with self.subTest(flags=flags),contextlib.redirect_stderr(io.StringIO()),self.assertRaises(SystemExit):
                smoke.parse_args(['new.exe','--previous','old.exe',*flags])

    def test_cli_does_not_turn_a_failed_report_into_exit_zero(self):
        output=io.StringIO()
        with patch.object(smoke,'run',return_value={'passed':False}),contextlib.redirect_stdout(output):
            self.assertEqual(smoke.main(['new.exe','--previous','old.exe']),1)
        self.assertIs(json.loads(output.getvalue())['passed'],False)


if __name__=='__main__':unittest.main()
