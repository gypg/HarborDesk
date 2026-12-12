"""Prepare exact widget-style42 payload over verified cumulative preview41."""
import argparse
import copy
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import shutil
import tomllib

HERE=Path(__file__).resolve().parent
SPEC=importlib.util.spec_from_file_location('style42_cumulative_batch',HERE.parent/'cumulative-batch/build.py')
B=importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(B)

NATIVE=r'''"""Run actual product material/lifecycle checks with all evidence outside source."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

PASS='PASS widget-style42: calendar/countdown material matrices, 16 queued closes and 36 GDI readbacks'
EXPECTED=[
    'calendar42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed',
    'countdown42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed',
    'PASS widget-style42 native matrices and lifecycle',
]
HEADER=b'P6\n192 128\n255\n'

def require(condition,message):
    if not condition:
        raise AssertionError(message)

def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def output_directory(stage,source):
    stage,source=Path(stage),Path(source)
    require(stage.is_absolute() and stage.is_dir(),'Existing absolute external stage required')
    require(not stage.resolve().is_relative_to(source.resolve()),'QA output must not enter frozen source')
    return stage.resolve()

def readbacks(directory):
    paths=sorted(Path(directory).glob('*.ppm'))
    require(len(paths)==36,'Exactly 36 actual GDI readbacks required')
    groups={}
    rows=[]
    for path in paths:
        raw=path.read_bytes()
        require(raw.startswith(HEADER) and len(raw)==len(HEADER)+192*128*3,'Invalid native PPM shape')
        label,material=path.stem.rsplit('-material-',1)
        require(material in ('0','1','2','3'),'Unexpected material slot')
        groups.setdefault(label,set()).add(material)
        rows.append({'name':path.name,'bytes':len(raw),'sha256':sha(path)})
    require(len(groups)==9 and all(v=={'0','1','2','3'} for v in groups.values()),'Nine complete four-material groups required')
    return rows

def main(exe):
    source=Path(__file__).resolve().parents[2]
    stage=output_directory(os.environ['HARBOR_BATCH_STAGE_DIRECTORY'],source)
    exe=Path(exe).resolve(strict=True)
    before=sha(exe)
    images=stage/'material-readback'
    require(not images.exists(),'Fresh native readback output required')
    env=dict(os.environ,HARBOR_STYLE42_OUTPUT=str(images))
    started=time.monotonic()
    result=subprocess.run([str(exe),'--widget-style-check'],env=env,cwd=source,
        stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=540,creationflags=0x08000000)
    for name,data in [('native-product.stdout.log',result.stdout),('native-product.stderr.log',result.stderr)]:
        with (stage/name).open('xb') as stream:
            stream.write(data)
    require(result.returncode==0,'Native product failed; original child logs retained')
    require(result.stdout.decode('utf-8').splitlines()==EXPECTED,'Native matrix/close output changed')
    rows=readbacks(images)
    require(sha(exe)==before,'Product executable changed during native check')
    proof={'schema':1,'passed':True,'kind':'actual_cumulative_style42_product_readbacks',
        'product_sha256':before,'command':[str(exe),'--widget-style-check'],
        'material_groups':9,'material_readbacks':rows,'queued_close_cases':16,
        'exit_code':result.returncode,'stdout_sha256':sha(stage/'native-product.stdout.log'),
        'stderr_sha256':sha(stage/'native-product.stderr.log'),
        'elapsed_seconds':round(time.monotonic()-started,3),'output_outside_source':True}
    with (stage/'native-product-verified.json').open('x',encoding='utf-8',newline='\n') as stream:
        json.dump(proof,stream,ensure_ascii=False,indent=2)
        stream.write('\n')
    print(PASS)

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe',required=True,type=Path)
    main(parser.parse_args().exe)
'''

