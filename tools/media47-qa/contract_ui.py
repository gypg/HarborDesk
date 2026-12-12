"""Owned loopback contracts and real external USER32/MF lifecycle tests.
No external services or existing user tokens are read by this harness.
Each invocation creates a new attempt directory; failures remain on disk.
"""
import concurrent.futures, ctypes as C, hashlib, io, json, os, subprocess, sys, threading, time, uuid, wave
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs

ROOT=Path(__file__).resolve().parents[2]
USER='media47-owned-qa'
COOKIE='media47_owned_session='+uuid.uuid4().hex
REGISTERED=False
REQUESTS=[]
LOCK=threading.Lock()
def wav_bytes(seconds=20):
    out=io.BytesIO()
    with wave.open(out,'wb') as w:
        w.setnchannels(1);w.setsampwidth(2);w.setframerate(8000);w.writeframes(bytes(16000*seconds))
    return out.getvalue()
WAV=wav_bytes()
def song(id):
    return dict(id=id,name='Media47 Owned '+str(id),ar=[dict(name=USER)],al=dict(name='Registered QA'),dt=20000)
class Server(ThreadingHTTPServer):
    daemon_threads=True
    def handle_error(self,*args):pass
class Handler(BaseHTTPRequestHandler):
    protocol_version='HTTP/1.1'
    def log_message(self,*args):pass
    def send(self,status,body,kind='application/json',extra=None):
        if not isinstance(body,bytes):body=json.dumps(body,ensure_ascii=False).encode()
        try:
            self.send_response(status);self.send_header('Content-Type',kind);self.send_header('Content-Length',str(len(body)))
            for k,v in (extra or {}).items():self.send_header(k,v)
            self.end_headers();self.wfile.write(body);self.wfile.flush()
        except (BrokenPipeError,ConnectionResetError,ConnectionAbortedError):pass
    def do_POST(self):
        global REGISTERED
        if self.path!='/qa/register':return self.send(404,{})
        value=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        if value.get('user')!=USER:return self.send(400,{})
        REGISTERED=True;self.send(201,dict(user=USER,cookie=COOKIE))
    def do_GET(self):
        parsed=urlparse(self.path);q=parse_qs(parsed.query);route=parsed.path
        cookie=q.get('cookie',[''])[0];authed=REGISTERED and cookie==COOKIE
        with LOCK:REQUESTS.append(dict(route=route,authenticated=authed,quality=q.get('level',[None])[0],query=q.get('keywords',[None])[0],time=time.time()))
        if route.startswith('/media/'):
            if 'expired' in route:return self.send(403,b'expired','text/plain')
            if 'slow' in route:time.sleep(1.2)
            return self.send(200,b'<html>not audio</html>' if 'bad' in route else WAV,'audio/wav')
        if not authed:return self.send(401,dict(code=301))
        if route=='/cloudsearch':
            query=q.get('keywords',[''])[0]
            if query=='timeout':time.sleep(.8)
            if query=='slow':time.sleep(.8)
            if query=='http401':return self.send(401,dict(code=301))
            if query=='rate':return self.send(429,dict(code=429))
            if query=='service-rate':return self.send(200,dict(code=429))
            if query=='gateway-fail':return self.send(502,dict(code=502))
            if query=='malformed':return self.send(200,b'{broken')
            if query=='shape':return self.send(200,dict(code=200,result=dict(songs=[])))
            if query=='large':return self.send(200,b'x'*(1024*1024+1))
            if query=='redirect':return self.send(302,b'',extra={'Location':f'http://127.0.0.1:{self.server.server_port}/qa/leak'})
            if query=='empty':return self.send(200,dict(code=200,result=dict(songCount=0)))
            if query in ('paged','badpage'):
                offset=int(q.get('offset',['0'])[0]);limit=int(q.get('limit',['20'])[0])
                if query=='badpage' and offset:return self.send(502,dict(code=502))
                return self.send(200,dict(code=200,result=dict(songCount=45,songs=[song(i) for i in range(101+offset,min(146,101+offset+limit))])))
            ids=[301] if query=='slowmedia' else [101,102]
            if query=='duplicate':ids=[101,101]
            offset=int(q.get('offset',['0'])[0]);songs=[song(i) for i in ids] if offset==0 else []
            return self.send(200,dict(code=200,result=dict(songCount=len(ids),songs=songs)))
        if route=='/song/url/v1':
            id=int(q['id'][0]);level=q.get('level',[''])[0]
            data=dict(id=id,code=200,url=f'http://127.0.0.1:{self.server.server_port}/media/{id}.wav',level=level,type='wav',expi=120,size=len(WAV),freeTrialInfo=None)
            if id==201:data['code']=403
            if id==202:data['freeTrialInfo']=dict(start=0,end=30)
            if id==203:data['url']=None
            if id==204:data['expi']=0
            if id==205:data['url']='https://unconfigured.invalid/song.wav'
            if id==206:data['url']='http://127.0.0.2/song.wav'
            if id==207:data['size']=99999999
            if id==208:data['url']=f'http://127.0.0.1:{self.server.server_port}/media/expired.wav'
            if id==209:data['url']=f'http://127.0.0.1:{self.server.server_port}/media/bad.wav';data['size']=None
            if id==210:data['id']=999
            if id==211:data['level']='future-quality'
            if id==212:data['size']=len(WAV)+1
            if id==301:data['url']=f'http://127.0.0.1:{self.server.server_port}/media/slow.wav'
            if id==220:data['level']='standard'
            return self.send(200,dict(code=200,data=[data]))
        if route=='/lyric/new':
            id=int(q['id'][0])
            if id==213:return self.send(200,dict(code=200,yrc=dict(lyric='[0,100](999,1,0)bad')))
            if id==214:return self.send(200,dict(code=200,pureMusic=True))
            return self.send(200,dict(code=200,yrc=dict(lyric='[0,10000](0,5000,0)Owned (5000,5000,0)QA\n[10000,10000](10000,10000,0)Second line'),ytlrc=dict(lyric='[00:00.000]自有测试\n[00:10.000]第二行')))
        self.send(404,dict(code=404))

