**.29 私有桌面全仓 CI 已完成。** 2026-12-12 08:09:09 +08:00，原命令自然退出，退出码 0，耗时 71.126 秒。77/77 个 Cargo 顶层测试目标完成，**901 通过、0 失败、5 忽略**。

[最终运行回执](runs/workspace-cont-6/report.json)、[顶层计数核对](runs/workspace-cont-6/count-audit.json)、[stdout](runs/workspace-cont-6/stdout.log)、[stderr](runs/workspace-cont-6/stderr.log) 保存了实际结果。

901 项通过中包含 32 项新增的桌面登记保护测试。父测试还启动了一次 `revision_allocator_child_worker`，该子进程 1 项通过、14 项被过滤；其结果继承到 stdout，使旧汇总器得到 902 通过。`count-audit.json` 将顶层 901 与子进程 1 分开记录，顶层过滤数为 0。5 个 ignored 保持原样，名称和所属目标也在该文件中。

运行沿用 `F:\project\codex\rust桌面美化\GitHub\qa-next\almanac-tab-ci-1\source` 和现有 `target`，使用原命令：

```text
C:\Users\GYP\.cargo\bin\cargo.exe test --offline --locked --workspace --all-targets -j2
```

该轮登记桌面为 `HarborAlmanacQA-f560b5fbb5844772b5b22182fb9730b1`。输入桌面起止均为 `Default`，前台窗口起止句柄和 PID 一致，`Cargo.lock` 未变；退出后 Job 无存活进程，桌面句柄关闭，隔离配置已删除。具体环境变量、命令、PID、时间和日志哈希均在最终回执中。

同一轮全仓中的相关目标结果如下：

| 目标 | 通过 | 失败 | 忽略 |
|---|---:|---:|---:|
| 黄历 | 17 | 0 | 0 |
| 日历 | 69 | 0 | 0 |
| 控制中心单元测试 | 26 | 0 | 0 |
| visual_api | 7 | 0 | 1 |
| 桌面歌词窗口 | 6 | 0 | 0 |
| 音乐面板 | 22 | 0 | 0 |
| 子任务窗口 | 15 | 0 | 0 |
| 壁纸面板 | 13 | 0 | 0 |

`visual_api` 的原有 3 项全部通过，另有 4 项登记保护测试；原有手工预览夹具仍为 ignored。

**原失败与逐项修复。** Euclid 的 [原始根因记录](origin/root-cause.json) 将黄历故障定位在 Tab 遍历断言完成后的 `DestroyWindow`，等待链经过 `CtfImmLastEnabledWndDestroy`、`CtfImeDestroyThreadMgr`、`UninitLocalMsCtfMonitor` 和 COM 等待。前 3 份补丁延续了其黄历、日历和控制中心修复。

本轮首先按接续时源码复跑，再逐个处理新暴露的阻塞。各轮退出和原生栈独立保留：

| 本轮原命令复跑 | 当轮结果与阻塞 | 原生栈 | 对应补丁 |
|---|---|---|---|
| workspace-cont-1 | 已完成汇总 229 通过；visual_api 截图在销毁窗口时等待，240 秒后终止自有 Job | [首次栈](runs/workspace-cont-1/diagnostics-3.json)、[持续等待复采](runs/workspace-cont-1/diagnostics-secondary.json) | 004 |
| workspace-cont-2 | 已完成汇总 496 通过、4 忽略；歌词窗口 Drop 卡在同一 IME 等待 | [栈](runs/workspace-cont-2/diagnostics-8.json) | 005 |
| workspace-cont-3 | 已完成汇总 502 通过、4 忽略；音乐面板自检关闭窗口时等待 | [栈](runs/workspace-cont-3/diagnostics-7.json) | 006 |
| workspace-cont-4 | 已完成汇总 621 通过、5 忽略；子任务自检最终销毁窗口时等待 | [栈](runs/workspace-cont-4/diagnostics-8.json) | 007 |
| workspace-cont-5 | 顶层已完成 787 通过、5 忽略，原始汇总含子进程为 788；壁纸面板关闭隐藏窗口时等待 | [栈](runs/workspace-cont-5/diagnostics-10.json) | 008 |
| workspace-cont-6 | 顶层 901 通过、0 失败、5 忽略，77/77 目标完成，自然退出 | [最终回执](runs/workspace-cont-6/report.json) | 全部 8 份 |

上述 5 次本轮阻塞均有实际 MSCTF/COM 销毁栈，终止仅作用于该轮自有 Job。`visual_api` 的普通库构建接不到单元测试的 `#[cfg(test)]` 保护，因此在集成测试入口独立登记测试线程。歌词、音乐和壁纸的保护接在测试入口；子任务含会聚焦的原生 EDIT，沿用日历做法，在首次合成焦点操作前隔离控件输入上下文。

历史尝试也原样保留：`baseline-workspace` 是构建阶段超时，`fixed-filter-2` 是缺少 `Win32_Globalization` 的编译错误，`control-center-fixed` 是普通 IME 上下文预期被隔离范围覆盖而产生的 25 通过、1 失败。Euclid 后续修正了截图与普通夹具的分支，当前全部原有断言保留。详见 [历史尝试说明](origin/attempt-notes.json)、[全部运行索引](run-index.json) 及各轮原日志。

`music-panel-thread-prepare-1` 单独运行 22 项通过、退出码 0、自然退出，但前台起止值变化，因而该轮旧式 runner 总判定为 false；此观察与断言失败分列。最终全仓的前台起止核对通过。

