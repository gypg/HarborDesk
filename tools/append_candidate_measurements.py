"""Append measured Dock cadence and clean test counts from a candidate's recorded evidence to its guide."""

import argparse
import json
from pathlib import Path

from record_native_candidate import ROOT, replace


def append(number):
    page = ROOT / "docs" / f"preview-{number}.md"
    proof = json.loads((ROOT / "docs/validation" / f"preview-{number}.json").read_bytes())
    assert proof["version"] == f"HarborDesk Dock 0.6.0-preview.{number}" and proof["clean_source_binary_identical"]
    marker = "## 冻结 EXE 的贴边 Dock 画面测量"
    body = page.read_text(encoding="utf8").split("\n" + marker, 1)[0].rstrip()
    tests = proof["workspace_tests"]
    lines = [body, "", marker, "", f"Win10 {proof['os_tested']['build']}，单屏 60 Hz；十项满载，液态材质。观察器统计桌面合成后可见的变化。100% 和 150% 是窗内布局比例。",
             "", "| 测量批次 | 布局 | 次数 | 每秒可见变化中位数 | 最高 P95 | 超过 25 ms 的间隔 | 静止变化 |", "|---|---:|---:|---:|---:|---:|---:|"]
    for group in proof["visible_dock"]:
        for percent, stats in group["per_layout"].items():
            lines.append(f"| `{group['label']}` | {percent}% | {stats['measured_runs']} | {stats['cadence_median']:.2f} | {stats['largest_p95_ms']:.3f} ms | {stats['intervals_above_25_ms']} | {stats['idle_changes']} |")
    lines += ["", f"产品提交 `{proof['product_source_commit'][:8]}` 从空构建目录离线复建，EXE 的 SHA-256 与冻结件相同；全仓测试 **{tests['passed']} 通过、{tests['failed']} 失败、{tests['ignored']} 忽略**。", ""]
    replace(page, "\n".join(lines).encode("utf8"))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("preview", type=int)
    append(p.parse_args().preview)
