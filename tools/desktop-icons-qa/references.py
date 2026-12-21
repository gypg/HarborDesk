"""Write exact local 01/02 source references without changing those sources."""
import argparse
import hashlib
import json
from pathlib import Path

FILES = {
    '01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild': {
        'platform/windows/desktop_icons/desktop_icons_port.cpp': ['FindDesktopIconsTargets(', 'SetDesktopIconsVisible('],
        'platform/windows/desktop_icons/desktop_icons_runtime.cpp': ['bool Restore(', 'bool Rescan(', 'RegisterWindowMessageW(L"TaskbarCreated")', 'bool Stop()'],
        'core/desktop_icons/desktop_icons_policy.cpp': ['Policy::Tick(', 'Policy::Stop('],
        'apps/shell/desktop_icons_session.cpp': ['bool Restore()', 'bool Shutdown()'],
        'apps/shell/desktop_service_lifecycle.cpp': ['DesktopServiceLifecycle::Shutdown()'],
    },
    '02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard': {
        'DesktopVisibility.cs': ['private static void WriteHideIcons(', 'public static string SetHidden(', 'private static void Maintain()', 'public static void Recover(', 'public static void RestoreOriginal('],
        'ShellState.cs': ['public int? HideIcons'],
        'Program.cs': ['DesktopVisibility.Recover(', 'DesktopVisibility.RestoreOriginal('],
    },
}

def main(root,out):
    result=[]
    for base,files in FILES.items():
        for name,needles in files.items():
            path=root/base/name
            data=path.read_bytes()
            lines=data.decode('utf-8-sig').splitlines()
            matches={needle:[i+1 for i,line in enumerate(lines) if needle in line] for needle in needles}
            if not all(matches.values()):
                raise AssertionError((str(path),matches))
            result.append(dict(path=str(path.resolve()),sha256=hashlib.sha256(data).hexdigest(),lines=matches))
    with out.open('x',encoding='utf8') as stream:
        json.dump(dict(sources=result,read_only=True,equivalent_com_transaction_found=False),stream,ensure_ascii=False,indent=2)
    print(json.dumps(dict(files=len(result),receipt=str(out.resolve())),ensure_ascii=False))

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reference_root',type=Path); parser.add_argument('--out',required=True,type=Path)
    args=parser.parse_args(); main(args.reference_root,args.out)
