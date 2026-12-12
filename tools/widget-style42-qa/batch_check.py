"""Run actual product material/lifecycle checks with all evidence outside source."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

PASS='PASS widget-style42: calendar/countdown material matrices, 16 queued closes and 36 GDI readbacks'
EXPECTED=[
    'calendar42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed',
    'countdown42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed',
    'PASS widget-style42 native matrices and lifecycle',
]
HEADER=b'P6\n192 128\n255\n'

def require(condition,message):
    if not condition:
        raise AssertionError(message)

def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def output_directory(stage,source):
    stage,source=Path(stage),Path(source)
    require(stage.is_absolute() and stage.is_dir(),'Existing absolute external stage required')
    require(not stage.resolve().is_relative_to(source.resolve()),'QA output must not enter frozen source')
    return stage.resolve()

def readbacks(directory):
    paths=sorted(Path(directory).glob('*.ppm'))
    require(len(paths)==36,'Exactly 36 actual GDI readbacks required')
    groups={}
    rows=[]
    for path in paths:
        raw=path.read_bytes()
        require(raw.startswith(HEADER) and len(raw)==len(HEADER)+192*128*3,'Invalid native PPM shape')
        label,material=path.stem.rsplit('-material-',1)
        require(material in ('0','1','2','3'),'Unexpected material slot')
        groups.setdefault(label,set()).add(material)
        rows.append({'name':path.name,'bytes':len(raw),'sha256':sha(path)})
    require(len(groups)==9 and all(v=={'0','1','2','3'} for v in groups.values()),'Nine complete four-material groups required')
    return rows

def main(exe):
    source=Path(__file__).resolve().parents[2]
    stage=output_directory(os.environ['HARBOR_BATCH_STAGE_DIRECTORY'],source)
    exe=Path(exe).resolve(strict=True)
    before=sha(exe)
    images=stage/'material-readback'
    require(not images.exists(),'Fresh native readback output required')
    env=dict(os.environ,HARBOR_STYLE42_OUTPUT=str(images))
    started=time.monotonic()
    result=subprocess.run([str(exe),'--widget-style-check'],env=env,cwd=source,
        stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=540,creationflags=0x08000000)
    for name,data in [('native-product.stdout.log',result.stdout),('native-product.stderr.log',result.stderr)]:
        with (stage/name).open('xb') as stream:
            stream.write(data)
    require(result.returncode==0,'Native product failed; original child logs retained')
    require(result.stdout.decode('utf-8').splitlines()==EXPECTED,'Native matrix/close output changed')
    rows=readbacks(images)
    require(sha(exe)==before,'Product executable changed during native check')
    proof={'schema':1,'passed':True,'kind':'actual_cumulative_style42_product_readbacks',
        'product_sha256':before,'command':[str(exe),'--widget-style-check'],
        'material_groups':9,'material_readbacks':rows,'queued_close_cases':16,
        'exit_code':result.returncode,'stdout_sha256':sha(stage/'native-product.stdout.log'),
        'stderr_sha256':sha(stage/'native-product.stderr.log'),
        'elapsed_seconds':round(time.monotonic()-started,3),'output_outside_source':True}
    with (stage/'native-product-verified.json').open('x',encoding='utf-8',newline='\n') as stream:
        json.dump(proof,stream,ensure_ascii=False,indent=2)
        stream.write('\n')
    print(PASS)

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe',required=True,type=Path)
    main(parser.parse_args().exe)
