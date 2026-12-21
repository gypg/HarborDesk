"""Actual provider selection/playback, queue restart, optional renderers and retry."""
import ctypes as C,json,shutil,sys,time,os
from pathlib import Path
from ctypes import wintypes as W
from music50_qa import Suite,BIN,ROOT,REQUESTS
from native_process import Native
suite=Suite(sys.argv[1])
U=C.WinDLL('user32',use_last_error=True)
U.SendMessageW.argtypes=[C.c_void_p,C.c_uint,C.c_size_t,C.c_ssize_t];U.SendMessageW.restype=C.c_ssize_t
U.PostMessageW.argtypes=U.SendMessageW.argtypes;U.PostMessageW.restype=C.c_int
U.GetDlgItem.argtypes=[C.c_void_p,C.c_int];U.GetDlgItem.restype=C.c_void_p
U.IsWindowVisible.argtypes=[C.c_void_p];U.IsWindowVisible.restype=C.c_int
U.IsWindow.argtypes=[C.c_void_p];U.IsWindow.restype=C.c_int
K = C.WinDLL("kernel32", use_last_error=True)
K.CreateFileW.argtypes = [W.LPCWSTR, W.DWORD, W.DWORD, C.c_void_p, W.DWORD, W.DWORD, W.HANDLE]
K.CreateFileW.restype = W.HANDLE
K.ReadFile.argtypes = [W.HANDLE, C.c_void_p, W.DWORD, C.POINTER(W.DWORD), C.c_void_p]
K.ReadFile.restype = W.BOOL
K.GetFileSizeEx.argtypes = [W.HANDLE, C.POINTER(C.c_longlong)]
K.GetFileSizeEx.restype = W.BOOL
K.CloseHandle.argtypes = [W.HANDLE]
K.CloseHandle.restype = W.BOOL


def shared_text(path):
    handle = K.CreateFileW(str(path), 0x80000000, 7, None, 3, 0x80, None)
    if handle == C.c_void_p(-1).value:
        raise C.WinError(C.get_last_error())
    try:
        size = C.c_longlong()
        if not K.GetFileSizeEx(handle, C.byref(size)):
            raise C.WinError(C.get_last_error())
        if not 0 <= size.value <= 1024 * 1024:
            raise OSError("State report exceeded 1 MiB")
        raw = C.create_string_buffer(size.value)
        got = W.DWORD()
        if not K.ReadFile(handle, raw, size.value, C.byref(got), None) or got.value != size.value:
            raise C.WinError(C.get_last_error())
        return raw.raw.decode("utf8")
    finally:
        K.CloseHandle(handle)


class UI:
    def __init__(self,label,profile=None,visual=None):
        self.label=label;self.folder=suite.folder/label;self.folder.mkdir();self.profile=profile or self.folder/'profile/Music';self.report=self.folder/'state.json'
        args=[Path(os.environ['HARBOR_MUSIC50_PRODUCT']),'--music-online','--profile',self.profile,'--config',suite.settings,'--hidden','--state-report',self.report]
        if visual:args+=['--visual-config',visual]
        self.p=Native(args,ROOT);self.p.enter();self.hwnd=0;self.passed=False
        s=self.wait(lambda s:'ready' in s.get('events',[]));self.hwnd=s['hwnd'];assert not U.IsWindowVisible(self.hwnd)
    def snap(self):
        try:return json.loads(shared_text(self.report))
        except (OSError,json.JSONDecodeError):return {}
    def wait(self,pred,limit=22):
        end=time.time()+limit
        while time.time()<end:
            s=self.snap()
            if pred(s):return s
            assert self.p.poll() is None,(self.label,self.p.poll(),s)
            time.sleep(.04)
        raise AssertionError((self.label,'timeout',self.snap()))
    def cmd(self,i):U.SendMessageW(self.hwnd,0x111,i,0)
    def combo(self,i,index):U.SendMessageW(U.GetDlgItem(self.hwnd,i),0x14e,index,0);U.SendMessageW(self.hwnd,0x111,i|(1<<16),0)
    def play(self,provider,index=0,mode=1):
        self.combo(5900,provider);self.combo(5901,mode);self.combo(5893,2)
        b=C.create_unicode_buffer('Owned');U.SendMessageW(U.GetDlgItem(self.hwnd,5890),0xc,0,C.addressof(b));self.cmd(5891)
        self.wait(lambda s:s.get('online',{}).get('results',0)>0 and not s['online']['busy'])
        U.SendMessageW(U.GetDlgItem(self.hwnd,5892),0x186,index,0);self.cmd(5895)
        s=self.playing();(self.folder/'playing.json').write_text(json.dumps(s,ensure_ascii=False,indent=2),encoding='utf-8');return s
    def playing(self):return self.wait(lambda s:s.get('playback',{}).get('status')=='Playing' and (s['playback'].get('position_ms') or 0)>120)
    def close(self,kind='SC_CLOSE'):
        assert U.PostMessageW(self.hwnd,0x10 if kind=='WM_CLOSE' else 0x112,0 if kind=='WM_CLOSE' else 0xf060,0)
        assert self.p.wait(26)==0;end=self.snap();assert not U.IsWindow(self.hwnd)
        for e in ['WM_CLOSE','WM_DESTROY','WM_NCDESTROY','DefWindowProc(WM_NCDESTROY)','message-loop-exit']:assert e in end['events']
        if kind=='SC_CLOSE':assert 'SC_CLOSE/default' in end['events']
        self.passed=True
    def finish(self):
        receipt=self.p.close();suite.results.append(dict(test=self.label,passed=self.passed,isolation=receipt,final_state=self.snap()));suite.save()
