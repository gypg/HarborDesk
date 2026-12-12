"""在专属Job中原样运行主线账号原生函数，保留19控件与两外部关闭实测。"""
import argparse
import json
from pathlib import Path
import sys
import traceback

from config import HERE,NEW_SHA,product_identity,sha,write_json,need
from owned_controls import Run
import batch_check


def main(product,old,out):
    product_identity(product,old)
    out.mkdir(exist_ok=False)
    native={};result=dict(schema=1,kind='preview44_actual_account_entry_and_external_closes',passed=False,native=native)
    try:
        stage=out/'stage';stage.mkdir()
        with Run(out/'job',out/'profile',native,hard_seconds=180) as run:
            run.env.update(HARBOR_BATCH_STAGE_DIRECTORY=str(stage),PYTHONDONTWRITEBYTECODE='1',PYTHONIOENCODING='utf-8')
            output=run.capture(sys.executable,['-B','-X','utf8',str(HERE/'batch_check.py'),
                               '--exe',str(product/'HarborDock.exe')],timeout=170)
            need(output==[batch_check.PASS,''],'主线真实账号函数输出不符')
            run.finish()
        proof=json.loads((stage/'account-product-verified.json').read_bytes())
        need(proof['passed'] and proof['product_sha256']==NEW_SHA and proof['controls_per_close']==19
             and [r['mode'] for r in proof['external_closes']]==['wm-close','sc-close']
             and not proof['login_browser_requested'],'账号真实阶段回执不符')
        for row in proof['external_closes']:
            batch_check.lifecycle(row['lifecycle'],row['mode']=='sc-close')
            need(row['natural_exit'] and row['exit_code']==0 and not row['forced_termination'],
                 '账号关闭未自然退出')
        result.update(passed=True,product_sha256=NEW_SHA,account=proof,
            account_receipt_sha256=sha(stage/'account-product-verified.json'),login_browser_requested=False)
    except Exception as error:
        result.update(error=str(error),error_type=type(error).__name__)
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf8')
    write_json(out/'verified.json',result)
    print(json.dumps({k:v for k,v in result.items() if k not in ('native','account')},ensure_ascii=False),flush=True)
    return result['passed']


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('product','old43','out'):p.add_argument(name,type=Path)
    a=p.parse_args()
    raise SystemExit(0 if main(a.product.resolve(strict=True),a.old43.resolve(strict=True),a.out.resolve()) else 1)
