# .41 性能累计发布载体

输入固定为 `product41-1` 的 943 文件源码和 HarborDock.exe，回退固定为 `product40-1/HarborDock.exe`。发布载体与 QA 只写独占副本及 `Q/d41` 下新目录。`prepare_input.py`、`native_check.py` 保留主线原字节。

## 试用入口

完整解压 `HarborDock-preview41-40-trial.zip` 后运行：

| 文件 | 行为 |
| --- | --- |
| `Start-41.cmd` | 启动 .41 Dock |
| `Rollback-40.cmd` | 启动 .40 Dock |
| `Performance-41.cmd` | 直接打开 .41 性能面板 |
| `Performance-Check-41.cmd` | CPU/内存/GPU/网络控件、共享采样及暂停恢复隐藏自检 |
| `Version-41.cmd`、`Version-40.cmd` | 读取实际二进制版本 |
| `Clock/Organizer/Calendar/Capture/Countdown/Taskbar-41.cmd` | 对应组件入口；各有 `-Check-41.cmd` 和 .40 配对入口 |

默认宿主为 Windows PowerShell 5.1。设置当前命令进程的 `HARBOR_TRIAL_HOST=pwsh` 可选 PowerShell 7。启动器逐次核对选中 EXE 的 SHA256、拒绝 reparse 路径，并在使用期间持有文件只读锁。中文、`[]`、`&` 路径通过环境变量传递；CMD 的引导命令使用 UTF-16 EncodedCommand，先初始化 UTF-8 输出再读取路径。

配置写入解压目录的 `profile`。图标收纳使用显式选择的目录，例如：

```powershell
.\Start-Trial.ps1 -Version 41 -Organizer -CollectionsDirectory 'F:\自有目录 [] &'
```

关闭组件和 Dock 后使用回退入口；再次运行 `Start-41.cmd` 返回 .41。已有时钟/收纳状态及相邻文件保持。

## 真实验证与复现

`config.py` 固定产品哈希、943 文件 tree、路由及实际检查输出。以下命令在本目录所在仓库根运行；`Q` 为 `GitHub/qa-next/resume-ci34-24cdbac3` 的绝对路径。每个输出目录必须是新的短目录。

```powershell
python -B tools/preview41/pair.py "$Q/product41-1" "$Q/product40-1/HarborDock.exe" "$Q/d41/new-pair"
python -B tools/preview41/package.py "$Q/product41-1" "$Q/product40-1/HarborDock.exe" "$Q/d41/new-package"
python -B tools/preview41/verify_gui.py "$Q/d41/new-package/HarborDock-preview41-40-trial.zip" "$Q/product41-1" "$Q/product40-1/HarborDock.exe" "$Q/d41/new-gui"
python -B -m unittest discover -s tools/preview41 -p test_package.py -v
```

`run_stage.py --timeout N [--native-stage] NEW_OUTPUT -- EXE ARGS...` 为阶段增加独占非输入 Desktop、kill-on-close Job、有界进程等待和文件输出；成功要求自然退出、关闭 Job 前活动进程为 0、句柄成功关闭及输入 Desktop 保持。失败尝试保留。预期篡改拒收 exit=1 逐项记录允许码；它不等同于强制回收。检查上限为300秒，读取两条输出流各限5秒；已观察旧Clock隐藏检查耗时约175秒。

原生设备入口为冻结 `.41` 的 `tools/performance41-qa/batch_check.py --exe performance-panel-self-check.exe`，通过 `--native-stage` 注入外部 `HARBOR_BATCH_STAGE_DIRECTORY`。旧 worker `run_native_checks.py` 的 main 会向自身目录写入，因此本批仅由 batch_check 导入其验证函数。

`pair.py` 实际执行 5 组 40→41→40→41，覆盖空/已有配置、隐藏/最小化、恢复、关闭再开、关闭子面板后 Dock 存活；保护时钟、收纳及用户哨兵。`package.py` 每宿主执行新旧各 8 个直接检查和 8 个 CMD 检查、64 个篡改拒收。`verify_gui.py` 从 ZIP 实际提取并运行 4 次 CMD，核对 outer PS→cmd→inner PS→EXE 的路径、父 PID、参数、Job 归属和自然退出。

源码 ZIP 固定 943 个成员，不混入新发布工具。旁置 `rebuild-preview41.py` 为独立标准库脚本：

```powershell
python -B rebuild-preview41.py HarborDock-preview41-development-source.zip NEW_OUTPUT --source-only
```

该模式实际核对 ZIP 字节/大小、每个路径及完整 tree，只提取源码。本批已实际执行 source-only。省略参数将使用离线 Cargo、Rust 自带 LLD、`-j2`/2 测试线程构建及全仓验证；该入口供后续独立重建，本批复用主线已核实的 1173/97、doc3/55 和性能21回执。

## 封存输出

`record_delivery.py` 将已通过阶段的真实计数、输入及各原始日志 SHA256 写到新的交付目录，输出 `whitelist.json`、`source_hashes.json`、`raw-evidence-hashes.json`、`worker-verified.json` 和仅白名单文件的集成 ZIP。`source_hashes.json` 同时列出主线两文件的保留证明，集成白名单不含它们。全部 943 个基线文件必须原字节保持。

双宿主复验中，PS7 对调用运算符的路径按字面处理；PS5.1 需要 `WildcardPattern.Escape`，启动器按宿主版本分支。`k6` 的 PS5.1 已实际完成97进程/全部检查，最终审计因精确 PowerShell 模块缓存路径失败；`resume_package.py` 逐条读回核对原始命令/退出码/stdout/stderr并核对43个成员，再运行剩余PS7宿主。原失败回执保留，缓存仅放行 `Microsoft/Windows/PowerShell/ModuleAnalysisCache`。GUI的4次父链和16个自然退出已在 `g4/h4` 取得最终成功回执。

共享采样源为进程内。灵动岛/频谱生产消费者接入、跨进程共享及真实高 DPI/睡眠资格继续单列；整体 goal/P5 状态由主线累计验收。

## 参考与差异

01 Lume `native-rebuild/platform/windows/performance/performance_sampler.cpp` 使用 GetIfTable2/FreeMibTable、PDH English counter 和 warm baseline；`core/performance/performance_metrics.cpp:9` 按物理引擎聚合，`:39` 按网卡 identity 计算速率；`platform/windows/performance/performance_monitor.cpp:13/47` 管理共享采样和停采释放。

02 GlassBoard `src/GlassBoard/WidgetManager.cs:31/545` 管理共享 DispatcherTimer 和 Stop/Dispose；`WidgetWindow.cs:714/843/2236` 在隐藏、关闭时解除回调/释放计时器。02 没有同等 GPU/网络后端，本批以真实 Windows 计数器及资源归零实验补足。

实际 `.41` `crates/performance-panel/src/win32.rs:25` 起使用 4101…4110 控件，`:333/338` 响应显示/最小化，`:389/394` 关闭窗口并释放；`metrics.rs:99/126` 为 GPU/网络派生，`shared.rs:105` 起处理活动消费者及最后停采。

两个 README 的最终 CRLF 精确 `-text` 属性由主线集成时处理。
