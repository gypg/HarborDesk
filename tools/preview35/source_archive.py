"""Create and byte-check the full .35 development source archive."""
import argparse
import hashlib
import json
from pathlib import Path
import zipfile

from build import HERE, VERSION, inventory, sha, tree_digest, write_json


def package(product, archive, receipt_file):
    proof = json.loads((product / 'verified.json').read_text('utf-8'))
    pins = json.loads((HERE / 'source-pins.json').read_text('utf-8'))
    source = product / 'source'
    files = inventory(source)
    if (not proof['passed'] or proof['version'] != 'HarborDesk Dock ' + VERSION
            or proof['tree'] != pins['tree'] or len(files) != pins['files']
            or tree_digest(files) != pins['tree']):
        raise ValueError('Source is not the verified .35 tree.')
    with zipfile.ZipFile(archive, 'x') as package:
        for name in sorted(files):
            entry = zipfile.ZipInfo('HarborDesk/' + name, (2026, 12, 12, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            package.writestr(entry, (source / name).read_bytes(),
                             compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    with zipfile.ZipFile(archive) as package:
        names = package.namelist()
        expected = {'HarborDesk/' + name for name in files}
        if len(names) != len(set(name.casefold() for name in names)) or set(names) != expected:
            raise ValueError('Source ZIP members differ from the verified tree.')
        for name, digest in files.items():
            if hashlib.sha256(package.read('HarborDesk/' + name)).hexdigest() != digest:
                raise ValueError('Source ZIP member changed: ' + name)
    if inventory(source) != files:
        raise ValueError('Source changed while creating the archive.')
    receipt = {'schema': 1, 'version': VERSION, 'kind': 'complete35_source_archive',
        'zip_sha256': sha(archive), 'zip_bytes': archive.stat().st_size,
        'files': len(files), 'tree': tree_digest(files), 'source_preserved': True,
        'product_verification_sha256': sha(product / 'verified.json'),
        'product_exe_sha256': proof['exe_sha256']}
    write_json(receipt_file, receipt)
    print(json.dumps(receipt, ensure_ascii=False))
    return receipt


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('product', type=Path)
    parser.add_argument('new_zip', type=Path)
    parser.add_argument('new_receipt', type=Path)
    args = parser.parse_args()
    package(args.product.resolve(strict=True), args.new_zip.resolve(), args.new_receipt.resolve())
