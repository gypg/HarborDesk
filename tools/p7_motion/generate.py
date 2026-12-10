"""Compile Lume 1.1.6's original motion methods with an injected clock; save a new geometry TSV."""
import argparse
import hashlib
from pathlib import Path
import subprocess
import tempfile

PREFIX = 'platform/windows/dock/'
PIN = {
    PREFIX+'dock_window.cpp':'1ac155ebdeecc6f0ad7edd68c7816540469bc0dd938ada944bd53718542ae76b',
    PREFIX+'dock_window.h':'e328edcb2801bb73cea6d832184b13fbf181c61950b68572683e03ce47e76dc6',
    PREFIX+'dock_spring.h':'5629cbddecf7c802fd8849573910ad1446871c5ce8d25d9f7d2f338a3a0296d8',
    'core/dock/dock_model.h':'9d6e1d5197c526def3fb2bfddf831489a34e01f1d1279611a6cb9708dd6fedfa',
}


def definition(src, signature):
    # These pinned method bodies have no braces in strings or comments.
    if src.count(signature) != 1:
        raise ValueError(f'Source contract changed: {signature}')
    start = src.index(signature); depth = 0
    for i in range(src.index('{', start), len(src)):
        depth += (src[i] == '{') - (src[i] == '}')
        if depth == 0:
            return src[start:i+1]
    raise ValueError(signature)


def generate(checkout, out):
    native = (checkout / 'native-rebuild').resolve(strict=True)
    for name, digest in PIN.items():
        data = (native / name).read_bytes().replace(b'\r\n',b'\n')
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError('Expected pinned Lume 1.1.6 source: '+name)
    src = (native / (PREFIX+'dock_window.cpp')).read_text('utf-8-sig')
    free = [definition(src, sig) for sig in ('float ItemWidth(const dock::Item& item) {',
            'float ItemWidth(const dock::Item& item, float scale) {', 'WidgetRect DockWindow::Slot(',
            'float DockWindow::Magnification(')]
    free += [next(line for line in src.splitlines() if line.startswith('constexpr float DragThreshold ='))]
    methods = [definition(src, sig) for sig in ('float Spacing() const {','float RestOf(float q) const {',
               'float RestAnchor() const {','void Anchor() {','float GapWidth() const {','void Layout() {',
               'float Visual(std::size_t i) {','bool Step() {')]
    template = Path(__file__).with_name('oracle.cpp.in').read_text('utf8')
    if out.exists(): raise FileExistsError(out)
    with tempfile.TemporaryDirectory(prefix='HarborMotion-') as directory:
        d = Path(directory); build = d/'build'
        (d/'oracle.cpp').write_text(template.replace('@FREE_FUNCTIONS@','\n'.join(free)).replace('@METHODS@','\n'.join(methods)),encoding='utf8')
        (d/'CMakeLists.txt').write_text('''cmake_minimum_required(VERSION 3.20)
project(HarborMotion LANGUAGES CXX)
add_executable(replay oracle.cpp)
target_compile_features(replay PRIVATE cxx_std_17)
target_include_directories(replay PRIVATE "${LUME_NATIVE}")
target_compile_definitions(replay PRIVATE NOMINMAX WIN32_LEAN_AND_MEAN UNICODE _UNICODE)
target_compile_options(replay PRIVATE /utf-8)
''',encoding='ascii')
        subprocess.run(['cmake','-S',d,'-B',build,'-G','Visual Studio 17 2022','-A','x64',f'-DLUME_NATIVE:PATH={native}'],check=True)
        subprocess.run(['cmake','--build',build,'--config','Release'],check=True)
        result = subprocess.check_output([build/'Release/replay.exe']).replace(b'\r\n',b'\n')
    if len(result.splitlines()) != 433: raise ValueError('Incomplete motion trace')
    out.parent.mkdir(parents=True,exist_ok=True)
    with out.open('xb') as f: f.write(result)
    print('432 motion steps; SHA-256',hashlib.sha256(result).hexdigest())


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('checkout',type=Path,help='pinned Lume source root containing native-rebuild')
    parser.add_argument('out',type=Path,help='new TSV file')
    args=parser.parse_args();generate(args.checkout,args.out)