TESTS=r'''"""Pure readback-carrier contracts; generated fixture files are not native evidence."""
import os
from pathlib import Path
import unittest
import uuid
import batch_check as m

class CarrierContracts(unittest.TestCase):
    def root(self):
        parent=Path(os.environ['HARBOR_BATCH_TEST_ROOT']).resolve(strict=True)
        root=parent/uuid.uuid4().hex
        root.mkdir()
        return root
    def grid(self):
        root=self.root()
        for group in range(9):
            for material in range(4):
                (root/f'fixture-{group}-material-{material}.ppm').write_bytes(m.HEADER+b'\x00'*(192*128*3))
        return root
    def test_output_requires_absolute(self):
        with self.assertRaises(AssertionError):
            m.output_directory(Path('.'),self.root())
    def test_output_rejects_source_tree(self):
        root=self.root()
        with self.assertRaises(AssertionError):
            m.output_directory(root,root)
    def test_readback_grid(self):
        self.assertEqual(len(m.readbacks(self.grid())),36)
    def test_readback_missing(self):
        root=self.grid()
        (root/'fixture-0-material-0.ppm').rename(root/'retained-original.ppm.bin')
        with self.assertRaises(AssertionError):
            m.readbacks(root)
    def test_readback_header(self):
        root=self.grid()
        path=root/'fixture-0-material-0.ppm'
        path.write_bytes(b'P3'+path.read_bytes()[2:])
        with self.assertRaises(AssertionError):
            m.readbacks(root)
    def test_readback_pixel_length(self):
        root=self.grid()
        path=root/'fixture-0-material-0.ppm'
        path.write_bytes(path.read_bytes()[:-1])
        with self.assertRaises(AssertionError):
            m.readbacks(root)

if __name__=='__main__':
    unittest.main(verbosity=2)
'''

README='''# .42 累计产品样式验收

batch_check.py 使用实际 HarborDock --widget-style-check，验证日历/倒数日四材质、16个队列SC_CLOSE、36个真实GDI读回。HARBOR_BATCH_STAGE_DIRECTORY 必须指向源码之外的现有绝对目录，子进程日志和PPM留在该目录。累计构建器负责私有桌面、Job、自然退出、前台/输入桌面和冻结源码保持。

```powershell
$env:HARBOR_BATCH_STAGE_DIRECTORY = 'F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/style42-native-new'
python -B -X utf8 tools/widget-style42-qa/batch_check.py --exe 'F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/product42-1/HarborDock.exe'
```

运行前创建上述独占输出目录；每次使用新目录。test_batch_check.py 的六项生成图片夹具只验证载体契约，不计为Rust或原生绘制结果。独立worker的run.py/audit.py保留源码，但有就地QA输出，应在独占可写源码副本执行，不用于冻结累计源。

本批接公共样式层、日历与倒数日，保留`.40`时钟和`.41`性能；其余组件消费者、动态材质、实机DPI/视觉继续按SCOPE.md登记。
'''


def merge_roots(base,worker):
    cargo=(base/'Cargo.toml').read_text('utf-8')
    anchor='    "crates/widget-layout",\n'
    B.require(cargo.count(anchor)==1 and '"crates/widget-style"' not in cargo,'Root workspace member preimage changed')
    cargo=cargo.replace(anchor,anchor+'    "crates/widget-style",\n',1)
    lock=(base/'Cargo.lock').read_text('utf-8')
    old=tomllib.loads(lock)
    block=re.search(r'^\[\[package\]\]\nname = "harbor-widget-style"\n.*?(?=^\[\[package\]\]|\Z)',
        (worker/'Cargo.lock').read_text('utf-8'),flags=re.M|re.S)
    B.require(block is not None and 'name = "harbor-widget-style"' not in lock,'Style package delta changed')
    for package in ('harbor-calendar-widget','harbor-countdown-days'):
        pattern=r'(^\[\[package\]\]\nname = "'+re.escape(package)+r'"\n.*?dependencies = \[\n)'
        lock,count=re.subn(pattern,lambda m:m.group(1)+' "harbor-widget-style",\n',lock,count=1,flags=re.M|re.S)
        B.require(count==1,'Component dependency block changed')
    anchor='[[package]]\nname = "itoa"\n'
    B.require(lock.count(anchor)==1,'Package insertion anchor changed')
    lock=lock.replace(anchor,block.group(0)+anchor,1)
    new=tomllib.loads(lock)
    old_packages={(p['name'],p['version'],p.get('source')):p for p in old['package']}
    new_packages={(p['name'],p['version'],p.get('source')):p for p in new['package']}
    B.require(set(new_packages)-set(old_packages)=={('harbor-widget-style','0.1.0',None)} and not set(old_packages)-set(new_packages),'Unexpected package registration delta')
    for key,value in old_packages.items():
        expected=copy.deepcopy(value)
        if value['name'] in ('harbor-calendar-widget','harbor-countdown-days'):
            expected['dependencies']=['harbor-widget-style',*expected['dependencies']]
        B.require(new_packages[key]==expected,'Unrelated locked package changed: '+key[0])
    parsed=tomllib.loads(cargo)
    previous=tomllib.loads((base/'Cargo.toml').read_text('utf-8'))
    expected=copy.deepcopy(previous)
    expected['workspace']['members'].append('crates/widget-style')
    B.require(parsed==expected,'Unrelated Cargo workspace setting changed')
    return {'Cargo.toml':cargo.encode('utf-8'),'Cargo.lock':lock.encode('utf-8')}


