""".45 专属 Job：独占 target、LLD、两线程，首失败原样保留。"""
from __future__ import annotations
import argparse,hashlib,json,os,re,time
from pathlib import Path
from job import run

def hashes(root):
    return {p.relative_to(root).as_posix():hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(root.rglob('*')) if p.is_file() and (p.relative_to(root).parts[0]=='crates' or p.name in ('Cargo.toml','Cargo.lock'))}

def verify(context,phase,attempt):
    c=json.loads(context.read_text('utf-8-sig')); qa=Path(c['run']); root=Path(c['copy']); compiler=Path(c['compiler']); linker=compiler.parents[1]/'lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe'
    if not re.fullmatch('[A-Za-z0-9_-]+',attempt): raise ValueError('attempt 需要普通名称')
    out=qa/f'{phase}-{attempt}'
    env=os.environ.copy();env.update(CARGO_HOME=c['cargo_home'],CARGO_TARGET_DIR=c['target'],CARGO_BUILD_JOBS='2',RUST_TEST_THREADS='2',RUSTC=c['proxy'],RUSTDOC=str(compiler.with_name('rustdoc.exe')),CARGO_ENCODED_RUSTFLAGS='\x1f'.join(['-C',f'linker={linker}','-C','linker-flavor=lld-link']),CARGO_TERM_COLOR='never',VSCMD_SKIP_SENDTELEMETRY='1')
    for key in ('RUSTFLAGS','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER'):env.pop(key,None)
    before=hashes(root); exe=Path(c['target'])/'debug/organizer45.exe'
    if phase=='test': exe=Path(c['cargo']);args=['test','--locked','--offline','-j2','-p','harbor-icon-collections','--','--test-threads=2']
    elif phase=='build':exe=Path(c['cargo']);args=['build','--locked','--offline','-j2','-p','harbor-icon-collections','--bin','organizer45']
    elif phase=='native':args=None
    elif phase=='restart-write':args=['--restart-write',str(qa/'restart-process')]
    elif phase=='restart-read':args=['--restart-read',str(qa/'restart-process')]
    else:raise ValueError(phase)
    result=run(exe,out,900 if phase in ('test','build') else 90,arguments=args,cwd=root,env=env)
    result.update(phase=phase,attempt=attempt,compile_inputs_preserved=hashes(root)==before,compiler_sha256=hashlib.sha256(compiler.read_bytes()).hexdigest(),linker_sha256=hashlib.sha256(linker.read_bytes()).hexdigest(),proxy_sha256=hashlib.sha256(Path(c['proxy']).read_bytes()).hexdigest(),selected_env={k:env[k] for k in ('CARGO_HOME','CARGO_TARGET_DIR','RUSTC','CARGO_ENCODED_RUSTFLAGS','RUST_TEST_THREADS')})
    stdout=(out/'stdout.txt').read_text('utf-8',errors='replace')
    result['rust_test_summaries']=[dict(status=a,passed=int(b),failed=int(d),ignored=int(e)) for a,b,d,e in re.findall(r'test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored;',stdout)]
    if phase.startswith('restart-'):
        result['restart_check']=json.loads(stdout)
        result['passed']=result['passed'] and result['restart_check'].get('status')=='passed' and result['restart_check'].get('mode')==phase
    result['passed']=result['passed'] and result['compile_inputs_preserved']
    (out/'compile_inputs.json').write_text(json.dumps(before,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
    (out/'verification.json').write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n',encoding='utf-8');return result
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--context',type=Path,required=True);p.add_argument('--phase',choices=['test','build','native','restart-write','restart-read'],required=True);p.add_argument('--attempt',required=True);a=p.parse_args();r=verify(a.context,a.phase,a.attempt);print(json.dumps(r,ensure_ascii=False,indent=2));raise SystemExit(0 if r['passed'] else 1)