class Suite:
    def __init__(self,attempt):
        self.folder=Path(os.environ['HARBOR_BATCH_STAGE_DIRECTORY']).resolve(strict=True)/'media47'
        self.folder.mkdir(parents=True,exist_ok=False)
        self.records=[];self.probe=Path(os.environ['CARGO_TARGET_DIR']).resolve(strict=True)/'debug/media47-probe.exe';self.panel=Path(os.environ['HARBOR_MEDIA47_PRODUCT_EXE']).resolve(strict=True)
        self.server=Server(('127.0.0.1',0),Handler);self.thread=threading.Thread(target=self.server.serve_forever,daemon=True);self.thread.start()
        import urllib.request
        data=json.dumps(dict(user=USER)).encode()
        registered=json.load(urllib.request.urlopen(urllib.request.Request(f'http://127.0.0.1:{self.server.server_port}/qa/register',data=data,headers={'Content-Type':'application/json'})))
        assert registered['user']==USER
        self.env=os.environ.copy();self.env['HARBOR_MEDIA47_QA_COOKIE']=registered['cookie']
        self.config=self.folder/'provider.json'
        self.config.write_text(json.dumps(dict(version=1,provider='netease-gateway',gateway_url=f'http://127.0.0.1:{self.server.server_port}',media_hosts=['127.0.0.1'],allow_loopback_http=True,cookie_env='HARBOR_MEDIA47_QA_COOKIE',timeout_ms=3000,max_media_bytes=1024*1024),indent=2),encoding='utf-8')
    def run(self,label,*args,code=None,config=None):
        start=time.time()
        p=subprocess.run([str(self.probe),str(config or self.config),*map(str,args)],env=self.env,capture_output=True,text=True,encoding='utf-8',creationflags=subprocess.CREATE_NO_WINDOW,timeout=12)
        raw=p.stdout;value=json.loads(raw)
        good=p.returncode==0 and value['ok'] if code is None else p.returncode==1 and value.get('detail',{}).get('code')==code
        self.records.append(dict(test=label,passed=good,exit=p.returncode,elapsed=round(time.time()-start,3),response=value))
        self.save();assert good,(label,value,p.stderr)
        return value.get('value')
    def save(self):
        (self.folder/'results.json').write_text(json.dumps(self.records,ensure_ascii=False,indent=2),encoding='utf-8')
    def contract(self):
        found=self.run('real-http-search','search','Owned & 测试');assert len(found['tracks'])==2
        self.run('empty-results','search','empty')
        page=self.run('pagination-second-page','search','paged',20,20);assert len(page['tracks'])==20 and page['tracks'][0]['id']=='121' and page['total']==45
        page=self.run('pagination-last-page','search','paged',40,20);assert len(page['tracks'])==5
        self.run('search-offset-bound','search','paged',10001,20,code='Config')
        for query,code in [('http401','Unauthorized'),('rate','RateLimited'),('service-rate','RateLimited'),('gateway-fail','Http'),('malformed','Contract'),('shape','Contract'),('duplicate','Contract'),('large','TooLarge'),('redirect','Http')]:self.run('search-'+query,'search',query,code=code)
        short=self.folder/'short-timeout.json';c=json.loads(self.config.read_text());c['timeout_ms']=200;short.write_text(json.dumps(c));self.run('network-timeout','search','timeout',config=short,code='Timeout')
        for quality in ['standard','exhigh','lossless','hires','jyeffect','sky','jymaster']:
            value=self.run('quality-'+quality,'resolve',101,quality);assert value['actual']==('high' if quality=='exhigh' else quality)
        value=self.run('visible-quality-downgrade','resolve',220,'jymaster');assert value['actual']=='standard'
        for id,code in [(201,'Entitlement'),(202,'PreviewOnly'),(203,'Unavailable'),(204,'Expired'),(205,'Contract'),(206,'Contract'),(210,'Contract'),(211,'Contract')]:self.run('resolve-'+str(id),'resolve',id,'standard',code=code)
        cache=self.folder/'probe-cache'
        for id,code in [(207,'TooLarge'),(208,'Expired'),(209,'Contract'),(212,'Contract')]:self.run('download-'+str(id),'prepare',id,'standard',cache,code=code)
        good=self.run('download-lyrics-and-digest','prepare',101,'standard',cache)
        media=Path(good['media_path']);assert media.read_bytes()==WAV and hashlib.sha256(WAV).hexdigest()==good['sha256']
        doc=json.loads(Path(good['lyrics_path']).read_text(encoding='utf-8'));assert doc['format']=='yrc' and doc['lines'][0]['translation']=='自有测试'
        self.run('repeat-cache-insertion','prepare',101,'standard',cache)
        # Existing corrupt media and future lyric metadata are retained verbatim.
        media.write_bytes(b'corrupted-owned-media')
        recovered=self.run('corrupt-media-fresh-cache-fallback','prepare',101,'standard',cache)
        assert recovered['media_path']!=str(media) and media.read_bytes()==b'corrupted-owned-media' and Path(recovered['media_path']).read_bytes()==WAV
        # Restore the media only in this QA fixture so future-metadata isolation is exercised independently.
        media.write_bytes(WAV);future_lyrics=b'{"version":999,"future":true}'
        Path(good['lyrics_path']).write_bytes(future_lyrics)
        recovered=self.run('future-lyric-cache-fresh-bundle','prepare',101,'standard',cache)
        assert recovered['media_path']!=str(media) and Path(good['lyrics_path']).read_bytes()==future_lyrics
        assert not list(cache.glob('*.tmp-*'))
        warning=self.run('playable-media-explicit-lyric-error','prepare',213,'standard',cache);assert 'Lyrics' in warning['lyric_warning']
        self.run('instrumental-lyrics','lyrics',214)
        before=len(REQUESTS);self.run('cancel-before-network','cancel',code='Cancelled');assert len(REQUESTS)==before
        future=self.folder/'future-config.json';c['version']=2;future.write_text(json.dumps(c));original=future.read_bytes();self.run('future-config-readonly','search','Owned',config=future,code='Version');assert future.read_bytes()==original
        # Separate processes use the real immutable cache concurrently.
        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
            fs=[pool.submit(self.run,'concurrent-cache-'+str(i),'prepare',102,'standard',cache) for i in range(2)]
            [f.result() for f in fs]
        assert not any(r['route']=='/qa/leak' for r in REQUESTS)
    def ui(self,close_message,inflight=False,restore=False):
        user32=C.WinDLL('user32',use_last_error=True)
        user32.GetDlgItem.argtypes=[C.c_void_p,C.c_int];user32.GetDlgItem.restype=C.c_void_p
        user32.SendMessageW.argtypes=[C.c_void_p,C.c_uint,C.c_size_t,C.c_ssize_t];user32.SendMessageW.restype=C.c_ssize_t
        user32.PostMessageW.argtypes=[C.c_void_p,C.c_uint,C.c_size_t,C.c_ssize_t];user32.PostMessageW.restype=C.c_int
        user32.IsWindowVisible.argtypes=[C.c_void_p];user32.IsWindowVisible.restype=C.c_int
        user32.IsWindow.argtypes=[C.c_void_p];user32.IsWindow.restype=C.c_int
        user32.CreateDesktopW.argtypes=[C.c_wchar_p,C.c_wchar_p,C.c_void_p,C.c_uint,C.c_uint,C.c_void_p];user32.CreateDesktopW.restype=C.c_void_p
        user32.CloseDesktop.argtypes=[C.c_void_p];user32.CloseDesktop.restype=C.c_int
        label=('inflight-' if inflight else 'restore-' if restore else 'play-')+close_message
        folder=self.folder/label;folder.mkdir()
        report=folder/'state.json';profile=(self.folder/'ui-shared-profile'/'Music') if not inflight else folder/'profile'/'Music'
        desktop_name='HarborMedia47QA-'+uuid.uuid4().hex
        desktop=user32.CreateDesktopW(desktop_name,None,None,0,0x01ff,None);assert desktop,C.get_last_error()
        startup=subprocess.STARTUPINFO();startup.lpDesktop=desktop_name;startup.dwFlags|=subprocess.STARTF_USESHOWWINDOW;startup.wShowWindow=0
        p=subprocess.Popen([str(self.panel),'--music-online','--profile',str(profile),'--config',str(self.config),'--hidden','--state-report',str(report)],env=self.env,startupinfo=startup,creationflags=subprocess.CREATE_NO_WINDOW,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def snapshot():
            try:return json.loads(report.read_text(encoding='utf-8'))
            except (FileNotFoundError,json.JSONDecodeError,PermissionError):return {}
        def wait(predicate,limit=12):
            end=time.time()+limit;last={}
            while time.time()<end:
                last=snapshot()
                if predicate(last):return last
                if p.poll() is not None:raise AssertionError((label,'premature exit',p.returncode,last))
                time.sleep(.04)
            raise AssertionError((label,'timeout',last))
        def command(id):user32.SendMessageW(hwnd,0x0111,id,0)
        def query(value):
            buffer=C.create_unicode_buffer(value);user32.SendMessageW(user32.GetDlgItem(hwnd,5890),0x000c,0,C.addressof(buffer));command(5891)
        state={};passed=False
        try:
            state=wait(lambda s:'ready' in s.get('events',[]));hwnd=state['hwnd'];assert not user32.IsWindowVisible(hwnd)
            if restore:
                assert state['playback']['queue_count']>=2
                # Native queue playback from persisted online cache, without a request.
                command(5805);state=wait(lambda s:s.get('playback',{}).get('status')=='Playing' and (s['playback'].get('position_ms') or 0)>150)
            else:
                if not inflight:
                    query('badpage');wait(lambda s:s.get('online',{}).get('results')==20 and not s['online']['busy'])
                    command(5898);failed=wait(lambda s:'online-Http' in s.get('online',{}).get('status','') and not s['online']['busy']);assert failed['online']['offset']==0 and failed['online']['results']==20
                    query('paged');wait(lambda s:s.get('online',{}).get('results')==20 and not s['online']['busy'])
                    command(5898);wait(lambda s:s.get('online',{}).get('offset')==20 and not s['online']['busy'])
                    command(5899);wait(lambda s:s.get('online',{}).get('offset')==0 and not s['online']['busy'])
                query('slowmedia' if inflight else 'Owned')
                state=wait(lambda s:s.get('online',{}).get('results')==(1 if inflight else 2) and not s['online']['busy'])
                user32.SendMessageW(user32.GetDlgItem(hwnd,5892),0x0186,0,0);command(5895)
                if inflight:
                    state=wait(lambda s:s.get('online',{}).get('busy'))
                else:
                    state=wait(lambda s:s.get('playback',{}).get('status')=='Playing' and (s['playback'].get('position_ms') or 0)>150)
                    (folder/'playing.json').write_text(json.dumps(state,ensure_ascii=False,indent=2),encoding='utf-8')
                    command(5806);paused=wait(lambda s:s.get('playback',{}).get('status')=='Paused');assert paused['playback']['position_ms']>=100
                    command(5806);wait(lambda s:s.get('playback',{}).get('status')=='Playing')
                    # Enqueue second result then native next uses the actual queue.
                    user32.SendMessageW(user32.GetDlgItem(hwnd,5892),0x0186,1,0);command(5894)
                    wait(lambda s:s.get('playback',{}).get('queue_count',0)>=2 and not s['online']['busy'])
                    first=snapshot()['playback']['active_id'];command(5808)
                    state=wait(lambda s:s.get('playback',{}).get('status')=='Playing' and s['playback']['active_id']!=first)
                    # Lyrics surface stays on this never-input desktop.
                    command(5813)
                    lyrics=wait(lambda s: bool(s.get('lyrics_hwnd')));lyric_hwnd=lyrics['lyrics_hwnd']
                    user32.GetWindowTextW.argtypes=[C.c_void_p,C.c_wchar_p,C.c_int];user32.GetWindowTextW.restype=C.c_int
                    texts=[]
                    for cid in [6601,6602,6603]:
                        buffer=C.create_unicode_buffer(8192);user32.GetWindowTextW(user32.GetDlgItem(lyric_hwnd,cid),buffer,len(buffer));texts.append(buffer.value)
                    assert 'Owned QA' in texts[0] and '♪' in texts[1] and '自有测试' in texts[1],texts
                    (folder/'lyrics-controls.json').write_text(json.dumps(dict(current=texts[0],next=texts[1],status=texts[2]),ensure_ascii=False,indent=2),encoding='utf-8')
                    # Cancellation invalidates late worker results before queue insertion.
                    count=state['playback']['queue_count'];query('slow');command(5896)
                    for _ in range(20):command(5891);command(5896)
                    wait(lambda s:not s.get('online',{}).get('busy',True));time.sleep(.15)
                    assert snapshot()['playback']['queue_count']==count
            if close_message=='WM_CLOSE':assert user32.PostMessageW(hwnd,0x0010,0,0)
            else:assert user32.PostMessageW(hwnd,0x0112,0xf060,0)
            rc=p.wait(timeout=10);state=snapshot()
            assert rc==0 and not user32.IsWindow(hwnd),(rc,state)
            events=state.get('events',[])
            for expected in ['WM_CLOSE','WM_DESTROY','WM_NCDESTROY','DefWindowProc(WM_NCDESTROY)','message-loop-exit']:assert expected in events,(expected,state)
            if close_message=='SC_CLOSE':assert 'SC_CLOSE/default' in events
            assert not state['visible'];passed=True
        finally:
            if p.poll() is None:
                # Failure cleanup is recorded as forced, never counted as natural exit.
                p.kill();p.wait(timeout=5)
            closed=bool(user32.CloseDesktop(desktop))
            self.records.append(dict(test=label,passed=passed,exit=p.returncode,natural=passed,desktop=desktop_name,desktop_closed=closed,final_state=snapshot()));self.save()
    def finish(self):
        self.server.shutdown();self.server.server_close()
        (self.folder/'http-requests.json').write_text(json.dumps(REQUESTS,ensure_ascii=False,indent=2),encoding='utf-8')
        (self.folder/'qualifications.json').write_text(json.dumps(dict(owned_loopback=dict(user=USER,registered=REGISTERED,tests=len(self.records),passed=sum(r['passed'] for r in self.records)),external_netease=dict(search='pending',playback='pending',quality_entitlements='pending',reason='No real external gateway/platform account configured for this batch'),qq_playback='unsupported',kugou_playback='unsupported'),ensure_ascii=False,indent=2),encoding='utf-8')
        self.save()
if __name__=='__main__':
    suite=Suite(sys.argv[1])
    try:
        suite.contract()
        if '--contracts-only' not in sys.argv:
            suite.ui('WM_CLOSE');suite.ui('SC_CLOSE');suite.ui('WM_CLOSE',inflight=True);suite.ui('SC_CLOSE',inflight=True);suite.ui('SC_CLOSE',restore=True)
    finally:suite.finish()
    print(json.dumps(dict(folder=str(suite.folder),passed=sum(r['passed'] for r in suite.records),total=len(suite.records)),ensure_ascii=False))
