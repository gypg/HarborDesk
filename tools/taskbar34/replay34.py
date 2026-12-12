"""Build the independent taskbar window into a cumulative Dock from the public .33 source tree."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tomllib

HERE=Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent/'wallpaper33'))
import replay33 as prev

ROOT=prev.ROOT
MODULE_COMMIT='694f135444823964923337cd9d61ae47e8506bbe'
VERSIONS={1:'0.6.0-preview.34+taskbar-entry.1',2:'0.6.0-preview.34+taskbar-entry.2'}
TREES={1:(865,'a7184830a42289a8f8ac2989e5c15a1a5657e4718d242fd94342846ffac2eff3'),
       2:(865,'6e4320cc440dc0a68115543d09bab8fb1a77bfcdfd668a89053a169fdff546cb')}
NEW='crates/taskbar-preview/'
DOCK='crates/dock-preview/'
FILES=('Cargo.toml','src/core.rs','src/isolated.rs','src/journal.rs','src/lib.rs','src/native.rs','src/system_read.rs','tests/transactions.rs')
MODIFIED={'Cargo.toml','Cargo.lock',DOCK+'Cargo.toml',DOCK+'src/main.rs',DOCK+'src/actions.rs',DOCK+'src/window.rs'}
MESSAGE='PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters'
need=prev.need


def module(name):
    return subprocess.check_output(['git','show',MODULE_COMMIT+':tools/taskbar-preview/'+name],cwd=ROOT)


def replace(path,old,new):
    raw=path.read_bytes(); lf=b'\r\n' if b'\r\n' in raw else b'\n'
    b=lambda s:s.encode('utf8').replace(b'\n',lf)
    need(raw.count(b(old))==1,'source anchor missing or repeated: '+path.name+' / '+old[:45]);path.write_bytes(raw.replace(b(old),b(new)))


def hashes(root):
    result={}
    for p in root.rglob('*'):
        if p.is_symlink() or getattr(p.lstat(),'st_file_attributes',0)&0x400:raise ValueError('link in source')
        if p.is_file():result[p.relative_to(root).as_posix()]=prev.archive.digest(p)
    return result


def signature(d):return len(d),hashlib.sha256(json.dumps(sorted(d.items()),ensure_ascii=False,separators=(',',':')).encode()).hexdigest()


def prepare(base,out,revision=2):
    need(type(revision) is int and revision in VERSIONS,'unregistered entry revision');version=VERSIONS[revision]
    original=hashes(base);need(signature(original)==prev.PUBLIC_NEW,'need the portable .33 baseline, including its QA files')
    src=out/'source';shutil.copytree(base,src);mod=src/NEW
    for name in FILES:
        p=mod/name;p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(module(name))
    # The standalone mutation CLI remains a separate test tool; the packaged Dock links only the library.
    replace(mod/'Cargo.toml','harbor-taskbar-preview-development','harbor-taskbar-preview')
    replace(mod/'Cargo.toml','[workspace]\n\n','')
    replace(mod/'Cargo.toml','[[bin]]\nname = "TaskbarPreview"\npath = "src/main.rs"\n\n','')
    replace(mod/'src/native.rs','任务栏临时预览与还原（独立开发）','HarborDock · 任务栏')
    if revision==2:
        replace(mod/'src/native.rs','SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);\n        return 1;',
                'SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);\n        return DefWindowProcW(hwnd, msg, wp, lp);')
    replace(src/'Cargo.toml','    "crates/task-series",','    "crates/task-series",\n    "crates/taskbar-preview",')
    cm=src/DOCK/'Cargo.toml';lock=src/'Cargo.lock'
    for p in (cm,lock):replace(p,'0.6.0-preview.33',version)
    replace(cm,'[dependencies]\n','[dependencies]\ntaskbar_preview = { package = "harbor-taskbar-preview", path = "../taskbar-preview" }\n')
    # Apply the package entry already resolved in the standalone lock. No registry version changes.
    block=module('Cargo.lock').decode().split('[[package]]',2)[1].strip().replace('harbor-taskbar-preview-development','harbor-taskbar-preview')
    replace(lock,'[[package]]\nname = "harbor-todo-core"','[[package]]\n'+block+'\n\n[[package]]\nname = "harbor-todo-core"')
    replace(lock,' "harbor-subtasks-widget",\n "harbor-todo-widget",',' "harbor-subtasks-widget",\n "harbor-taskbar-preview",\n "harbor-todo-widget",')
    main=src/DOCK/'src/main.rs';actions=src/DOCK/'src/actions.rs';win=src/DOCK/'src/window.rs'
    replace(main,'mod desktop_icons;','mod desktop_icons;\nmod taskbar;')
    replace(main,'--desktop-icons | --desktop-icons-check |','--taskbar | --taskbar-check | --desktop-icons | --desktop-icons-check |')
    replace(main,'        [a] if a == "--desktop-icons"', '        [a] if a == "--taskbar" => taskbar::run(),\n        [a] if a == "--taskbar-check" => {\n            taskbar::self_check()?;\n            println!("'+MESSAGE+'");\n            Ok(())\n        }\n        [a] if a == "--desktop-icons"')
    replace(main,'                            | "--desktop-icons"','                            | "--taskbar"\n                            | "--desktop-icons"')
    replace(actions,'    DesktopIcons,\n','    DesktopIcons,\n    Taskbar,\n')
    replace(actions,' // 174 is reserved for the active island.',' // 174 is reserved for the active island.\n    (176, "任务栏", Action::Taskbar),')
    replace(actions,'        DesktopIcons =>','        Taskbar => launch_child("--taskbar", "任务栏"),\n        DesktopIcons =>')
    replace(actions,'168, 169, 173, 175\n','168, 169, 173, 175, 176\n')
    replace(actions,'                Action::DesktopIcons,','                Action::DesktopIcons,\n                Action::Taskbar,')
    replace(win,'面板菜单的“桌面图标管理”','面板菜单的“任务栏”打开独立窗口，查看系统状态；关闭后返回 Dock。\\n\\n面板菜单的“桌面图标管理”')
    shutil.copyfile(HERE/'dock_taskbar.rs',src/DOCK/'src/taskbar.rs')
    after=hashes(src);added=set(after)-set(original);changed={k for k in original if after.get(k)!=original[k]}
    need(changed==MODIFIED and added=={DOCK+'src/taskbar.rs',*(NEW+k for k in FILES)},'unexpected integration changes')
    packages=tomllib.loads(lock.read_text(encoding='utf8'))['package'];dock=next(p for p in packages if p['name']=='harbor-dock-preview')
    need(dock['version']==version and 'harbor-taskbar-preview' in dock['dependencies'],'integration missing in lock')
    need(hashes(base)==original,'original source changed')
    count,tree=signature(after);need((count,tree)==TREES[revision],'integrated source does not match the pinned .34 entry tree')
    print('verified integrated tree',count,tree,flush=True)
    receipt=dict(scope='cumulative_taskbar_entry',release_qualification=False,version=version,base_tree=prev.PUBLIC_NEW[1],
                 module_commit=MODULE_COMMIT,files=count,tree=tree,modified=sorted(changed),added=sorted(added))
    prev.archive.json_new(out/'source.json',receipt);return src,receipt


def run(base,out,build=False,revision=2):
    base,out=prev.check_separation(base,out);out=prev.archive.new_output(out,ROOT)
    src,receipt=prepare(base,out,revision)
    if not build:return
    env={k:v for k,v in os.environ.items() if not k.upper().startswith(('HARBOR','RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER'))}
    for x in ('local','roaming','temp'):(out/x).mkdir()
    env.update(APPDATA=str(out/'roaming'),LOCALAPPDATA=str(out/'local'),TEMP=str(out/'temp'),TMP=str(out/'temp'),
               CARGO_TARGET_DIR=str(out/'target'),CARGO_BUILD_JOBS='2',CARGO_NET_OFFLINE='true')
    def invoke(args,log):return prev.archive.run(args,cwd=src,env=env,log=out/log)
    opts=['--locked','--offline','--target',prev.TRIPLE,'-j2'];dock='harbor-dock-preview';pkg='harbor-taskbar-preview'
    invoke(['cargo','build',*opts,'-p',dock],'build.log')
    exe=out/'HarborDock.exe';shutil.copyfile(out/'target'/prev.TRIPLE/'debug/HarborDock.exe',exe)
    for flag,expected in [('--version','HarborDesk Dock '+receipt['version']),('--taskbar-check',MESSAGE)]:
        need(invoke([str(exe),flag],flag[2:]+'.log').splitlines()==[expected],flag+' failed')
    helptext=invoke([str(exe),'--help'],'help.log');need('--taskbar | --taskbar-check' in helptext,'missing public commands')
    checks=invoke(['cargo','test',*opts,'-p',pkg,'--test','transactions'],'transactions.log')
    need('22 passed; 0 failed; 0 ignored;' in checks,'taskbar transaction tests missing')
    actions=invoke(['cargo','test',*opts,'-p',dock,'--bin','HarborDock','actions::tests::'],'dock-actions.log')
    need('native_panels_have_unique_stable_commands ... ok' in actions,'menu contract test missing')
    need(signature(hashes(src))==(receipt['files'],receipt['tree']) and signature(hashes(base))==prev.PUBLIC_NEW,'source changed during build')
    prev.archive.json_new(out/'build.json',dict(**receipt,exe_sha256=prev.archive.digest(exe),help_verified=True,
                          menu_contract=True,component_tests=22,hidden_isolated_roundtrip=True,system_mutations_in_test=0))
    print('built and tested',exe.name,prev.archive.digest(exe),flush=True)


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('source33',type=Path);p.add_argument('new_output',type=Path)
    p.add_argument('--build',action='store_true');p.add_argument('--revision',choices=(1,2),default=2,type=int)
    a=p.parse_args();run(a.source33,a.new_output,a.build,a.revision)