**参考源码。** 每个新阻塞均先对照 01 Lume 和 02 GlassBoard 的具体实现。Lume 的日历/子步骤使用原生 EDIT、焦点围栏及所属线程销毁；音乐控件有明确的 Hide/Disable 清理；壁纸页由 WebView 窗口承载。GlassBoard 对应功能使用 WPF、Dispatcher 和所属窗口生命周期；其待办是平面列表，没有对应独立子任务编辑器。两者均没有相同的 Rust libtest 私有桌面登记保护，因此用捕获到的原生栈做最小实验，并用原问题复验。

[参考源码摘录、行号及 SHA256](origin/references-continuation.json)、[子任务对照](origin/references-subtasks.json)、[壁纸对照](origin/references-wallpaper.json) 保存了本轮读取依据；Euclid 的参考记录保存在 `origin/references*.json`。

**补丁交付。** 8 份补丁以精确 `.29` 源码 ZIP 为输入，按序应用。涉及 16 个既有文件及 7 个新增测试模块，共 23 个文件。004 复用 003 的登记模块。

| 顺序 | 补丁 | 内容 |
|---|---|---|
| 001 | [almanac-private-ime](patches/001-almanac-private-ime.patch) | Euclid 黄历测试线程和控件隔离 |
| 002 | [calendar-private-ime](patches/002-calendar-private-ime.patch) | Euclid 日历原生自检隔离 |
| 003 | [control-center-private-ime](patches/003-control-center-private-ime.patch) | Euclid 控制中心测试夹具隔离，保留普通 IME 检查 |
| 004 | [visual-api-test-thread](patches/004-visual-api-test-thread.patch) | 集成测试线程登记 |
| 005 | [lyrics-window-test-thread](patches/005-lyrics-window-test-thread.patch) | 歌词窗口测试入口登记 |
| 006 | [music-panel-test-thread](patches/006-music-panel-test-thread.patch) | 音乐面板测试入口登记 |
| 007 | [subtasks-private-ime](patches/007-subtasks-private-ime.patch) | 子任务测试线程及 EDIT 上下文隔离 |
| 008 | [wallpaper-panel-test-thread](patches/008-wallpaper-panel-test-thread.patch) | 壁纸面板测试入口登记 |

[patch-spec.json](patch-spec.json) 记录每份补丁及每个文件的前后 SHA256，`files/` 提供精确字节载荷。[source-stages.json](source-stages.json) 记录本轮各次运行对应的补丁前缀及源码哈希集合。原始归档 SHA256 为 `c76a1ee43ddf67cebebdc3e37ca749562e4254b9b1f8c1d7d70dcca21fe98945`。

八份补丁已逐一 `git apply --check` 和实际应用，16 个检查/应用命令全部成功；随后逐文件核对，并测试了 `replay.py` 的精确字节应用。两条重放路径都得到相同的 804 文件源码集合。源码级重放使用独立验证夹具，CI 继续使用原来的 Euclid 副本与构建目录。见 [重放回执](validation/report.json)、[Git 命令及输出](validation/git-apply-log.json)、[字节重放回执](validation/payload-applied-verify.json) 和 [现有副本核对](validation/live-source-verify.json)。

[断言核对](assertion-audit.json) 确认改动文件内 116 个原有完整 assert 调用的操作数与顺序保留，其余 781 个基线文件由完整哈希证明未变。[保留核对](preservation-audit.json) 确认 70 个既有非源码文件，包括旧回执和冻结基线，无哈希变化。W 中的产品文件没有应用这些补丁，也没有执行 git add/commit。

**复验现有副本。** 以下 PowerShell 命令验证交付哈希，并在同一现有副本、隔离配置、专用未激活桌面下重跑原命令；新 label 保留旧回执。

```powershell
$B = 'C:\Users\GYP\.codex\worktrees\harbor-night9\HarborDesk\tools\almanac-tab-qa\final-20261212-0810'
$R = 'F:\project\codex\rust桌面美化\GitHub\qa-next\almanac-tab-ci-1'
python -B -X utf8 "$B\verify_bundle.py"
python -B -X utf8 "$B\replay.py" --source "$R\source" --verify
$Label = 'verify-' + (Get-Date -Format 'yyyyMMdd-HHmmss')
python -B -X utf8 "$B\runner\run_verified.py" --root $R --label $Label --register --timeout 600 --probe-after 14 --known-hang-seconds 20 -- 'C:\Users\GYP\.cargo\bin\cargo.exe' test --offline --locked --workspace --all-targets -j2
python -B -X utf8 "$B\runner\audit_counts.py" --run "$R\$Label" --receipt "$R\$Label\count-audit.json"
```

如需从精确 `.29` 归档重新核对补丁，以下命令创建新的源码审阅目录，校验输入、应用载荷并核对结果：

```powershell
$Review = Join-Path "$R\continuation-20261212-0742" ('review-source-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
New-Item -ItemType Directory -Path $Review -ErrorAction Stop | Out-Null
Expand-Archive -LiteralPath 'F:\project\codex\rust桌面美化\GitHub\qa-next\theme29-development-1\preserved-rounds-1\aea80458\source.zip' -DestinationPath $Review
python -B -X utf8 "$B\replay.py" --source $Review
python -B -X utf8 "$B\replay.py" --source $Review --apply
python -B -X utf8 "$B\replay.py" --source $Review --verify
```

[工具链记录](toolchain.json) 保存 Cargo/Rust 1.99.1、Windows MSVC host 和 Python 版本。[77 个实测 EXE 的 SHA256](validation/tested-binaries-final.json) 绑定最终构建产物；[计数器测试](validation/counter-tests.log) 为 4/4 通过。
