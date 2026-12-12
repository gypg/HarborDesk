"""Run the established native .33 rollback checks against the exact .35 product."""
import argparse
import copy
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / 'taskbar34-qa'))
import driver
from summarize import public_receipt as receipt34

VERSION = 'HarborDesk Dock 0.6.0-preview.35'
OLD_SHA = 'ee9b8b6f1b16c908047230d7da000b361a8399df70bb59dc98363dde1a2379a1'


def public_receipt35(value):
    normalized = copy.deepcopy(value)
    for case in normalized['scenarios']:
        if case.get('sequence') == [33, 35, 33, 35]:
            case['sequence'] = [33, 34, 33, 34]
    # Reuse the existing native-process counters, then report the real version
    # labels and identities from this run.
    result = receipt34(normalized)
    result.update(kind='preview35_33_native_pair', sequence=[33, 35, 33, 35])
    return result


class Suite35(driver.Suite):
    def case(self, name, function):
        return super().case(name.replace('_33_34_33_34', '_33_35_33_35'), function)

    def roundtrip(self, mode, record):
        super().roundtrip(mode, record)
        record['sequence'] = [33, 35, 33, 35]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('product', type=Path)
    parser.add_argument('old33', type=Path)
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    product = args.product.resolve(strict=True)
    proof = json.loads((product / 'verified.json').read_text('utf-8'))
    new, old, out = product / 'HarborDock.exe', args.old33.resolve(strict=True), args.out.resolve()
    driver.need(proof['passed'] and proof['version'] == VERSION, 'unverified35_product')
    driver.need(not out.exists() and out.parent.is_dir(), 'output_must_be_new_with_existing_parent')
    out.mkdir()
    driver.public_receipt = public_receipt35
    result = Suite35(new, old, out, VERSION, proof['exe_sha256'], OLD_SHA).execute()
    public = json.loads((out / 'public-receipt.json').read_text('utf-8'))
    driver.need(public['new_sha256'] == proof['exe_sha256'] and public['old_sha256'] == OLD_SHA,
                'native_pair_executable_identity_mismatch')
    accepted = bool(result['passed'] and public['completed_roundtrips'] == 3
        and public['lifecycle']['natural_exit0'] == public['lifecycle']['total_processes']
        and public['lifecycle']['forced_cleanup_sessions'] == 0
        and public['configuration']['protected_seed_files'] == 16
        and public['desktop']['input_desktop_unchanged']
        and public['system_mutation_buttons_invoked'] == 0)
    print(json.dumps(public, ensure_ascii=False))
    return 0 if accepted else 1


if __name__ == '__main__':
    raise SystemExit(main())
