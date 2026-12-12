# 本次配对结果

入口 `.2` 与指定 `.33` 真实 EXE 配对通过。正式结果为身份、空配置、旧数据、未来记录四个顶层场景 `4/4`，三组 `.33 → .34 → .33 → .34` 完成，耗时 `30.016` 秒。最小脱敏回执为 [receipts/final-acceptance.json](receipts/final-acceptance.json)。

| 输入 | 版本 | SHA-256 |
| --- | --- | --- |
| 旧版 | `HarborDesk Dock 0.6.0-preview.33` | `ee9b8b6f1b16c908047230d7da000b361a8399df70bb59dc98363dde1a2379a1` |
| 初版 | `HarborDesk Dock 0.6.0-preview.34+taskbar-entry.1` | `e7b33e60ef756ad6b84ae86ba090ebcc9c1ceedfc0bd9a2dd17478b12147d84e` |
| 最终 | `HarborDesk Dock 0.6.0-preview.34+taskbar-entry.2` | `0cd6ef7639d8c0c55bb3397c058462dc52774f5ec59dea5b737e33d6c7925070` |

## 已验收的行为

- 12 次真实 Dock 菜单中，`.33` 不含 176，`.34` 的 176 label 为「任务栏」；其余菜单与原 `.33` 相同。
- 12 次真实 175 面板，其标题、文案、控件、客户区布局、按钮状态与首轮原 `.33` 一致。
- 12 次真实 176 面板均派发为同 EXE 的独立 `--taskbar` 子进程；映像路径、父 PID、命令行和自有 Job 归属全部核对。
- 12 次严格标题检查均得到 `HarborDock · 任务栏`；类名和 7601–7608 控件符合契约。私有桌面预览、还原禁用，刷新与关闭可用。
- 12 个 Dock、12 个图标面板、12 个任务栏面板，以及 5 个身份/主题 CLI 进程，合计 `41/41` 自然退出 0；强制清理 0，所有 Job 退出前为空。
- 三组配置共 16 个既有文件保留 SHA-256、大小、mtime 和文件 ID。包含原 `.33` 实际生成的主题文件、旧图标记录及未知未来记录。唯一新增文件为图标模块原有的 instance lock。
- 输入桌面始终未变化，所有桌面及进程句柄关闭成功；消息超时 0。两个输入 EXE 在验收前后哈希一致。

## 原失败保留

`.1` 的完整配对为顶层 `1/4`：身份通过，三组场景均因空标题失败，12 个任务栏窗口的实际标题都是空字符串。除此之外，三组完整往返、菜单派发、数据保护及 `41/41` 自然退出已完成。脱敏原回执为 [receipts/entry1-e7b33e60.json](receipts/entry1-e7b33e60.json)。

此前首次正式轮在标题断言处提前结束，错误收尾由自有 Job 清理；该轮不用于证明自然退出。随后将标题失败收集到场景末尾，保留同一个严格标题条件，完成全部往返；最终 `.2` 沿用该断言通过。

根因是 `WM_NCCREATE` 设置 userdata 后直接 `return 1`，跳过默认过程的标题初始化。独立私有桌面实验复现该差异，驱动自测 `5/5` 通过，见 [receipts/driver-selftest.json](receipts/driver-selftest.json)。`.2` 相对 `.1` 的 865 文件源码只有两处版本文字及一个默认过程返回表达式变化，见 [receipts/entry2-source-delta.json](receipts/entry2-source-delta.json)。产品改动由主线完成。

## 本机证据位置

下列目录名相对于操作者指定的 N：

| 目录 | 内容 |
| --- | --- |
| `taskbar34-qa-baseline-1` | QA 支持抽取缺少 `hashlib` 导入的首次失败，产品未启动 |
| `taskbar34-qa-baseline-2` | 原 `.33` 三场景准备 `3/3` |
| `taskbar34-qa-pair-1` | `.1` 标题断言提前结束的原轮 |
| `taskbar34-qa-title-diagnostic-1` | `WM_GETTEXT` / `GetWindowTextW` 双路标题诊断及关闭自然退出 |
| `taskbar34-qa-pair-2` | `.1` 完整三组往返，保留标题红项 |
| `taskbar34-qa-pair-3` | `.2` 最终完整三场景，`4/4`、`41/41` |
| `taskbar34-qa-selftest-2` | 驱动自测与私有桌面标题最小实验 |
| `taskbar34-qa-source-review-1` | `.1/.2` 865 文件源码差异 |

原始本机日志、路径、PID、HWND 和堆栈只在 N。可提交文件以本目录 `SUBMIT-FILES.txt` 为准；QA 未执行暂存或提交。
