# .25 公开原生证据

主线在 28 项原生套件完成后调用：

```python
from pathlib import Path
from preview25_evidence import summarize

public = summarize(exe_sha, previous_sha, Path(ui_directory))
```

`exe_sha`、`previous_sha` 为候选 .25 与回退 .24 的 64 位小写 SHA-256，必须不同。`ui_directory` 中需要 `summary.json`、`performance_panel.json`、`music_lyrics.json`、`appearance.json` 和 `edge_history.json`。函数只读；失败抛出 `EvidenceError(ValueError)`，消息为固定原因码。旧版公开证明及其生成逻辑保留。

汇总器核对完整套件的 28 项正常退出与通过状态，并逐份检查同一对哈希和确切 `0.6.0-preview.25 / .24` 版本：

- 性能：12 条原生断言、自检退出码、三次自然采样及隐藏/最小化暂停时长。
- 歌词：显式 `--previous-has-lyrics --previous-preview 24` 所产生的通用回执，包含旧版 5813、空态、窗口生命周期、队列与媒体保留。
- 外观：当前上游参数是 `--previous-has-appearance`。要求 25 个真实场景，旧版有保存能力；校验新版保存后旧版读取、旧版改存后新版读取，以及未来/损坏文件在两版中的只读行为。
- Edge：确切新旧菜单文案、启用状态和排列，以及绑定 profile 参数经操作系统核对的接收器交接。新版目标为 `about:blank`，回退版目标为 `edge://history/`。

输出从固定字段重建；原始路径、PID、HWND、文件标识、时间戳和诊断文本留在本地报告。`browser_verification` 单列实际浏览器证据状态：原生套件使用 argv 接收器，因此该项标为 `not_tested_by_native_suite`，历史页操作与关闭标签恢复均为 false。主线可在另一份实际浏览器验收完成后附上对应证据。

参考实现已对照：

- 01 Lume 的 `native-rebuild/platform/windows/performance/performance_monitor.cpp`：约一秒采样，隐藏时等待并释放共享采样器；`tests/unit/performance_metrics_test.cpp` 检查首次 CPU 基线及首次物理内存读数；`tests/unit/performance_session_test.cpp` 检查原生关闭停止采样、保存失败回退及坏文件只读恢复。
- 02 GlassBoard 的 `src/GlassBoard/DockWindow.cs`：可见状态改变时撤销指针交互，缩放结束解除 Rendering 回调；`MusicEngine.cs` 与 `IslandLyrics.cs` 将非自动播放恢复、歌词重置及当前曲目结果检查分开。此次查阅的 02 模块没有对应的独立系统 CPU/物理内存面板验收，性能门槛按 HarborDesk 实际公开脚本核定。

离线正反回归：

```powershell
python -B -X utf8 tools/test_preview25_evidence.py
```
