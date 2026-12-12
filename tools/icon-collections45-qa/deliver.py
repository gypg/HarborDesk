"""核对冻结输入、精确白名单、已测源码与二进制，并生成独占交付回执。"""
from __future__ import annotations
import argparse,hashlib,json
from pathlib import Path

def sha(path): return hashlib.sha256(path.read_bytes()).hexdigest()
def tree(root):return {p.relative_to(root).as_posix():sha(p) for p in sorted(root.rglob('*')) if p.is_file()}
def write_new(path,value):
    with path.open('x',encoding='utf-8') as stream:stream.write(json.dumps(value,ensure_ascii=False,indent=2)+'\n')
def deliver(context,attempt):
    c=json.loads(context.read_text('utf-8-sig'));qa=Path(c['run']);root=Path(c['copy']);baseline=json.loads((qa/'baseline39-2.json').read_text('utf-8'));before=baseline['files'];source=Path(baseline['source']);current=tree(root)
    assert tree(source)==before,'冻结 S39-2 文件发生改变'
    changed={k:current.get(k) for k in sorted(before.keys()|current.keys()) if before.get(k)!=current.get(k)}
    assert all(k.startswith(('crates/icon-collections/','tools/icon-collections45-qa/')) for k in changed),'越出白名单'
    assert not any(v is None for v in changed.values()),'出现删除文件'
    assert (root/'crates/icon-collections/src/native.rs').read_bytes()==(source/'crates/icon-collections/src/native.rs').read_bytes(),'S39-2 重入修正不一致'
    phases={phase:json.loads((qa/f'{phase}-{attempt}'/'verification.json').read_text('utf-8')) for phase in ['test','build','native','restart-write','restart-read']}
    compilation={k:v for k,v in current.items() if k.startswith('crates/') or Path(k).name in ('Cargo.toml','Cargo.lock')}
    for phase,receipt in phases.items():
        assert receipt['passed'] and receipt['natural_exit'] and receipt['job_active_after_cleanup']==0,(phase,'执行失败')
        assert receipt['foreground_preserved'] and receipt['input_desktop_preserved'],(phase,'桌面身份变化')
        tested=json.loads((qa/f'{phase}-{attempt}'/'compile_inputs.json').read_text('utf-8'))
        assert tested==compilation,(phase,'已测源码与最终源码不一致')
    exe=Path(c['target'])/'debug/organizer45.exe';binary=sha(exe)
    for phase in ['native','restart-write','restart-read']:assert phases[phase]['exe_sha256']==binary,(phase,'二进制版本不一致')
    native=phases['native']['checks'];assert native['native']['count']==54 and native['desktop']['count']==22 and native['migration']['count']==3 and native['regression39_count']==50
    rust=sum(row['passed'] for row in phases['test']['rust_test_summaries']);assert rust==43
    payload={'files':current,'changed':changed,'baseline_source':str(source),'baseline_tree_declared':baseline['source_tree_declared'],'sha256_convention':'UTF-8: sorted(path + NUL + sha256 + LF)'}
    source_hash=hashlib.sha256(''.join(f'{k}\0{v}\n' for k,v in sorted(current.items())).encode('utf-8')).hexdigest();payload['source_tree_sha256']=source_hash
    write_new(qa/'source_hashes.json',payload)
    result={'status':'runtime_verified','copy':str(root),'source':str(source),'source_tree_declared':baseline['source_tree_declared'],'source_hashes':str(qa/'source_hashes.json'),'source_tree_sha256':source_hash,'binary':str(exe),'binary_sha256':binary,'modified_paths':list(changed),'baseline_files':len(before),'final_files':len(current),'baseline_preserved':True,'white_list_preserved':True,'native39_repair_matches':True,'rust_tests_passed':rust,'rust_failed':0,'regression39_cases':50,'desktop_cases':22,'migration_cases':3,'native45_cases':54,'runtime_cases_total':129,'restart_processes':[phases[x]['pid'] for x in ['restart-write','restart-read']],'restart_verified':True,'natural_exit':True,'job_active_after_cleanup':0,'foreground_preserved':True,'input_desktop_preserved':True,'third_party_fixture_bytes_preserved':native['desktop']['third_party_bytes_preserved'],'system_desktop':native['system_desktop'],'material_backend':native['native']['material_backend'],'parity_open':['Lume 独立光学材质引擎的像素外观对齐','真实 User/Public 桌面写入验收（本轮仅受控来源写入）'],'receipts':{k:str(qa/f'{k}-{attempt}'/'verification.json') for k in phases},'failures_preserved':[str(qa/x) for x in ['test-first','test-second','native-first']]}
    write_new(qa/'delivery.json',result);return result
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--context',type=Path,required=True);p.add_argument('--attempt',required=True);a=p.parse_args();print(json.dumps(deliver(a.context,a.attempt),ensure_ascii=False,indent=2))