def main(base,worker,candidate,manifest,worker_proof):
    before=B.inventory(base)
    proof=json.loads((base.parent/'verified.json').read_bytes())
    B.require(proof['passed'] and proof['version']=='HarborDesk Dock 0.6.0-preview.41' and len(before)==proof['files']==943 and B.tree_digest(before)==proof['tree'],'Verified cumulative preview41 source required')
    B.require(not candidate.exists() and not manifest.exists() and not worker_proof.exists(),'Fresh style42 inputs required')
    qa=worker/'tools/widget-style42-qa'
    handoff_path=qa/'changed-files.json'
    handoff=json.loads(handoff_path.read_bytes())
    summary_path=qa/'verification-summary.json'
    summary=json.loads(summary_path.read_bytes())
    audit=json.loads((qa/'final-audit.json').read_bytes())
    B.require(handoff['integration_file_count']==len(handoff['files'])==22 and summary['passed']==128 and audit['outside_whitelist_modifications']==audit['frozen_hash_length_mismatches']==0,'Verified exact style42 worker delivery required')
    changed={}
    for row in handoff['files']:
        name=B.valid_path(row['relative_path'])
        B.require(B.sha(worker/name)==row['new_sha256'],'Worker source changed: '+name)
        if name not in ('Cargo.toml','Cargo.lock'):
            B.require(before.get(name)==row['base_sha256'],'Cumulative component preimage differs: '+name)
            changed[name]=(worker/name).read_bytes()
    changed.update(merge_roots(base,worker))
    qa_map={Path(row['path']).name:row for row in handoff['qa_sources']}
    for filename in ('base-s38.json','REFERENCES.md','SCOPE.md','run.py','audit.py'):
        row=qa_map[filename]
        B.require(B.sha(qa/filename)==row['sha256'],'Worker QA source changed')
        changed['tools/widget-style42-qa/'+filename]=(qa/filename).read_bytes()
    main_source=(base/'crates/dock-preview/src/main.rs').read_text('utf-8')
    old='--calendar | --calendar-check | '
    B.require(main_source.count(old)==1,'Product help preimage changed')
    main_source=main_source.replace(old,old+'--widget-style-check | ',1)
    anchor='        [a] if a == "--calendar-check" => {'
    B.require(main_source.count(anchor)==1,'Product calendar check arm changed')
    arm='''        [a] if a == "--widget-style-check" => {
            harbor_calendar_widget::style42_check()?;
            harbor_countdown_days::style42_check()?;
            println!("PASS widget-style42 native matrices and lifecycle");
            Ok(())
        }
'''
    main_source=main_source.replace(anchor,arm+anchor,1)
    changed['crates/dock-preview/src/main.rs']=main_source.encode('utf-8')
    for name,text in [('batch_check.py',NATIVE),('test_batch_check.py',TESTS),('README.md',README)]:
        if name.endswith('.py'):
            compile(text,name,'exec')
        changed['tools/widget-style42-qa/'+name]=text.encode('utf-8')
    candidate.mkdir(parents=True)
    for folder in ('widget-style','calendar-widget','countdown-days'):
        shutil.copytree(worker/'crates'/folder,candidate/'crates'/folder)
    for name,data in changed.items():
        path=candidate/name
        B.atomic_bytes(path,data,path.read_bytes() if path.is_file() else None)
    plan=copy.deepcopy(json.loads((manifest.parent/'performance41-manifest-1.json').read_bytes()))
    plan.update(version='0.6.0-preview.42',base_version='0.6.0-preview.41',base_files=len(before),base_tree_sha256=proof['tree'],
        allowed_prefixes=['crates/widget-style/','crates/calendar-widget/','crates/countdown-days/','tools/widget-style42-qa/'],
        allowed_files=['Cargo.toml','Cargo.lock','crates/dock-preview/src/main.rs'],
        checked_feature_prefixes=['crates/widget-style','crates/calendar-widget','crates/countdown-days'],
        product_only_paths=['Cargo.toml','Cargo.lock','crates/dock-preview/src/main.rs'],
        overlay=[{'path':name,'before_sha256':before.get(name),'after_sha256':hashlib.sha256(data).hexdigest()} for name,data in sorted(changed.items())],
        component_tests={**proof['component_tests'],'harbor-widget-style':14})
    for row in plan['stages']:
        if row['name']=='workspace':
            row['tests']={'passed':1187,'ignored':5,'targets':101}
        if row['name']=='doctests':
            row['tests']={'passed':3,'ignored':0,'targets':56}
    plan['stages'].insert(0,{'name':'widget-style','program':'cargo',
        'args':['test','-p','harbor-widget-style','-p','harbor-calendar-widget','-p','harbor-countdown-days','--all-targets','--no-fail-fast'],
        'timeout_seconds':900,'idle_timeout_seconds':360,'tests':{'passed':128,'ignored':0,'targets':8}})
    index=next(i for i,row in enumerate(plan['stages']) if row['name']=='version')+1
    plan['stages'].insert(index,{'name':'widget-style-native','program':'python','args':['$SOURCE/tools/widget-style42-qa/batch_check.py','--exe','$PRODUCT'],
        'timeout_seconds':600,'idle_timeout_seconds':360,'stdout':['PASS widget-style42: calendar/countdown material matrices, 16 queued closes and 36 GDI readbacks']})
    plan['functional_parity_remaining']+=['Shared widget-style consumers outside calendar/countdown remain unconnected','Material readbacks cover static owned backgrounds; upstream dynamic optics and physical DPI/visual qualification remain']
    worker_readback={'schema':1,'passed':True,'kind':'widget-style42_exact_worker_readback','handoff_sha256':B.sha(handoff_path),
        'verification_sha256':B.sha(summary_path),'final_audit_sha256':B.sha(qa/'final-audit.json'),
        'worker_rust_passed':128,'new_style_rust_passed':14,'worker_gdi_readbacks':36,'source_files':len(handoff['files']),
        'base_tree':proof['tree'],'root_delta':'one local member/package and two dependency edges; all existing packages/settings preserved'}
    B.json_new(worker_proof,worker_readback)
    plan['worker_verification_sha256']=B.sha(worker_proof)
    plan['references']=['01 Lume core/widget/widget_preferences.h:6-10 and core/calendar/calendar_settings.h:25-58','02 GlassBoard WidgetStyle.cs:52-85, GlassMaterials.cs and GlassCapture.cs; details in tools/widget-style42-qa/REFERENCES.md']
    B.validate(plan)
    B.check_inputs(base,candidate,plan)
    B.json_new(manifest,plan)
    B.require(B.inventory(base)==before,'Frozen cumulative preview41 source changed')
    print(json.dumps({'passed':True,'overlay_files':len(changed),'expected_source_files':len(before)+sum(row['before_sha256'] is None for row in plan['overlay']),
        'expected_workspace_passed':1187,'expected_workspace_targets':101,'manifest_sha256':B.sha(manifest)},ensure_ascii=False))

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ('base','worker','candidate','manifest','worker_proof'):
        parser.add_argument(name,type=Path)
    opts=parser.parse_args()
    main(*(getattr(opts,name).resolve(strict=name in ('base','worker')) for name in ('base','worker','candidate','manifest','worker_proof')))
