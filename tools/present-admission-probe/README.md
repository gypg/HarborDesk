# 测量 Present 入队压力

同一个诊断 EXE 比较原始 `Present(0, 0)` 和 `DXGI_PRESENT_DO_NOT_WAIT`。只有非阻塞调用返回 `DXGI_ERROR_WAS_STILL_DRAWING` 时，才在原缓冲上阻塞提交一次；其他状态原样交还调用方。程序不重绘、不跳帧，保留原来的运动参数、帧时钟和两缓冲交换链。源码只在工作树外的新目录生成，冻结产品保持原样。

在开发工作树的 PowerShell 运行。`$frozen` 是包含 `.26` 的 `HarborDock.exe`、`freeze.json` 和 `source/` 的冻结目录；`$helpers` 是保留原版 `HarborPresentProbe.exe` 的目录。每个实验用全新的输出目录，先将物理屏交给这一个测试。

```powershell
$out = Join-Path $env:TEMP ('Harbor-Present-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 -m unittest discover -s tools/present-admission-probe -p test_admission.py -v
python -B -X utf8 tools/present-admission-probe/build_admission.py "$frozen\HarborDock.exe" "$out\build"
python -B -X utf8 tools/present-admission-probe/capture_admission.py "$out\build" $helpers $frozen "$out\observed"
```

构建从原提交和固定 R2 补丁开始；`--version` 标识为 `PRESENT-ADMISSION-PROBE … NOT-FOR-DISTRIBUTION`。正反测试覆盖首次成功、队列满后成功/失败、错误不重试及跨 ticket/缺段。固定顺序为原始 100% → 探测 100% → 探测 150% → 原始 150%，每项一次。每轮使用独立配置、同一个 60 Hz 显示器和十项满载液态 Dock，不移动鼠标或切换桌面。

读回逐次配对尝试、返回码与同一张 ticket 的 `Present`，再核对原始像素 CSV、原始 `present.csv`、正常退出和配置清理。`result.json` 中 `complete` 表示观测完整；可见画面原门槛在各行 `original_gates` 中。没有 `WAS_STILL_DRAWING` 只说明这些调用没有报告队列压力，不能据此推断其他负载下的状态。
