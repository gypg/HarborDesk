# .34 任务栏入口配对验收

直接运行两个已有 EXE；依赖为 Windows x64、Python 3.10+ 标准库。驱动及私有桌面支持都在本目录，不依赖仓库其他 QA 脚本，不触发构建。

在仓库根目录运行一条命令：

```powershell
python -B -X utf8 .\tools\taskbar34-qa\driver.py "$new" "$old" "$new_output" --expected-new "HarborDesk Dock 0.6.0-preview.34+taskbar-entry.2" --expected-new-sha256 "$new_sha256"
```

`new`、`old` 是两枚输入 EXE；`new_output` 必须是尚不存在、父目录已存在的路径。三个位置参数保持兼容，`--expected-new` 与 `--expected-new-sha256` 用于明确绑定候选。未传版本时，默认严格要求 `HarborDesk Dock 0.6.0-preview.34+taskbar-entry.1`。旧件版本始终严格要求 `HarborDesk Dock 0.6.0-preview.33`；默认 SHA-256 仍绑定本次已验收旧件 `ee9b8b6f1b16c908047230d7da000b361a8399df70bb59dc98363dde1a2379a1`。

外部读者从公开可移植 `.33` 源码自行构建时，追加 `--expected-old-sha256 "$old_sha256"` 明确绑定自己的旧件。两个 SHA 参数均要求恰好 64 个十六进制字符，接受大小写并统一记为小写。旧件 SHA 参数只选择预期文件身份，原有 `.33` 版本、菜单、窗口和数据保护断言继续执行。

SHA 绑定在启动任何输入 EXE 前检查；版本检查使用私有桌面中的真实 `--version`。身份场景失败后，面板场景不启动。所有证据通过独占创建保存，旧输出目录和旧回执不能覆盖。

## 最终 canonical .34 复跑

将 `$canonical34`、`$portable33` 设为两个输入 EXE 路径，`$canonical34_sha256` 设为主线确认的最终新件 SHA，`$new_output` 设为尚不存在的输出目录。使用默认已验收 `.33` 时，从仓库根运行：

```powershell
python -B -X utf8 .\tools\taskbar34-qa\driver.py "$canonical34" "$portable33" "$new_output" --expected-new "HarborDesk Dock 0.6.0-preview.34" --expected-new-sha256 "$canonical34_sha256"
```

外部读者绑定自己构建的一对 EXE，使用这一条命令：

```powershell
python -B -X utf8 .\tools\taskbar34-qa\driver.py "$canonical34" "$portable33" "$new_output" --expected-new "HarborDesk Dock 0.6.0-preview.34" --expected-new-sha256 "$canonical34_sha256" --expected-old-sha256 "$portable33_sha256"
```

该命令执行同一套四个顶层场景和三组完整往返。已验收的 entry.2 使用首条入口版命令及其精确版本和 SHA。

## 实际验收

三个隔离配置分别进行 `.33 → .34 → .33 → .34`：

- 空配置。
- 原 `.33` 的 `--theme light-blue` 真实生成的主题数据、有效的旧图标空记录、未知形状记录及其他字节哨兵。
- 版本 999 的未来图标、任务栏、壁纸记录和其他未知数据。

每轮都打开实际 `--windowed` Dock，展开真实面板菜单，用发给自有 Dock HWND 的方向键和 Enter 选择项目。`.33` 必须没有 176，`.34` 的 176 必须是启用的「任务栏」。除 176 外，菜单与首轮原 `.33` 完全一致。175 的真实图标面板必须与原 `.33` 的标题、控件、文案、布局和状态完全一致。

每个 `.34` Dock 两次选择 176。每次都核对独立 PID、父 PID、Job 归属、进程映像与输入 EXE 是同一个文件，以及进程命令行恰为该 EXE 加 `--taskbar`。任务栏类名严格要求 `HarborDesk.TaskbarPreview.Development.v1`，标题严格要求 `HarborDock · 任务栏`，控件严格要求 7601–7608、可见且在窗口客户区内。私有桌面上预览、还原必须禁用，刷新、关闭可用。

任务栏窗口分别用真实关闭按钮、Esc 和 `WM_CLOSE` 关闭，等待子进程退出 0，确认 Dock 仍在。随后实际关闭 Dock，检查整个 Job 为空。退出不是通过杀进程实现；错误收尾仍有残留时，Job 强制清理单列为失败证据。

每轮后比较所有既有测试配置文件的 SHA-256、大小、mtime 和文件 ID。唯一允许新建的是原 `.33` 图标模块本就创建的 `desktop-icons.instance.lock`。任何既有文件变化或消失都失败。

## 桌面与环境

每个会话创建专用、从未激活的 Win32 桌面；进程先挂起创建、加入自有 kill-on-close Job，再恢复执行。驱动枚举该桌面的窗口，并在每次消息前核对窗口 PID、Job 和线程桌面。它不调用 `SwitchDesktop`、全局键鼠输入或真实任务栏 setter。

`LOCALAPPDATA`、`APPDATA`、`PROGRAMDATA`、`TEMP`、`TMP` 五个目录均在新输出下。继承的 Harbor QA 端口和产品覆盖变量先清除，再创建显式 Unicode 环境块。驱动只操作刷新和关闭；入口版源码的默认路径为 `native::run(None, None)`，其真实系统适配器只有 `ABM_GETSTATE`。源码核对证据与实际面板禁用状态分别记录。

## 回执与故障定位

- `receipt.json`：完整本机证据，包括场景、原生窗口、进程归属、消息耗时、配置指纹和自然退出。
- `public-receipt.json`：去掉路径、PID、HWND 和原生栈的最小回执，适合审查。
- 两份回执均记录 `expected_new_sha256` / `new_sha256`、`expected_old_sha256` / `old_sha256`，分别保留预期绑定与实测值。未传新件 SHA 时其预期字段为 `null`。`summarize.py` 仍可读取旧回执，旧回执缺少的预期旧 SHA 字段输出为 `null`，保留其实测值。
- `*.failure.txt`、进程标准输出及标准错误：保留在指定的新输出目录。
- 本目录 `receipts/`：本次已完成运行的脱敏回执和来源核对。

顶层为身份、空配置、旧数据、未来数据四个场景。标题不符仍保留失败断言，同时完成三组完整往返与自然退出，避免一处标题问题掩盖独立结果。退出码只有所有场景通过才为 0。

驱动自测及标题根因最小实验：

```powershell
python -B -X utf8 .\tools\taskbar34-qa\self_test.py "$new_selftest_output"
```

该实验在自有私有桌面创建两个普通窗口，分别比较 `WM_NCCREATE` 直接返回 1 和调用 `DefWindowProcW` 的标题结果。它不修改产品。来源及具体参考差异见 [references.md](references.md)。
