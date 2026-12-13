"""Owned platform wire contracts, real DPAPI, and actual MF/USER32 on private Desktops."""
import ctypes as C, hashlib, io, json, os, subprocess, sys, threading, time, uuid, wave
from pathlib import Path
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from urllib.parse import urlparse,parse_qs
from native_process import Native
ROOT=Path(__file__).resolve().parents[2]
QA_ROOT=Path(os.environ.get('HARBOR_MUSIC50_QA_ROOT',ROOT/'tools/music50-qa')).resolve()
TARGET=Path(os.environ.get('CARGO_TARGET_DIR',ROOT/'target/music50')).resolve()
BIN=Path(os.environ.get('HARBOR_MUSIC50_BIN',TARGET/'debug')).resolve()
USER='music50-owned-'+uuid.uuid4().hex[:12]
SECRET='owned-session-'+uuid.uuid4().hex
REGISTERED=False
REQUESTS=[]
def wav(seconds=120):
    out=io.BytesIO()
    with wave.open(out,'wb') as w:
        w.setnchannels(1);w.setsampwidth(2);w.setframerate(8000);w.writeframes(bytes(seconds*16000))
    return out.getvalue()
WAV=wav()
HASH='0123456789abcdef0123456789abcdef'
def crc(data,bits,poly):
    n=0
    for b in data:
        n^=b<<(bits-8)
        for _ in range(8):n=((n<<1)^poly if n&(1<<(bits-1)) else n<<1)&((1<<bits)-1)
    return n
def flac():
    # Owned, uncompressed FLAC with verbatim PCM subframes. No external recordings.
    total=8000*120
    info=(4096).to_bytes(2,'big')*2+bytes(6)+((8000<<44)|(15<<36)|total).to_bytes(8,'big')+bytes(16)
    out=bytearray(b'fLaC\x80\0\0\x22'+info)
    for frame,start in enumerate(range(0,total,4096)):
        n=min(4096,total-start)
        encoded=chr(frame).encode('utf-8') # UTF-8 coded frame number per FLAC.
        head=bytearray(b'\xff\xf8\x70\x08'+encoded+(n-1).to_bytes(2,'big'));head.append(crc(head,8,7))
        data=head+b'\x02'+bytes(n*2)
        out+=data+crc(data,16,0x8005).to_bytes(2,'big')
    return bytes(out)
FLAC=flac()

class Server(ThreadingHTTPServer):
    daemon_threads=True
    def handle_error(self,*a):pass
