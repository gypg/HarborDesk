"""Pack or audit the specific four-run Win10 Present interval diagnostic. No desktop access during audit."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from edge_visible_series import assess
from p7_motion.present_report import report
from verify_visible_release import recompute

ORDER = [(0, 100), (1, 100), (1, 150), (0, 150)]
FIXED = {
    'result.json': 'f6ed0ab2afbf02066077167523ea49204d5e88047c7fea6f44259468b6332781',
    'device.json': 'd6cc365834a6878ce74612711b89811a329e1605b2cf5499c3b98668fc9aa35a',
    'plan.json': '4c97fa4c2901f11e36ea21531e28e195ac685abf4e01656976fb9a5d4207dea5',
}
RAW = ('composed.csv', 'marks.json', 'submit.csv', 'present.csv', 'result.json')
NAMES = sorted([*FIXED, *(f'{i}-{mode}-{pct}/{name}' for i, (mode, pct) in enumerate(ORDER, 1)
                          for name in ['summary.json', *('1-rust/' + n for n in RAW)])])


def need(ok, why):
    if not ok: raise ValueError(why)


def sha(raw): return hashlib.sha256(raw).hexdigest()


def review(root):
    load = lambda p: json.loads(p.read_bytes())
    need(all(sha((root/n).read_bytes()) == h for n,h in FIXED.items()), 'wrong recording')
    meta, device, plan = (load(root/n) for n in FIXED)
    need(meta['diagnostic_only'] and not meta['release_qualification'] and meta['complete'] and len(meta['runs']) == 4
         and plan['retries'] == 0 and plan['order'] == list(map(list, ORDER)), 'wrong scope or order')
    rows = []
    for i, ((mode, pct), r) in enumerate(zip(ORDER, meta['runs']), 1):
        folder = root / f'{i}-{mode}-{pct}'; d = folder/'1-rust'
        need(r['measured'] and (r['mode'], r['layout']) == (mode,pct) and r['natural_exits'] == 2
             and r['actual_branch_and_pid_verified'], 'unobserved interval or invalid custody')
        need(set(r['raw_sha256']) == set(RAW) and all(sha((d/k).read_bytes()) == v for k,v in r['raw_sha256'].items()), 'raw sample mismatch')
        values = dict(subject='rust', **load(d/'result.json')); checks=assess(values)
        # summary.json is a redundant input. Reject any unknown/extraneous content before packing.
        need(load(folder/'summary.json') == dict(mode='liquid',edge=True,full=True,runs=[values]), 'unexpected summary content')
        pixels = recompute(folder,dict(measured=True,exit=0,passed=all(checks.values()),layout_percent=pct,
                                      values=values,checks=checks),device['system_dpi'],require_passing=False)
        dxgi = report(d/'present.csv',phase=1)
        with (d/'submit.csv').open(encoding='utf8',newline='') as stream:
            submits = sum(row['phase']=='1' for row in csv.DictReader(stream))
        need(dxgi == r['dxgi'] and dxgi['sampled_calls'] == r['motion_presents'] and submits == r['motion_submits']
             and checks == r['original_gates'] and pixels['idle_changes'] == r['idle_changes'] and
             (pixels['p95_ms'],pixels['observed_changes_per_second']) == (r['visible_p95_ms'],r['visible_changes_per_second']), 'recomputed metrics differ')
        rows.append(dict(interval=mode,layout_percent=pct,p95_ms=pixels['p95_ms'],changes_per_second=pixels['observed_changes_per_second'],
                         idle_changes=pixels['idle_changes'],motion_presents=dxgi['sampled_calls'],cpu_median=r['cpu_percent_median'],
                         adequate_clean_sample=checks['adequate_clean_sample']))
    return dict(diagnostic_only=True,release_qualification=False,device=device,runs=rows,
                exe_sha256=meta['exe_sha256'],frozen_sha256=meta['frozen_sha256'],observer_sha256=meta['observer_sha256'])


def audit(path):
    need(path.stat().st_size <= 1_000_000, 'unexpected archive size')
    with zipfile.ZipFile(path) as z, tempfile.TemporaryDirectory() as d:
        root=Path(d); need(sorted(z.namelist()) == NAMES,'unexpected members')
        for i in z.infolist():
            need(i.file_size <= 160_000, 'oversize member')
            p=root/i.filename;p.parent.mkdir(exist_ok=True,parents=True);p.write_bytes(z.read(i))
        value=review(root)
    return dict(**value,archive_sha256=sha(path.read_bytes()),members=len(NAMES))


def pack(folder,dest):
    from capture_interval import measure
    r = json.loads((folder/'result.json').read_bytes()); device=json.loads((folder/'device.json').read_bytes())
    # Includes checking the local post-Present marker against the actual child PID. Do not publish PIDs or desktop samples.
    for i, (mode,pct) in enumerate(ORDER,1):
        need(measure(folder/f'{i}-{mode}-{pct}',mode,pct,device['system_dpi']) == r['runs'][i-1],'capture custody differs')
    review(folder)
    with zipfile.ZipFile(dest,'x') as z:
        for n in NAMES:
            item=zipfile.ZipInfo(n, (2020,1,1,0,0,0));item.create_system=3;item.external_attr=0o100644<<16
            z.writestr(item,(folder/n).read_bytes(),compress_type=zipfile.ZIP_DEFLATED,compresslevel=9)
    return audit(dest)


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);sub=p.add_subparsers(dest='cmd',required=True)
    a=sub.add_parser('audit');a.add_argument('zip',type=Path)
    a=sub.add_parser('pack');a.add_argument('recording',type=Path);a.add_argument('zip',type=Path)
    a=p.parse_args();print(json.dumps(audit(a.zip) if a.cmd=='audit' else pack(a.recording,a.zip),indent=2))
