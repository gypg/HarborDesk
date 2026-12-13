"""Real controlled range HTTP, immutable cache recovery, provider prefetch."""
import concurrent.futures,hashlib,json,sys
from pathlib import Path
from music50_qa import Suite,BIN,USER,HASH,REQUESTS
suite=Suite(sys.argv[1])
def entry(name,provider='netease-gateway',track='101',quality='standard'):
    folder=suite.folder/name;folder.mkdir();p=folder/'Owned.hstream'
    p.write_text(json.dumps(dict(version=1,provider=provider,track=dict(id=track,title='Owned',artists=USER,album='QA',duration_ms=120000),quality=quality)));return p
def run(name,p,op,provider='netease-gateway',code=None):
    return suite.command(name,BIN/'music50-cache-probe.exe',suite.configs[provider],p,op,code=code)
def check(name,fn):
    fn();suite.results.append(dict(test=name,passed=True));suite.save()
try:
    for provider,track in [('qq-native','qq:owned0'),('kugou-native','kugou:'+HASH)]:
        folder=suite.folder/(provider+'-prefetch');folder.mkdir()
        c=suite.probe(provider+'-prefetch-real-file',provider,'prepare',track,'lossless',folder)
        media=Path(c['media_path']);assert media.is_file() and ':' not in media.name and media.read_bytes().startswith(b'fLaC')
        run(provider+'-prefetch-hash-and-account',media,'verify',provider)
        old=media.read_bytes();media.write_bytes(b'bad'+old[3:]);run(provider+'-prefetch-damage-error',media,'verify',provider,code='Contract');media.write_bytes(old)
        c2=suite.probe(provider+'-prefetch-repeat',provider,'prepare',track,'lossless',folder);assert c2['media_path']==str(media)
        # Explicit logout must invalidate entitlement-bearing cache, even offline.
        suite.command(provider+'-logout',BIN/'music50-session.exe',suite.folder/(provider+'-vault'),'clear')
        run(provider+'-prefetch-logout-block',media,'verify',provider,code='Unauthorized')
        suite.command(provider+'-reimport',BIN/'music50-session.exe',suite.folder/(provider+'-vault'),'import',suite.folder/(provider+'-owned-import.json'))
        run(provider+'-prefetch-old-epoch-block',media,'verify',provider,code='Unauthorized')
    p=entry('complete');v=run('stream-complete-two-reader-threads',p,'fill');assert v['ranges']['completed_path'] and not v['ranges']['cache_warning'] and v['restored']
    before=len(REQUESTS);r=run('stream-offline-restore-no-http',p,'restore');assert r['path'] and len(REQUESTS)==before
    media=Path(r['path']);original=media.read_bytes();media.write_bytes(b'bad'+original[3:]);run('stream-damage-hash-error',p,'restore',code='Contract');media.write_bytes(original)
    meta=p.with_suffix('.stream-cache-v1.json');pre=meta.read_bytes();meta.write_text('{"version":99,"owned":"future"}');future=meta.read_bytes()
    run('stream-future-index-error',p,'restore',code='Version');v=run('stream-future-index-still-decodes',p,'fill');assert v['ranges']['cache_warning']['code']=='Version' and meta.read_bytes()==future
    meta.write_bytes(b'{owned broken');broken=meta.read_bytes();run('stream-broken-index-error',p,'restore',code='Contract')
    run('stream-broken-index-preserving-recovery',p,'fill');assert any(b.read_bytes()==broken for b in meta.parent.glob('*.prior-*.json'))
    before=len(REQUESTS);assert run('stream-recovered-offline-index',p,'restore')['path'] and before==len(REQUESTS)
    p=entry('concurrent')
    # Independent processes share the exact account-core named mutex for the index.
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        futures=[pool.submit(run,'stream-concurrent-'+str(i),p,'fill') for i in range(2)]
        values=[f.result() for f in futures]
    assert all(v['ranges']['completed_path'] and not v['ranges']['cache_warning'] for v in values)
    assert run('stream-concurrent-index-reopens',p,'restore')['path']
    p=entry('account-stream','qq-native','qq:owned0','lossless');run('stream-account-complete',p,'fill','qq-native')
    assert run('stream-account-restores',p,'restore','qq-native')['path']
    suite.command('stream-account-clear',BIN/'music50-session.exe',suite.folder/'qq-native-vault','clear')
    run('stream-account-clear-blocks-cache',p,'restore','qq-native',code='Unauthorized')
    suite.command('stream-account-device-replace',BIN/'music50-session.exe',suite.folder/'qq-native-vault','import',suite.folder/'qq-native-owned-import.json')
    assert run('stream-account-new-epoch-misses-old-cache',p,'restore','qq-native')['path'] is None
    v=run('stream-inflight-logout-aborts-reads',p,'logout','qq-native');assert v['blocked']['code']=='Unauthorized'
    suite.command('stream-reimport-after-inflight-logout',BIN/'music50-session.exe',suite.folder/'qq-native-vault','import',suite.folder/'qq-native-owned-import.json')
    v=run('stream-inflight-device-epoch-aborts-reads',p,'replace-device','qq-native');assert v['blocked']['code']=='Unauthorized'
    assert not list(suite.folder.rglob('*.part'))
    print(json.dumps(dict(passed=len(suite.results),folder=str(suite.folder))))
finally:suite.finish()
