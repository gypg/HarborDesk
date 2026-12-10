"""Build the shipped offline index from a local GeoNames CN.zip; normal builds use the fixture."""
import argparse
import ctypes
import hashlib
from pathlib import Path
import re
import unicodedata
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]


def write_changed(dest, data):
    if dest.is_file() and dest.read_bytes() == data:
        return
    tmp = dest.with_suffix('.tsv.new')
    tmp.write_bytes(data)
    tmp.replace(dest)

HAN = re.compile(r'[\u3400-\u9fff]{2,30}\Z')


def simplify(s):
    fn = ctypes.windll.kernel32.LCMapStringEx
    buf = ctypes.create_unicode_buffer(len(s) * 2 + 8)
    result = fn('zh-CN', 0x02000000, s, len(s), buf, len(buf), None, None, 0)
    if result <= 0:
        raise OSError('LCMapStringEx(LCMAP_SIMPLIFIED_CHINESE) failed')
    return buf[:result]


def names(row):
    base = row[2] or row[1]
    names = [s for s in row[3].split(',') if HAN.fullmatch(s)]
    suffixes = {'ADM1': ('省','市','自治区','特别行政区'), 'ADM2': ('市','州','盟','地区','县','区'),
                'ADM3': ('区','市','县','旗','自治州','林区','特区')}[row[7]]
    simple = sorted({simplify(s) for s in names}, key=lambda s:(not s.endswith(suffixes),len(s),s))
    canonical = simple[0] if simple else base
    aliases = sorted({*simple, *names, row[1], base} - {canonical, ''})
    return canonical, '|'.join(aliases)


def build(archive):
    with ZipFile(archive) as z, z.open('CN.txt') as src:
        rows = []
        for line in src:
            r = line.decode('utf8').rstrip('\r\n').split('\t')
            if r[6] == 'A' and r[7] in ('ADM1','ADM2','ADM3'):
                rows.append((r,*names(r)))
    adm1 = {r[10]:s for r,s,_ in rows if r[7]=='ADM1'}
    adm2 = {(r[10],r[11]):s for r,s,_ in rows if r[7]=='ADM2'}
    data = []
    for r, name, aliases in sorted(rows, key=lambda v:int(v[0][0])):
        province = adm1.get(r[10],'')
        city = adm2.get((r[10],r[11]),'') if r[11] else ''
        if not (-90 <= float(r[4]) <= 90 and -180 <= float(r[5]) <= 180):
            raise ValueError('invalid coordinate')
        fields = [r[0],name,province,city,r[4],r[5],aliases]
        data.append('\t'.join(unicodedata.normalize('NFC',f) for f in fields))
    dest = ROOT/'crates/places/data/china.tsv'
    write_changed(dest, ('\n'.join(data)+'\n').encode())
    print(f'{len(data)} ADM1–ADM3 rows; source SHA-256 {hashlib.sha256(archive.read_bytes()).hexdigest()}')


if __name__ == '__main__':
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('archive',type=Path,help='https://download.geonames.org/export/dump/CN.zip')
    build(ap.parse_args().archive)
