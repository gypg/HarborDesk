"""Create a reviewable integration patch exclusively in a new artifact tree.

No source in the live checkout is written. This patch offers CLI integration;
the Dock menu and product version remain the main integrator's choice.
"""
import argparse
import difflib
import hashlib
import json
from pathlib import Path

def sha(data):
    return hashlib.sha256(data).hexdigest()

def main(workspace,out):
    workspace=workspace.resolve(strict=True); out=out.resolve(); out.mkdir(exist_ok=False)
    names=['Cargo.toml','crates/dock-preview/Cargo.toml','crates/dock-preview/src/main.rs',
           'crates/desktop-icon-visibility/Cargo.toml']
    before={name:(workspace/name).read_bytes() for name in names}
    after={name:data.decode('utf8') for name,data in before.items()}
    def replace(name,old,new):
        if after[name].count(old)!=1:
            raise AssertionError('integration anchor differs: '+name)
        after[name]=after[name].replace(old,new,1)
    replace(names[0],'    "crates/dock-appearance",','    "crates/desktop-icon-visibility",\n    "crates/dock-appearance",')
    replace(names[1],'[dependencies]\n','[dependencies]\nharbor-desktop-icon-visibility = { path = "../desktop-icon-visibility" }\n')
    replace(names[2],'        [] => window::run(window::Run::Interactive),',
'''        [] => window::run(window::Run::Interactive),
        [a] if a == "--desktop-icons" => {
            let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?;
            let profile = Path::new(&local).join("HarborDesk").join("DesktopIcons");
            harbor_desktop_icon_visibility::run(&profile)
        }
        [a] if a == "--desktop-icons-check" => {
            harbor_desktop_icon_visibility::self_check()?;
            println!("PASS synthetic desktop icon visibility transactions");
            Ok(())
        }''')
    replace(names[2],'    "--updates | --updates-check | --capture | --capture-check | ",',
        '    "--updates | --updates-check | --capture | --capture-check | ",\n    "--desktop-icons | --desktop-icons-check | ",')
    replace(names[3],'''# This independent development slice does not edit the parent workspace.
# Remove this table when the main workspace integrates the crate.
[workspace]

''','')
    patches=[]
    for name in names:
        old=before[name].decode('utf8')
        for folder,text in [('before',old),('after',after[name])]:
            path=out/folder/name; path.parent.mkdir(parents=True,exist_ok=True)
            path.write_bytes(text.encode('utf8'))
        patches.extend(difflib.unified_diff(old.splitlines(True),after[name].splitlines(True),
                                           fromfile='a/'+name,tofile='b/'+name,n=3))
    patch=out/'desktop-icons-cli.patch'
    patch.write_bytes(''.join(patches).encode('utf8'))
    unchanged={name:(workspace/name).read_bytes()==before[name] for name in names}
    if not all(unchanged.values()):
        raise AssertionError('live input changed while exporting')
    proof=dict(live_sources_unchanged=unchanged,source_before={name:sha(data) for name,data in before.items()},
               patch_sha256=sha(patch.read_bytes()),integration_build_status='not_run_mainline_integration_pending',
               root_lockfile='main_integrator_updates_after_review',dock_menu='main_integrator_owned',
               patch_covers_new_crate_files=False,new_crate='copy the reviewed crates/desktop-icon-visibility directory first')
    (out/'export.json').write_text(json.dumps(proof,ensure_ascii=False,indent=2),encoding='utf8')
    print(json.dumps(dict(patch=str(patch),live_sources_unchanged=True),ensure_ascii=False))

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('workspace',type=Path); parser.add_argument('--out',required=True,type=Path)
    args=parser.parse_args(); main(args.workspace,args.out)
