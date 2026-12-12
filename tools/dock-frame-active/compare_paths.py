"""保存旧私有桌面原始记录副本，逐项记录它与 active 路径的实际差异。"""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import shutil
import review
from source_utils import regular, sha, write


def describe(directory):
    directory=Path(directory)
    submissions,sd=review.read(directory/'submissions.jsonl')
    observer,wd=review.read(directory/'observer.jsonl')
    custody=json.loads((directory/'custody.json').read_bytes())
    if custody.get('submissions.jsonl_sha256')!=sd or custody.get('observer.jsonl_sha256')!=wd:
        raise ValueError('source_trace_digest_mismatch')
    ss=[r for r in submissions if r.get('kind')=='submission']
    frames=[r for r in observer if r.get('kind')=='frame']
    return dict(path=str(directory),started_at=custody.get('started_at'),
                binary_sha256=custody['exe_sha256'],observer_sha256=custody['observer_sha256'],
                header=review.unique(observer,'header'),binding=review.unique(observer,'binding'),
                apis=[r for r in observer if r.get('type')=='api'],
                failures=[r for r in observer if r.get('kind')=='failure'],
                submissions=len(ss),present_s_ok=sum(r.get('present_hr')==0 for r in ss),
                wgc_frames=len(frames),result=review.unique(observer,'result'),
                native_cleanup=review.unique(observer,'cleanup'),custody=custody,
                input_files_sha256={name:sha(directory/name) for name in ('submissions.jsonl','observer.jsonl','custody.json')})


def compare(private, active, output):
    private,active,output=map(regular,(private,active,output))
    if output.exists():raise ValueError('new_comparison_directory_required')
    old,new=describe(private),describe(active)
    if old['header'].get('private_non_input_desktop') is not True or new['header'].get('on_input_desktop') is not True:
        raise ValueError('private_active_identity_mismatch')
    current_review=review.review_directory(active)
    output.mkdir(parents=True)
    snapshot=output/'private-original-records'
    snapshot.mkdir()
    for name,digest in old['input_files_sha256'].items():
        shutil.copyfile(private/name,snapshot/name)
        if sha(snapshot/name)!=digest or sha(private/name)!=digest:raise ValueError('private_snapshot_changed')
    record=dict(schema=1,kind='recorded_private_vs_actual_active',private=old,active=new,
                active_review=current_review,
                common=['固定 .26 提交 876345d1','真实 HarborDesk.IndependentDock.Interactive HWND、D2D target、DXGI swapchain',
                        '860×144 客户区，相同动态框、静止框、nonce/token/CRC 线格式',
                        'NOACTIVATE + APPWINDOW、专属 Job、限定 HWND 的 WGC free-threaded 双缓冲池',
                        '36 次固定提交；attempt 29/30 使用同一 token'],
                differences=[
                    dict(item='桌面准入',private='新建且不激活的私有桌面',active='当前输入桌面；运行前、轮询、退出核对'),
                    dict(item='窗口位置',private='固定 [40,40,900,184]',active=new['binding'].get('width')),
                    dict(item='就绪时序',private='发布 HWND，等 go，再绘制第一帧',active='先在真实交换链提交 token 1，再发布 HWND、启动 WGC、等 go'),
                    dict(item='消息泵',private='提交间隔排空消息；启动及收尾等待只等事件',active='启动及收尾等待也处理本线程消息，WM_PAINT 只 ValidateRect'),
                    dict(item='几何门禁',private='读帧前后窗框和客户区',active='另核对 DPI、标记逐像素在 HRGN 内；读前后 HRGN 摘要不一致的帧拒收'),
                    dict(item='时间审阅',private='假设 WGC 时间戳不晚于接收 QPC',active='保留原时间戳及差值，WGC 流内单调；提交/接收顺序使用同机 QPC'),
                ],
                conclusion='已有私有桌面记录在 CreateForWindow 返回 0x80070057、WGC 0 帧；新的 active 入口返回 S_OK 并取得真实窗口帧。差异同时包含桌面、首帧和消息泵调整。',
                source_records_preserved=True)
    # 当前输入桌面窗口的位置由实际 HWND 元数据读取。
    active_rows,_=review.read(active/'observer.jsonl')
    record['differences'][1]['active']=review.unique(active_rows,'identity_details')['window_rect']
    write(output/'comparison.json',record)
    print(json.dumps(dict(output=str(output),private_frames=old['wgc_frames'],active_frames=new['wgc_frames'],
                          active_unique_tokens=current_review['unique_observed_tokens'],
                          ambiguous_frames=current_review['ambiguous_wgc_frames'],passed=current_review['measured']),ensure_ascii=False))
    return record


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--private-run-dir',type=Path,required=True)
    p.add_argument('--active-run-dir',type=Path,required=True)
    p.add_argument('--output-dir',type=Path,required=True)
    a=p.parse_args()
    compare(a.private_run_dir,a.active_run_dir,a.output_dir)