class Handler(BaseHTTPRequestHandler):
    protocol_version='HTTP/1.1'
    def log_message(self,*a):pass
    def send(self,code,value,headers=None):
        data=value if isinstance(value,bytes) else json.dumps(value,ensure_ascii=False).encode()
        try:
            self.send_response(code);self.send_header('Content-Length',str(len(data)))
            self.send_header('Content-Type','application/json')
            for k,v in (headers or {}).items():self.send_header(k,v)
            self.end_headers();self.wfile.write(data);self.wfile.flush()
        except (BrokenPipeError,ConnectionResetError,ConnectionAbortedError):pass
    def do_POST(self):
        global REGISTERED
        body=json.loads(self.rfile.read(int(self.headers.get('Content-Length','0'))))
        if self.path=='/qa/register':
            assert body['user']==USER;REGISTERED=True;return self.send(200,dict(user=USER,secret=SECRET))
        assert REGISTERED
        p=urlparse(self.path).path
        if p!='/cgi-bin/musicu.fcg':return self.send(404,{})
        key=next(k for k in body if k!='comm');req=body[key];param=req['param'];method=req['method']
        REQUESTS.append(dict(route=p,method=method,at=time.time(),cookie_present=bool(self.headers.get('Cookie')),comm_ct=body['comm'].get('ct')))
        def reply(data,code=0):return self.send(200,dict(code=0,**{key:dict(code=code,data=data)}))
        if method=='DoSearchForQQMusicDesktop':
            query=param['query'];offset=param.get('sin',0);limit=param['num_per_page']
            if query=='fail-once' and not getattr(self.server,'qq_failed',False):self.server.qq_failed=True;return self.send(503,{})
            if query=='expired':return reply({},104009)
            if query=='rate':return reply({},2001)
            if query=='malformed':return self.send(200,b'{broken')
            if query=='timeout':time.sleep(1)
            rows=[dict(mid='owned'+str(i),title='Owned QQ '+str(i),singer=[dict(name=USER)],album=dict(name='QA'),interval=120) for i in range(offset,min(offset+limit,45))]
            return reply(dict(body=dict(item_song=rows),meta=dict(sum=45)))
        if method=='get_song_detail_yqq':
            return reply(dict(track_info=dict(mid=param['song_mid'],file=dict(media_mid='ownedMedia',size_hires=1,size_flac=1,size_320mp3=1))))
        if method=='GetSession':
            assert SECRET in self.headers.get('Cookie','');return reply(dict(session=dict(uid='ownedUid',sid='ownedSid')))
        if method=='CgiGetVkey':
            assert body['comm']['ct']==19 and body['comm']['sid']=='ownedSid'
            song=param['songmid'][0]
            if song=='denied':return reply(dict(retcode=0,midurlinfo=[],sip=[]))
            names=param['filename']
            if song=='downgrade':names=['M500ownedMedia.mp3']
            rows=[dict(result=0,songmid=song,purl=n+'?owned=1') for n in names]
            return reply(dict(retcode=0,midurlinfo=rows,sip=[f'http://127.0.0.1:{self.server.server_port}/qq-media/']))
        if method=='GetPlayLyricInfo':
            import base64
            return reply(dict(crypt=0,lyric=base64.b64encode(b'[00:00.000]Owned QQ lyrics\n[01:00.000]Second').decode()))
        return reply({},1)
    def do_GET(self):
        assert REGISTERED
        parsed=urlparse(self.path);p=parsed.path;q={k:v[0] for k,v in parse_qs(parsed.query,keep_blank_values=True).items()}
        if p.startswith('/media/') or p.startswith('/qq-media/'):
            data=FLAC if p.endswith('.flac') else WAV
            match=self.headers.get('Range')
            if match:
                a,z=map(int,match.removeprefix('bytes=').split('-'));z=min(z,len(data)-1)
                if a>=len(data):return self.send(416,b'')
                row=dict(route=p,start=a,end=z,total=len(data),at=time.time(),done=False)
                REQUESTS.append(row)
                if '/timeout.' in p and a>0:time.sleep(3.2)
                if '/slow.' in p:time.sleep(.4)
                else:time.sleep(.055)
                if '/truncate.' in p and a>0:
                    try:
                        self.send_response(206);self.send_header('Content-Length',str(z-a+1));self.send_header('Content-Range',f'bytes {a}-{z}/{len(data)}');self.send_header('ETag','"owned-v1"');self.end_headers();self.wfile.write(data[a:a+23]);self.wfile.flush();self.close_connection=True
                    except OSError:pass
                    return
                if '/changed.' in p and a>0:return self.send(200,data[a:z+1],{'ETag':'"changed"'})
                if '/no-range.' in p:return self.send(200,data)
                self.send(206,data[a:z+1],{'Content-Range':f'bytes {a}-{z}/{len(data)}','ETag':'"owned-v1"','Accept-Ranges':'bytes'})
                row['done']=True;row['done_at']=time.time();return
            return self.send(200,data)
        REQUESTS.append(dict(route=p,at=time.time()))
        if p=='/cloudsearch':
            query=q['keywords'];ids=[101,102]
            if query in ['truncate','timeout','slow','changed','no-range']:ids=[{'truncate':301,'timeout':302,'slow':303,'changed':304,'no-range':305}[query]]
            return self.send(200,dict(code=200,result=dict(songCount=len(ids),songs=[dict(id=i,name='Owned stream '+str(i),ar=[dict(name=USER)],al=dict(name='QA'),dt=120000) for i in ids])))
        if p=='/song/url/v1':
            i=int(q['id']);name={301:'truncate',302:'timeout',303:'slow',304:'changed',305:'no-range'}.get(i,str(i))
            return self.send(200,dict(code=200,data=[dict(id=i,code=200,url=f'http://127.0.0.1:{self.server.server_port}/media/{name}.wav',level=q['level'],type='wav',expi=120,size=len(WAV),freeTrialInfo=None)]))
        if p=='/lyric/new':return self.send(200,dict(code=200,yrc=dict(lyric='[0,60000](0,30000,0)Owned (30000,30000,0)stream\n[60000,60000](60000,60000,0)Second'),ytlrc=dict(lyric='[00:00.000]自有测试\n[01:00.000]第二行')))
        if p in ['/v2/search/song','/v3/search/song','/v5/url']:
            signature=q.pop('signature');salt='LnT6xpN3khm36zse0QzvmgTZ3waWdRSA'
            assert signature==hashlib.md5((salt+''.join(k+'='+q[k] for k in sorted(q))+salt).encode()).hexdigest()
            assert self.headers.get('x-router')==('trackercdn.kugou.com' if p=='/v5/url' else 'complexsearch.kugou.com')
            if p!='/v5/url':
                if p=='/v2/search/song':assert q['clientver']=='11070' and q['userid']=='0' and q['token']=='' and len(q['mid'])==32 and self.headers.get('KG-CLIENTTIMEMS')
                if q['keyword']=='fail-once' and not getattr(self.server,'kg_failed',False):self.server.kg_failed=True;return self.send(503,{})
                if q['keyword']=='expired':return self.send(200,dict(status=0,error_code=20010))
                if q['keyword']=='rate':return self.send(200,dict(status=0,error_code=429))
                offset=(int(q['page'])-1)*int(q['pagesize']);limit=int(q['pagesize'])
                return self.send(200,dict(status=1,error_code=0,data=dict(total=45,lists=[dict(FileHash=f'{i:032x}',SongName='Owned KuGou '+str(i),SingerName=USER,AlbumName='QA',Duration=120) for i in range(offset+1,min(offset+limit+1,46))])))
            expected=hashlib.md5((q['hash']+'185672dd44712f60bb1736df5a377e82'+'3116'+q['mid']+q.get('userid','0')).encode()).hexdigest();assert q['key']==expected
            if q['hash']=='d'*32:return self.send(200,dict(status=1,error_code=0,data=dict(play_url=[])))
            preview=q['hash']=='e'*32
            if q['hash']=='f'*32:return self.send(200,dict(status=1,error_code=0,data=dict(play_url=[f'http://127.0.0.1:{self.server.server_port}/media/kugou.flac'])))
            return self.send(200,dict(status=1,error_code=0,data=dict(play_url=[f'http://127.0.0.1:{self.server.server_port}/media/kugou.flac'],quality=q['quality'],expire=120,is_free_part=int(preview),fileSize=len(FLAC))))
        if p=='/lyrics/search':return self.send(200,dict(candidates=[dict(id='1',accesskey='ownedkey')]))
        if p=='/lyrics/download':
            import base64
            return self.send(200,dict(content=base64.b64encode((ROOT/'crates/music-lyrics/tests/fixtures/owned.krc').read_bytes()).decode()))
        self.send(404,{})

