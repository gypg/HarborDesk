import sys,os,subprocess,json,time,datetime,hashlib
from pathlib import Path
qa=Path(__file__).resolve().parent
repo=qa.parent.parent
mode=sys.argv[1]
stamp=datetime.datetime.now(datetime.timezone.utc).strftime('%Y%m%d-%H%M%S-%f')
base=qa/'receipts'/f'{stamp}-{mode}'
format_files=[str(p.relative_to(repo)) for p in sorted((repo/'crates/clock-widget').rglob('*.rs')) if p.relative_to(repo/'crates/clock-widget').as_posix() not in ['src/config.rs','src/format.rs','src/rules.rs','tests/timer_rules.rs']]
common=['--offline','--locked','-j2','-p','harbor-clock-widget']
commands={
 'instances':[['cargo','test',*common,'--lib','sixteen_hidden_native','--','--test-threads=2','--nocapture']],
 'test':[['cargo','test',*common,'--all-targets','--','--test-threads=2']],
 'native':[['cargo','run',*common,'--example','clock40','--','--self-check']],
 'format':[['rustfmt','--edition','2021','--config','skip_children=true',*format_files]],
 'restart':[[str(qa/'target/x86_64-pc-windows-msvc/debug/examples/clock40.exe'),'--restart-seed',str(qa/'profile'/('restart-'+stamp))],[str(qa/'target/x86_64-pc-windows-msvc/debug/examples/clock40.exe'),'--restart-readback',str(qa/'profile'/('restart-'+stamp))]],
}[mode]
record={'mode':mode,'cwd':str(repo),'commands':commands,'environment':{k:os.environ.get(k) for k in ['CARGO_TARGET_DIR','CARGO_BUILD_TARGET','CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER','RUSTFLAGS','LOCALAPPDATA','TEMP','TMP']},'started_utc':datetime.datetime.now(datetime.timezone.utc).isoformat()}
record['source_files']=[{'path':p.relative_to(repo).as_posix(),'sha256':hashlib.sha256(p.read_bytes()).hexdigest(),'length':p.stat().st_size} for p in sorted((repo/'crates/clock-widget').rglob('*')) if p.is_file()]
base.with_suffix('.command.json').write_text(json.dumps(record,ensure_ascii=False,indent=2),encoding='utf8')
started=time.monotonic();result=[]
with base.with_suffix('.log').open('wb') as log:
 for cmd in commands:
  log.write(('ARGV '+json.dumps(cmd,ensure_ascii=False)+'\n').encode('utf8'));log.flush()
  p=subprocess.Popen(cmd,cwd=repo,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
  print('PID',p.pid,'ARGV',json.dumps(cmd,ensure_ascii=False),flush=True)
  for line in p.stdout:
   log.write(line);log.flush();sys.stdout.buffer.write(line);sys.stdout.buffer.flush()
  code=p.wait();result.append({'pid':p.pid,'argv':cmd,'exit_code':code})
  if code: break
receipt={'exit_code':code,'commands':result,'elapsed_seconds':time.monotonic()-started,'log':str(base.with_suffix('.log')),'command':str(base.with_suffix('.command.json')),'finished_utc':datetime.datetime.now(datetime.timezone.utc).isoformat()}
base.with_suffix('.result.json').write_text(json.dumps(receipt,ensure_ascii=False,indent=2),encoding='utf8')
print(json.dumps(receipt,ensure_ascii=False),flush=True)
sys.exit(code)
