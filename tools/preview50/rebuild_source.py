"""独立验证、解压并重建 .49 完整源码、四EXE及全部任务栏载荷。"""
import argparse
import base64
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import stat
import subprocess
import sys
import traceback
import zipfile

FILES = 1133
TREE = '198b3fef054c24ef092e7205eab7f9b4f61eaeca530d55c2800cc9dfb52d746c'
ZIP_SHA = ''
ZIP_BYTES = 0
HELPERS = ''
VERSION = 'HarborDesk Dock 0.6.0-preview.50'
TARGET = 'x86_64-pc-windows-msvc'

def need(ok, reason):
    if not ok:raise ValueError(reason)

def sha(path):
    with Path(path).open('rb') as stream:return hashlib.file_digest(stream,'sha256').hexdigest()

def save(path,value):
    with Path(path).open('x',encoding='utf8',newline='\n') as stream:
        json.dump(value,stream,ensure_ascii=False,indent=2);stream.write('\n')

def inventory(root):
    result={}
    for p in root.rglob('*'):
        need(not p.is_symlink() and not getattr(p.lstat(),'st_file_attributes',0)&0x400,'source_link')
        if p.is_file():result[p.relative_to(root).as_posix()]=sha(p)
    return result

def tree(rows):
    return hashlib.sha256(json.dumps(sorted(rows.items()),ensure_ascii=False,separators=(',',':')).encode()).hexdigest()

def unpack(archive,out):
    need(not out.exists() and out.parent.is_dir(),'要求现有父目录下的全新输出目录')
    need(ZIP_SHA and ZIP_BYTES and archive.stat().st_size==ZIP_BYTES and sha(archive)==ZIP_SHA,'源码 ZIP 身份不符')
    with zipfile.ZipFile(archive) as z:
        entries=z.infolist()
        need(len(entries)==len({i.filename.casefold() for i in entries})==FILES,'源码成员数不符')
        for item in entries:
            path=PurePosixPath(item.filename)
            need(len(path.parts)>1 and path.parts[0]=='HarborDesk' and '..' not in path.parts
                 and path.as_posix()==item.filename and ':' not in item.filename and '\\' not in item.filename
                 and stat.S_ISREG(item.external_attr>>16),'源码成员路径不符')
        out.mkdir()
        for item in entries:
            path=out/item.filename;path.parent.mkdir(parents=True,exist_ok=True)
            with path.open('xb') as stream:stream.write(z.read(item))
    source=out/'HarborDesk';files=inventory(source)
    need(len(files)==FILES and tree(files)==TREE,'源码树不符')
    save(out/'source.json',dict(passed=True,files=FILES,tree_sha256=TREE,zip_sha256=ZIP_SHA,
        zip_bytes=ZIP_BYTES,source_only=True))
    print('源码逐文件回读通过：'+str(FILES)+' 文件；'+TREE,flush=True)
    return source

