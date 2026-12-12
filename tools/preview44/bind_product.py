"""收到主线通过通知后，核验并绑定最终 .44-3；绑定失败不生成身份。"""
import argparse
from pathlib import Path
from config import HERE, MANIFEST_SHA, SOURCE_TREE, OLD_SHA, verify_inputs, sha, write_json, need


def main(product, old, manifest, mainline_notice):
    need(bool(mainline_notice.strip()),'需要本会话主线通过消息的原文摘录')
    proof=verify_inputs(product,old,manifest)
    value=dict(schema=1,product=str(product),old=str(old),manifest=str(manifest),
        mainline_passed_notice_received=True,mainline_notice=mainline_notice,
        exe_sha256=proof['exe_sha256'],old_sha256=OLD_SHA,source_tree=SOURCE_TREE,
        manifest_sha256=MANIFEST_SHA,verified_sha256=sha(product/'verified.json'))
    write_json(HERE/'identity.json',value)
    print('已绑定最终 product44-3：'+proof['exe_sha256'])


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for key in ('product','old43','manifest'):p.add_argument(key,type=Path)
    p.add_argument('--mainline-notice',required=True)
    a=p.parse_args()
    main(a.product.resolve(strict=True),a.old43.resolve(strict=True),a.manifest.resolve(strict=True),a.mainline_notice)
