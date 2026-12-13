"""Fresh logs per attempt; all commands run hidden on a private Desktop/Job."""
import subprocess,os,sys,json,time
from pathlib import Path
from native_process import Native
root=Path(__file__).resolve().parents[2]
qa_root=Path(os.environ.get('HARBOR_MUSIC50_QA_ROOT',root/'tools/music50-qa')).resolve()
target=Path(os.environ.get('HARBOR_MUSIC50_TARGET_DIR',qa_root/'target/music50')).resolve()
if len(sys.argv)>1 and sys.argv[1]=='--child':
    log=Path(sys.argv[2]);args=sys.argv[3:]
    with log.open('w',encoding='utf-8') as out:
        out.write('COMMAND '+repr(args)+'\n');out.flush()
        p=subprocess.run(args,cwd=root,stdout=out,stderr=subprocess.STDOUT,creationflags=subprocess.CREATE_NO_WINDOW)
    raise SystemExit(p.returncode)
label=sys.argv[1];args=sys.argv[2:]
env=os.environ.copy();env.update(CARGO_TARGET_DIR=str(target),CARGO_BUILD_JOBS='2',RUST_TEST_THREADS='2',HARBOR_MUSIC50_QA_ROOT=str(qa_root),HARBOR_MUSIC50_BIN=str(target/'debug'),HARBOR_MEDIA47_TEST_ROOT=str(qa_root/'unit-data'),PYTHONUTF8='1',PYTHONDONTWRITEBYTECODE='1',RUSTFLAGS='-C linker=rust-lld -C linker-flavor=lld-link')
sysroot=subprocess.check_output(['rustc','--print','sysroot'],text=True,creationflags=subprocess.CREATE_NO_WINDOW).strip()
env['PATH']=str(Path(sysroot)/'lib/rustlib/x86_64-pc-windows-msvc/bin')+os.pathsep+env['PATH']
folder=qa_root/'logs';folder.mkdir(parents=True,exist_ok=True)
log=folder/(label+'.log');result=folder/(label+'.json')
if log.exists() or result.exists():raise SystemExit('Attempt already exists: '+label)
start=time.time()
p=Native([sys.executable,'-B',str(Path(__file__).resolve()),'--child',str(log),*args],root,env=env,prefix='HarborAlmanacQA-')
try:code=p.wait(1800)
finally:receipt=p.close()
result.write_text(json.dumps(dict(command=args,exit_code=code,elapsed_seconds=round(time.time()-start,3),log=str(log),isolation=receipt),indent=2),encoding='utf-8')
print(result.read_text())
raise SystemExit(code if code else (0 if receipt['natural'] else 1))
