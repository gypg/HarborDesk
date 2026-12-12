"""Read-only input audit and exact integration manifest. Writes only inside this QA directory."""
from pathlib import Path
import hashlib,json,datetime,os
qa=Path(__file__).resolve().parent
repo=qa.parent.parent
baseline=json.loads((qa/'s36-baseline.json').read_text(encoding='utf-8-sig'))
source=Path(baseline['source'])
assert source.is_absolute() and source.exists(),source
assert repo.resolve()!=source.resolve()
assert repo==Path(baseline['copy'])
def digest(p):
 b=p.read_bytes();return {'sha256':hashlib.sha256(b).hexdigest(),'length':len(b)}
def write(name,value):
 p=qa/name;t=p.with_name(p.name+'.tmp');t.write_text(json.dumps(value,ensure_ascii=False,indent=2)+'\n',encoding='utf8');os.replace(t,p)
old={v['path']:v for v in baseline['files']}
source_files={p.relative_to(source).as_posix():p for p in source.rglob('*') if p.is_file()}
assert len(source_files)==baseline['file_count']==885
input_deltas=[];outside=[];changed=[]
for rel,entry in old.items():
 current=digest(source_files[rel]);expected={k:entry[k] for k in ['sha256','length']}
 if current!=expected: input_deltas.append(rel)
 p=repo/rel
 if not p.is_file():outside.append({'deleted':rel});continue
 new=digest(p)
 if new!=expected:
  if rel.startswith('crates/clock-widget/'):
   changed.append({'path':rel,'absolute_path':str(p),'base':expected,'new':new,'change':'modified'})
  elif not rel.startswith('tools/clock40-qa/'):outside.append({'modified':rel})
for p in (repo/'crates/clock-widget').rglob('*'):
 if p.is_file():
  rel=p.relative_to(repo).as_posix()
  if rel not in old:changed.append({'path':rel,'absolute_path':str(p),'base':None,'new':digest(p),'change':'added'})
# Check untracked additions outside the two authorized directories, pruning all QA artifacts.
for parent,dirs,files in os.walk(repo):
 parent=Path(parent);rel=parent.relative_to(repo).as_posix()
 dirs[:]=[d for d in dirs if (parent/d).relative_to(repo).as_posix() not in ['tools/clock40-qa']]
 if rel.startswith('crates/clock-widget'):continue
 for name in files:
  p=parent/name;key=p.relative_to(repo).as_posix()
  if key not in old:outside.append({'added':key})
assert not input_deltas,input_deltas
assert not outside,outside
inputs=[{'path':p.relative_to(repo).as_posix(),**digest(p)} for p in sorted((repo/'crates/clock-widget').rglob('*')) if p.is_file()]
receipts=[];latest={}
for p in sorted((qa/'receipts').glob('*.result.json')):
 v=json.loads(p.read_text(encoding='utf-8-sig'));cmd=Path(v['command']);detail=json.loads(cmd.read_text(encoding='utf-8-sig'));mode=detail.get('mode',p.name.split('-')[-1].split('.')[0]);
 matches=detail.get('source_files')==inputs
 row={'mode':mode,'result':str(p),'log':v['log'],'command':str(cmd),'exit_code':v['exit_code'],'matches_final_crate':matches,'result_hash':digest(p),'log_exists':Path(v['log']).is_file(),'log_hash':digest(Path(v['log'])) if Path(v['log']).is_file() else None}
 receipts.append(row)
 if v['exit_code']==0 and matches:latest[mode]=row
for mode in ['test','native','restart']:assert mode in latest,'missing successful receipt for exact final source: '+mode
for mode,needle in [('test','test result: ok.'),('native','clock40 --self-check PASS'),('restart','clock40 --restart-readback PASS')]:assert needle in Path(latest[mode]['log']).read_text(encoding='utf8')
exe=qa/'target/x86_64-pc-windows-msvc/debug/examples/clock40.exe'
report={'source':str(source),'source_file_count':885,'source_unchanged':True,'source_files_sha256_verified':885,'workcopy':str(repo),'outside_whitelist_changes':outside,'root_cargo':{rel:{'base':{k:old[rel][k] for k in ['sha256','length']},'new':digest(repo/rel)} for rel in ['Cargo.toml','Cargo.lock']},'latest_successful_receipts':latest,'all_receipts':receipts,'binary':{'path':str(exe),**digest(exe)},'checked_utc':datetime.datetime.now(datetime.timezone.utc).isoformat()}
write('audit.json',report)
manifest={'schema_version':1,'batch':'P4 clock .40','base_source':str(source),'integration_root':str(repo),'whitelist':['crates/clock-widget/**','tools/clock40-qa/**'],'integration_file_count':len(changed),'files':sorted(changed,key=lambda v:v['path']),'tests':latest,'binary':report['binary'],'audit':str(qa/'audit.json'),'qa_support':[{'path':str(p.relative_to(repo)),**digest(p)} for p in sorted(qa.glob('*')) if p.is_file() and p.name not in ['changed-files.json','integration-list.txt','delivery.md','audit.json']],'generated_utc':datetime.datetime.now(datetime.timezone.utc).isoformat()}
write('changed-files.json',manifest)
p=qa/'integration-list.txt';t=p.with_name(p.name+'.tmp');t.write_text('\n'.join(v['path'] for v in sorted(changed,key=lambda v:v['path']))+'\n',encoding='utf8');os.replace(t,p)
print(json.dumps({'source_unchanged':True,'files_verified':885,'outside_whitelist_changes':0,'integration_files':len(changed),'manifest':str(qa/'changed-files.json'),'manifest_hash':digest(qa/'changed-files.json'),'latest_receipts':latest},ensure_ascii=False,indent=2))