def visual_config(label,assets):
    p=suite.folder/(label+'.json');p.write_text(json.dumps(dict(version=1,browser=r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe',assets=str(assets),mode='mineradio',headless=True)));return p
def rendered(s):
    return any(e.get('renderedFrames',0)>3 or (e.get('referenceRenders',0)>0 and (e.get('stageCanvases',0)>0 or 'Owned' in e.get('stageText',''))) for e in s.get('visual',{}).get('events',[]))
try:
    for provider in [1,2]:
        for mode in [0,1]:
            label=f'provider-control-{provider}-'+('stream' if mode else 'prefetch');ui=UI(label)
            try:
                s=ui.play(provider,mode=mode);assert s['online']['provider']==['netease-gateway','qq-native','kugou-native'][provider]
                if mode:assert s['playback']['stream']['ranges']['unique_bytes']<s['playback']['stream']['ranges']['length']
                ui.close('WM_CLOSE' if mode==0 else 'SC_CLOSE')
            finally:ui.finish()
    # Persisted stream descriptor -> verified complete cache -> restarted native MF.
    ui=UI('queue-seed-stream');profile=ui.profile
    try:
        ui.play(1);entry=next((profile/'online-cache').glob('*.hstream'))
        complete=suite.command('queue-stream-complete-cache',BIN/'music50-cache-probe.exe',suite.configs['qq-native'],entry,'fill');assert complete['restored'] and not complete['ranges']['cache_warning']
        ui.close('SC_CLOSE')
    finally:ui.finish()
    before=len(REQUESTS);ui=UI('queue-reopen-no-network',profile)
    try:
        assert ui.snap()['playback']['queue_count']>0;ui.cmd(5805);s=ui.playing();assert '已恢复校验通过' in s['playback']['stream']['detail'] and len(REQUESTS)==before
        ui.close('WM_CLOSE')
    finally:ui.finish()
    # Deliberately alter only this harness-owned copy, then retry the same control.
    assets=suite.folder/'owned-visual-assets';shutil.copytree(ROOT/'crates/music-visuals/assets',assets)
    cfg=visual_config('owned-visual',assets)
    for close in ['WM_CLOSE','SC_CLOSE']:
        ui=UI('visual-native-'+close,visual=cfg)
        try:
            ui.play(0);host=assets/'host50.js';host.chmod(0o600);original=host.read_bytes()
            host.write_bytes(original+b'\n// owned QA hash failure\n');ui.cmd(5902)
            ui.wait(lambda s:'visual-asset-hash' in s.get('online',{}).get('status',''))
            host.write_bytes(original);ui.cmd(5902);state=ui.wait(rendered)
            events=state['visual']['events'];assert any(e.get('position',0)>0 and e.get('lineCount',0)>0 for e in events)
            (ui.folder/'visual-playing.json').write_text(json.dumps(state,ensure_ascii=False,indent=2),encoding='utf-8')
            if close=='WM_CLOSE':
                ui.cmd(5902);ui.wait(lambda s:s.get('visual') is None);ui.combo(5903,1);ui.cmd(5902);ui.wait(rendered)
            ui.close(close)
            receipt=json.loads((ui.profile/'visual-owned/visual-shutdown.json').read_text());assert receipt['renderer']['disposed'] and receipt['process']['natural'] and receipt['process']['job_active_processes']==0 and receipt['process']['exit_code']==0
        finally:ui.finish()
    assert not list(suite.folder.rglob('*.part'))
finally:suite.finish()
print(json.dumps(dict(passed=sum(r['passed'] for r in suite.results),total=len(suite.results))))
