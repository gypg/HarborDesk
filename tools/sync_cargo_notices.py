"""Copy crate license texts from the checksum-verified Cargo archives in the local cache."""
import hashlib
import os
from pathlib import Path, PurePosixPath
import tarfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]


def main():
    home = Path(os.environ.get('CARGO_HOME',Path.home()/'.cargo'))
    dest = ROOT/'licenses/cargo'
    lines = ['# Cargo 依赖与许可','','下面的版本来自 `Cargo.lock`，包括构建工具与架构导入库。','']
    for pkg in tomllib.loads((ROOT/'Cargo.lock').read_text('utf-8'))['package']:
        if 'source' not in pkg: continue
        name=pkg['name']+'-'+pkg['version']; archive=next((home/'registry/cache').glob('*/'+name+'.crate'))
        if hashlib.sha256(archive.read_bytes()).hexdigest()!=pkg['checksum']: raise ValueError(name+' checksum mismatch')
        with tarfile.open(archive) as t:
            manifest=tomllib.loads(t.extractfile(name+'/Cargo.toml').read().decode('utf-8'))['package']
            folder=dest/name; folder.mkdir(parents=True,exist_ok=True); count=0
            for entry in t:
                parts=PurePosixPath(entry.name).parts
                if not entry.isfile() or len(parts)!=2 or parts[0]!=name or not parts[1].lower().startswith(('license','copying','notice')):continue
                b=t.extractfile(entry).read(); out=folder/parts[1]; tmp=out.with_suffix(out.suffix+'.tmp');tmp.write_bytes(b);tmp.replace(out);count+=1
            if not count: raise ValueError('No license text for '+name)
            lines.append(f'- [{name}]({name}/) — {manifest.get("license",manifest.get("license-file",""))}')
    tmp=dest/'INDEX.tmp';tmp.write_text('\n'.join(lines)+'\n',encoding='utf-8');tmp.replace(dest/'INDEX.md')
    print(len(lines)-4,'locked package licenses checked')


if __name__=='__main__': main()