class Suite:
    def __init__(self,label):
        self.folder=QA_ROOT/'runs'/label;self.folder.mkdir(parents=True,exist_ok=False);self.results=[]
        self.server=Server(('127.0.0.1',0),Handler);threading.Thread(target=self.server.serve_forever,daemon=True).start()
        import urllib.request
        result=json.load(urllib.request.urlopen(urllib.request.Request(f'http://127.0.0.1:{self.server.server_port}/qa/register',data=json.dumps(dict(user=USER)).encode(),headers={'Content-Type':'application/json'})));assert result['secret']==SECRET
        self.configs={}
        for provider in ['netease-gateway','qq-native','kugou-native']:
            c=dict(version=1,provider=provider,gateway_url=f'http://127.0.0.1:{self.server.server_port}',media_hosts=['127.0.0.1'],allow_loopback_http=True,timeout_ms=2500,max_media_bytes=8*1024*1024,allow_quality_fallback=False)
            if provider!='netease-gateway':
                vault=self.folder/(provider+'-vault');c['credential_store']=str(vault)
                material=self.folder/(provider+'-owned-import.json');material.write_text(json.dumps(dict(version=1,provider=provider,subject='500050',secret=SECRET,expires_at=int(time.time())+3600,device=dict(mid='500050',dfid='owned',comm=dict(ct=19,cv=2030500,device=dict(guid='owned'))))))
                self.command('dpapi-import-'+provider,BIN/'music50-session.exe',vault,'import',material)
                encrypted=(vault/'music-session.dpapi').read_bytes();assert SECRET.encode() not in encrypted
                self.command('dpapi-real-roundtrip-'+provider,BIN/'music50-session.exe',vault,'status',provider)
            path=self.folder/(provider+'.json');path.write_text(json.dumps(c));self.configs[provider]=path
        self.settings=self.folder/'settings-v2.json';self.settings.write_text(json.dumps(dict(version=2,providers=[json.loads(p.read_text()) for p in self.configs.values()],default_provider='netease-gateway',playback='stream')))
    def save(self):
        (self.folder/'results.json').write_text(json.dumps(self.results,ensure_ascii=False,indent=2),encoding='utf-8')
        (self.folder/'http-requests.json').write_text(json.dumps(REQUESTS,ensure_ascii=False,indent=2),encoding='utf-8')
    def command(self,label,exe,*a,code=None):
        start=time.time();p=subprocess.run(list(map(str,[exe,*a])),capture_output=True,text=True,encoding='utf-8',creationflags=subprocess.CREATE_NO_WINDOW,timeout=12)
        try:v=json.loads(p.stdout)
        except Exception:v=dict(raw=p.stdout,stderr=p.stderr)
        passed=(p.returncode==0 and v.get('ok')) if code is None else (p.returncode==1 and v.get('detail',{}).get('code')==code)
        self.results.append(dict(test=label,passed=bool(passed),exit=p.returncode,response=v,elapsed=time.time()-start));self.save();assert passed,(label,v,p.stderr)
        return v.get('value')
    def probe(self,label,provider,op,*a,code=None):return self.command(label,BIN/'media47-probe.exe',self.configs[provider],op,*a,code=code)
    def contract(self):
        for provider,prefix,track in [('qq-native','qq:','owned0'),('kugou-native','kugou:',HASH)]:
            value=self.probe(provider+'-search-page2',provider,'search','Owned',20,20);assert len(value['tracks'])==20 and value['offset']==20
            value=self.probe(provider+'-last-page',provider,'search','Owned',40,20);assert len(value['tracks'])==5
            for query,code in [('fail-once','Http'),('expired','Expired'),('rate','RateLimited')]:self.probe(provider+'-'+query,provider,'search',query,code=code)
            self.probe(provider+'-retry-after-failure',provider,'search','fail-once')
            self.probe(provider+'-bad-page-alignment',provider,'search','Owned',1,20,code='Config')
            for q in ['standard','high','lossless','hires']:
                v=self.probe(provider+'-quality-'+q,provider,'resolve',prefix+track,q);assert v['requested']==q and v['actual']==q
            self.probe(provider+'-unsupported-extra-tier',provider,'resolve',prefix+track,'sky',code='Provider')
            lyrics=self.probe(provider+'-real-lyrics-parser',provider,'lyrics',prefix+track);assert lyrics['lines']
        self.probe('qq-denied-no-empty-success','qq-native','resolve','qq:denied','standard',code='Entitlement')
        self.probe('qq-unapproved-quality-fallback','qq-native','resolve','qq:downgrade','lossless',code='Entitlement')
        self.probe('kugou-denied-no-empty-success','kugou-native','resolve','kugou:'+'d'*32,'standard',code='Entitlement')
        self.probe('kugou-preview-explicit','kugou-native','resolve','kugou:'+'e'*32,'standard',code='PreviewOnly')
        self.probe('kugou-unreported-quality-explicit','kugou-native','resolve','kugou:'+'f'*32,'lossless',code='Contract')
        c=json.loads(self.configs['kugou-native'].read_text());c.pop('credential_store');anonymous=self.folder/'kugou-anonymous.json';anonymous.write_text(json.dumps(c))
        self.command('kugou-original-anonymous-v2-search',BIN/'media47-probe.exe',anonymous,'search','Owned',20,20)
    def native_stream(self,provider='netease-gateway',quality='standard',track='101',op='start'):
        label='native-MF-'+provider+'-'+track.replace(':','_')+'-'+op
        folder=self.folder/label;folder.mkdir();entry=folder/'Owned.hstream';report=folder/'decode.json'
        entry.write_text(json.dumps(dict(version=1,provider=provider,track=dict(id=track,title='Owned',artists=USER,album='QA',duration_ms=120000),quality=quality)))
        p=Native([BIN/'music50-stream-probe.exe',self.configs[provider],entry,report,op],ROOT);passed=False
        try:
            rc=p.wait(23);data=json.loads(report.read_text());first=data.get('first_playing');assert rc==0 and first,(rc,data)
            assert first['position_ms']>100 and first['range']['unique_bytes']<first['range']['length'],first
            passed=True
        finally:
            receipt=p.close();self.results.append(dict(test=label,passed=passed,receipt=receipt,first_playing=json.loads(report.read_text()).get('first_playing') if report.exists() else None));self.save()
    def ui(self,close='WM_CLOSE',failure=None,restore=False):
        label='ui-'+(failure or 'play')+'-'+close+('-restore' if restore else '')
        folder=self.folder/label;folder.mkdir();report=folder/'state.json'
        profile=self.folder/'shared-stream-profile/Music' if restore else folder/'profile/Music'
        p=Native([BIN/'harbor-music50.exe','--profile',profile,'--config',self.settings,'--hidden','--state-report',report],ROOT)
        p.enter()
        U=C.WinDLL('user32',use_last_error=True)
        U.SendMessageW.argtypes=[C.c_void_p,C.c_uint,C.c_size_t,C.c_ssize_t];U.SendMessageW.restype=C.c_ssize_t
        U.PostMessageW.argtypes=U.SendMessageW.argtypes;U.PostMessageW.restype=C.c_int
        U.GetDlgItem.argtypes=[C.c_void_p,C.c_int];U.GetDlgItem.restype=C.c_void_p
        U.IsWindow.argtypes=[C.c_void_p];U.IsWindow.restype=C.c_int
        U.IsWindowVisible.argtypes=[C.c_void_p];U.IsWindowVisible.restype=C.c_int
        def snap():
            try:return json.loads(report.read_text(encoding='utf-8'))
            except (OSError,json.JSONDecodeError):return {}
        def wait(pred,limit=15):
            end=time.time()+limit
            while time.time()<end:
                s=snap()
                if pred(s):return s
                assert p.poll() is None,('premature',p.poll(),s)
                time.sleep(.035)
            raise AssertionError((label,'timeout',snap()))
        def cmd(i):U.SendMessageW(hwnd,0x111,i,0)
        def query(q):
            v=C.create_unicode_buffer(q);U.SendMessageW(U.GetDlgItem(hwnd,5890),0x0c,0,C.addressof(v));cmd(5891)
            return wait(lambda s:s.get('online',{}).get('results',0)>0 and not s['online']['busy'])
        def select_provider(index):
            U.SendMessageW(U.GetDlgItem(hwnd,5900),0x14e,index,0);U.SendMessageW(hwnd,0x111,5900|(1<<16),0)
        passed=False;first=None
        try:
            s=wait(lambda s:'ready' in s.get('events',[]));hwnd=s['hwnd'];assert not U.IsWindowVisible(hwnd)
            if restore:
                # Seed persistent descriptors only, never signed media URLs or secrets.
                query('Owned');U.SendMessageW(U.GetDlgItem(hwnd,5892),0x186,0,0);cmd(5895)
            else:
                # Both native providers are consumed through actual combo/search controls.
                for index,provider in [(1,'qq-native'),(2,'kugou-native'),(0,'netease-gateway')]:
                    select_provider(index);s=query('Owned');assert s['online']['provider']==provider
                query(failure or 'Owned');U.SendMessageW(U.GetDlgItem(hwnd,5892),0x186,0,0);cmd(5895)
            if failure in ['truncate','timeout','changed','no-range']:
                s=wait(lambda s:'Failed' in s.get('playback',{}).get('status','') or '失败' in self.status_text(U,hwnd))
                (folder/'first-failure.json').write_text(json.dumps(s,ensure_ascii=False,indent=2),encoding='utf-8')
                query('Owned');U.SendMessageW(U.GetDlgItem(hwnd,5892),0x186,0,0);cmd(5895)
            s=wait(lambda s:s.get('playback',{}).get('status')=='Playing' and (s['playback'].get('position_ms') or 0)>130)
            first=s;stats=s['playback']['stream']['ranges'];assert stats['unique_bytes']<stats['length'],stats
            (folder/'playing-before-EOF.json').write_text(json.dumps(s,ensure_ascii=False,indent=2),encoding='utf-8')
            if failure=='cancel':
                cmd(5896);wait(lambda s:s.get('playback',{}).get('status')=='Empty')
                query('Owned');U.SendMessageW(U.GetDlgItem(hwnd,5892),0x186,0,0);cmd(5895)
                wait(lambda s:s.get('playback',{}).get('status')=='Playing')
            elif failure=='switch':
                query('Owned');U.SendMessageW(U.GetDlgItem(hwnd,5892),0x186,1,0);cmd(5894)
                wait(lambda s:s.get('playback',{}).get('queue_count',0)>=2 and not s['online']['busy'])
                active=snap()['playback']['active_id'];cmd(5808)
                wait(lambda s:s.get('playback',{}).get('status')=='Playing' and s['playback']['active_id']!=active)
            elif not failure:
                cmd(5806);wait(lambda s:s.get('playback',{}).get('status')=='Paused');cmd(5806)
                wait(lambda s:s.get('playback',{}).get('status')=='Playing')
                cmd(5813);wait(lambda s:bool(s.get('lyrics_hwnd')))
            assert U.PostMessageW(hwnd,0x10 if close=='WM_CLOSE' else 0x112,0 if close=='WM_CLOSE' else 0xf060,0)
            assert p.wait(10)==0;end=snap()
            for event in ['WM_CLOSE','WM_DESTROY','WM_NCDESTROY','DefWindowProc(WM_NCDESTROY)','message-loop-exit']:assert event in end['events'],end
            if close=='SC_CLOSE':assert 'SC_CLOSE/default' in end['events']
            assert not U.IsWindow(hwnd);passed=True
        finally:
            receipt=p.close();self.results.append(dict(test=label,passed=passed,receipt=receipt,first_playing=first,final_state=snap()));self.save()
    def status_text(self,U,hwnd):
        U.GetWindowTextW.argtypes=[C.c_void_p,C.c_wchar_p,C.c_int];U.GetWindowTextW.restype=C.c_int
        b=C.create_unicode_buffer(8192);U.GetWindowTextW(U.GetDlgItem(hwnd,5809),b,len(b));return b.value
    def finish(self):
        self.server.shutdown();self.server.server_close();self.save()
        (self.folder/'qualifications.json').write_text(json.dumps(dict(owned_http=dict(user=USER,registered=REGISTERED,tests=len(self.results),passed=sum(r['passed'] for r in self.results)),external={p:dict(search='pending',playback='pending',entitlements='pending',reason='No owned real platform session/service supplied to this batch') for p in self.configs}),ensure_ascii=False,indent=2),encoding='utf-8')
if __name__=='__main__':
    suite=Suite(sys.argv[1])
    try:
        if '--stream-only' not in sys.argv:suite.contract()
        suite.native_stream()
        if '--stream-only' not in sys.argv:
            suite.native_stream('qq-native','lossless','qq:owned0')
            suite.native_stream('kugou-native','lossless','kugou:'+HASH)
            suite.ui('WM_CLOSE');suite.ui('SC_CLOSE')
            for failure in ['truncate','timeout','changed','no-range','cancel','switch','slow']:suite.ui('SC_CLOSE',failure)
    finally:suite.finish()
    print(json.dumps(dict(passed=sum(r['passed'] for r in suite.results),total=len(suite.results),folder=str(suite.folder)),ensure_ascii=False))
