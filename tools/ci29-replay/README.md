公开 `.29` 重放已于 2026-12-12 08:32 +08:00 完成：**901 通过、0 失败、5 忽略，77/77 顶层目标完成，退出码 0，自然退出**。本轮使用全新 target，冷构建加测试耗时 456.129 秒；797 文件基线保留，23 个文件前后哈希核对通过。见 [实跑回执](receipts/public-replay.json) 和 [公开来源核对](receipts/source-bootstrap.json)。

在仓库根目录运行一条命令，即可下载固定的公开源码、保留 `.29` 原基线、按序重放八份补丁并实跑全仓 CI：

```powershell
python -B -X utf8 tools/ci29-replay/replay.py --out ../ci29-replay-output --fetch
```

需要 Windows x64、64 位 Python 3.10+、Git、Rust 的 `x86_64-pc-windows-msvc` 工具链及 Visual Studio C++ 链接工具。验证所用 Rust/Cargo 为 1.99.1；精确版本保存在 [公开运行回执](receipts/public-replay.json) 中。Python 代码全部使用标准库，QA 依赖全部位于本目录。

`--out` 选择新的输出目录。驱动拒绝复用已有运行结果。首次运行需要访问 GitHub 和 Cargo registry；`--fetch` 先按锁文件下载依赖，随后执行的原命令仍为：

```text
cargo test --offline --locked --workspace --all-targets -j2
```

已有完整 Cargo 缓存时可省略 `--fetch`。驱动不固定工程盘符或用户目录，从自身位置读取补丁，从参数确定输出位置。总限时默认为 1200 秒，可用 `--timeout` 调整；编译时间也计入限时。

公开来源固定为 [基础提交 f487c95](https://github.com/gypg/HarborDesk/tree/f487c95a5169fdc9245c4974789baffa46aa894f) 和 [公开开发补丁提交 9f03ae4](https://github.com/gypg/HarborDesk/tree/9f03ae4bae88d7c40b97f3556ecf4e6feed8193e/tools/development-replay)。驱动验证基础 ZIP 和 `capture27.patch`、`settings28.patch`、`theme29.patch` 的 SHA256，再逐文件核对 [797 文件清单](baseline-files.json)。这棵公开 `.29` 与修复前私有 CI 基线的 797 个文件字节一致，23 个补丁前置状态全部相符。

[补丁清单](manifest.json) 固定八份补丁的顺序、SHA256 及 23 个文件前后 SHA256。其中 16 个文件已有内容，7 个新测试模块的前置值为 `null`；重放后共有 804 文件。驱动逐份执行 `git apply --check` 和实际应用，并核对全部结果及其余原文件。八份补丁保持原字节，004 依赖 003 的测试登记模块。

输出目录中的 `baseline29/` 保留完整原基线；`source/` 是实际运行的重放树；`inputs/` 保存已核验的公开输入。可从 `baseline29/` 复制恢复原 `.29`，驱动在运行后再次核对基线和重放树。需要再次实跑时选择新的 `--out`。已有离线镜像时，可预建仅含 `inputs/` 的新输出目录，放入同名四个输入文件，驱动仍逐一验证哈希。

运行器创建从未激活的独占 Win32 desktop，以 suspended 方式创建 Cargo、加入自有 Job 后恢复。配置目录单独隔离，`CARGO_BUILD_JOBS=2`、`RUST_TEST_THREADS=2`。超时只终止该轮 Job。退出回执分别记录测试退出码、顶层计数、子进程计数、自然退出、Job 清空、配置回收、desktop 关闭及输入桌面/前台起止一致性。

原故障发生在断言完成后的窗口销毁，等待链为 `DestroyWindow → MSCTF/IME → COM wait`。修复以严格登记的测试线程为范围：校验当前 desktop 名称与登记一致、且不是输入 desktop，再禁用该线程的 IME；含原生 EDIT 的夹具在首次焦点前清除输入上下文。001–003 涵盖黄历、日历和控制中心；004–008 处理后续暴露的截图、歌词、音乐、子任务和壁纸夹具。原有断言保留，新增 32 项登记保护测试。

修复前分别对照了 Lume 的 `native_calendar_window.cpp`、`calendar_todo_ui.cpp`、`dock_application_layer_test.cpp`，以及 GlassBoard 的 `WidgetWindow.cs`、`WidgetManager.cs`、`ControlCenterBridge.cs`。前者保留 EDIT 合成态、在所属线程销毁窗口，并用独占 desktop 和 Job 隔离测试；后者使用 WPF Dispatcher 和所属窗口生命周期。两者均无相同的 Rust libtest 私有桌面登记实现，因此最终以原销毁等待和新增保护测试复验。

此前修复过程的失败与最终结果保存在 [最小历史回执](receipts/history.json)。原全仓各阶段确证阻塞时，已完成顶层通过数依次为 229、496、502、621、787，均为销毁等待；最终私有运行是 901 通过、0 失败、5 忽略，77/77 目标。构建超时、缺少编译 feature、早期控制中心 25/1 和前台变化观察在历史回执中分列。

全仓父测试会另启一个 `revision_allocator_child_worker` 子进程，其 1 项通过继承到 stdout。[计数器](audit_counts.py) 按嵌套 libtest 边界分离顶层与子进程，并核对 Cargo 报告的目标数；顶层 901 与原始汇总 902 分列。5 项 ignored 及其名称保留在最终回执。

本轮公开树与此前私有基线没有文件差异，最终顶层计数也一致。本驱动将原 QA 脚本中的桌面隔离和配置隔离收为本目录的独立代码，并省去原生栈/进程采集；本轮没有出现超时。保留全新 target 和原全仓参数，运行耗时包含冷编译，因此与此前复用 target 的 71.126 秒分列。

提交材料只需本目录。`public-receipt.json` 和 `hash-verification.json` 是每次运行生成的最小结果；`stdout.log`、`stderr.log`、`fetch.log`、`count-audit.local.json`、构建产物和源码副本留在输出目录。本目录不收录旧的 209 文件日志集。公开回执不记录本机绝对路径、PID、句柄、desktop 随机名称或原生栈地址。

辅助验证命令：

```powershell
python -B -X utf8 -m unittest discover -s tools/ci29-replay -p test_replay.py -v
```