def build(source,out,cargo_home=None):
    need(os.name=='nt','重建要求 Windows x64 Rust MSVC 工具链')
    need(HELPERS,'独立 Job/桌面运行库缺失')
    helpers=out/'runner'
    with zipfile.ZipFile(io.BytesIO(base64.b85decode(HELPERS))) as z:z.extractall(helpers)
    sys.path.insert(0,str(helpers))
    from owned_controls import Run
    real=Path(subprocess.check_output(['rustup','which','rustc'],text=True,timeout=30).strip())
    linker=real.parent.parent/('lib/rustlib/'+TARGET+'/bin/rust-lld.exe')
    need(linker.is_file(),'缺少 Rust bundled Windows LLD')
    cargo=shutil.which('cargo');need(cargo,'缺少 Cargo')
    files=inventory(source);stages={}
    def run(label,exe,args,expected=0,seconds=1200,env=None):
        row={};stages[label]=row
        try:
            with Run(out/label,out/'profile',row,hard_seconds=seconds+15) as session:
                session.env.update(CARGO_TARGET_DIR=str(out/'target'),CARGO_NET_OFFLINE='true',
                    CARGO_BUILD_JOBS='2',RUST_TEST_THREADS='2',CARGO_TERM_COLOR='never',
                    CARGO_ENCODED_RUSTFLAGS='\x1f'.join(['-C','linker='+str(linker),'-C','linker-flavor=lld-link']))
                if env:session.env.update(env)
                if cargo_home:session.env['CARGO_HOME']=str(cargo_home.resolve(strict=True))
                output=session.capture(exe,args,expected=expected,timeout=seconds)
                session.finish()
            return output
        finally:save(out/(label+'.json'),row)
    try:
        run('build',cargo,['build','--manifest-path',str(source/'Cargo.toml'),'--locked','--offline',
            '--target',TARGET,'-j2','-p','harbor-dock-preview','--bin','HarborDock',
            '-p','harbor-update-installer','--bin','harbor-update-installer',
            '-p','harbor-desktop-icon-visibility','--bin','desktop-icons-manager',
            '-p','harbor-taskbar34-live','--bin','desktop49-taskbar',
            '-p','harbor-music-panel','--bin','harbor-music50',
            '-p','harbor-online-music','--bin','media47-probe',
            '-p','harbor-music-visuals','--bin','music50-visual-probe',
            '-p','harbor-music-playback','--bins'],seconds=1800)
        binaries=out/'target'/TARGET/'debug'
        need(run('version',binaries/'HarborDock.exe',['--version'])==[VERSION,''],'重建版本不符')
        helper=run('helper-usage',binaries/'harbor-update-installer.exe',['--help'],expected=1)
        need(helper==['','harbor-update-installer --apply REQUEST | --recover JOURNAL'],'助手入口不符')

        native_dir=out/'desktop49-native-data';native_dir.mkdir()
        native_output=run('desktop49-native',sys.executable,['-B','-X','utf8',str(source/'tools/desktop49-qa/batch_check.py'),
            '--exe',str(binaries/'HarborDock.exe')],seconds=180,env={
                'CARGO_TARGET_DIR':str(out/'target'/TARGET),'HARBOR_BATCH_STAGE_DIRECTORY':str(native_dir)})
        native=json.loads((native_dir/'desktop49-current-verified.json').read_bytes())
        need(not native_output[1] and native['passed'] and native['product_sha256']==sha(binaries/'HarborDock.exe')
             and sorted(r['assertions'] for r in native['binaries'])==[5,11],'下载源49原生复验不符')
        need(inventory(source)==files,'重建改写源码')
        output=out/'bin';output.mkdir()
        for name in ('HarborDock.exe','harbor-update-installer.exe','desktop-icons-manager.exe','desktop49-taskbar.exe'):shutil.copyfile(binaries/name,output/name)

        payload={n[len('crates/taskbar34-live/payload/2026.1/'):]:h for n,h in files.items() if n.startswith('crates/taskbar34-live/payload/2026.1/')}
        for n,h in payload.items():
            dest=output/'taskbar-core/2026.1'/n;dest.parent.mkdir(parents=True,exist_ok=True)
            shutil.copyfile(source/'crates/taskbar34-live/payload/2026.1'/n,dest)
            need(sha(dest)==h,'下载源taskbar载荷不符')
        save(out/'verified.json',dict(passed=True,version=VERSION,source_files=FILES,source_tree=TREE,
            zip_sha256=ZIP_SHA,binaries={n:sha(output/n) for n in ('HarborDock.exe','harbor-update-installer.exe','desktop-icons-manager.exe','desktop49-taskbar.exe')},
            source_preserved=True,target_directory=str(out/'target'),stages=stages,desktop49_native_assertions=16,
            taskbar_payload=payload,complete_deployment=True,release_qualification=False))
    except Exception:
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf8');raise

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('zip',type=Path);p.add_argument('new_output',type=Path)
    p.add_argument('--source-only',action='store_true');p.add_argument('--cargo-home',type=Path)
    a=p.parse_args();output=a.new_output.resolve();source=unpack(a.zip.resolve(strict=True),output)
    if not a.source_only:build(source,output,a.cargo_home)
