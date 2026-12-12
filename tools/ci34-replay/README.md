# 累计 .34 全仓 Cargo CI 重放

输入必须是 `cumulative34-product-1/source` 的完整新副本来源：875 个文件，树 SHA256 为
`dca9fe77058577d1f0860d5b2e139c734ee6ec4d604e002353abbe244c394785`。
算法与 `development-replay.inventory` 相同：相对 POSIX 路径和文件 SHA256 排序，使用
`json.dumps(..., ensure_ascii=False, separators=(',', ':'))` 后再取 SHA256。
程序先验证输入，再复制到全新输出目录；输出目录已经存在就拒绝。

需要 Windows x64、64 位 Python 3.11+、已安装的 MSVC Rust 工具链、Git 和完整的本地
Cargo registry cache/index。运行器把缓存复制到本次证据目录，离线展开依赖，并明确启动
已安装的 Cargo/Rustc/Rustdoc；用户 Cargo 配置不参与测试。

## 重跑

在仓库根运行，`$Source34` 指向交接的完整源码，`$Evidence` 指向新的证据父目录：

```powershell
python -B -X utf8 tools/ci34-replay/replay.py `
  --source $Source34 --out "$Evidence/ci34-original-new" `
  --timeout 1200 --idle-timeout 120

python -B -X utf8 tools/ci34-replay/replay.py `
  --source $Source34 --out "$Evidence/ci34-fixtures-new" `
  --patch-manifest tools/ci34-replay/manifest.json `
  --timeout 1200 --idle-timeout 120 --no-fail-fast
```

原树命令是 `cargo test --offline --locked --workspace --all-targets -j2`。
第二条在独立新副本上应用公开 `ci29-replay` 的八个测试隔离补丁；增加
`--no-fail-fast` 使已经失败的测试目标不阻止后续目标。卡住的目标仍受超时限制。
两类结果在 `receipt.json.kind`、源码摘要和补丁清单中分别标明。

`receipt.json` 使用匿名统计及日志散列。`stdout.log`、`stderr.log`、
`runner-error.local.txt`、`count-audit.local.json` 是本机诊断证据，可能含编译路径和 panic
内容；公开回执不包含这些内容。输入清单为 `baseline-files.json`，受测副本清单为
`tested-files.json`，可逐文件核对保留情况。

## 隔离和终止

每次运行建立一个未激活的 `HarborAlmanacQA-<32位随机串>` 桌面。运行器没有
`SwitchDesktop` 调用，不模拟用户输入。Cargo 在 suspended 状态创建，先加入自有
`KILL_ON_JOB_CLOSE` Job 再恢复，编译器、测试和子进程都属于这个 Job。
`LOCALAPPDATA`、`APPDATA`、`PROGRAMDATA`、`USERPROFILE`、`HOME`、`TEMP`、`TMP`
指向本次临时配置，target 和 Cargo 缓存分别位于新的证据目录。

硬超时覆盖编译和测试；日志停滞超时从 Cargo 首次 `Running` 测试目标起启用，避免
把无日志的冷编译误判为测试卡住。两种超时分别记录原因；终止调用只针对自有 Job。运行器核对 Job 清空、
配置删除、桌面句柄关闭、输入桌面保持，以及观察到的前台是否变化。前台可能因操作者
正常使用而变化，因此单独报告；测试桌面成为输入桌面则立即终止。
超时不能被计成自然结束。运行器退出或异常关闭时，Job 句柄关闭会回收所属子进程。

## 参考与夹具差异

01 Lume 的 `native-rebuild/tests/unit/control_center_native_test.cpp` 为非交互测试
创建私有桌面，`application_tray_menu_test.cpp` 在关闭自有窗口后恢复测试线程桌面；
`calendar_session_test.cpp` 使用临时 LOCALAPPDATA 和隔离注册表。此次没有移植它的
注册表覆盖，因为 Cargo 夹具使用自己的模型和临时配置。

02 GlassBoard 的 `src/GlassBoard/WidgetWindow.cs` 在 `Closed` 中通过 Dispatcher
区分用户关闭和程序退出，`WidgetManager.Dispose` 停止 timer、窗口和媒体资源。
它是 WPF 生命周期实现，没有 Rust libtest 的私有桌面 IME 线程登记接口。

本次夹具沿用公开 `ci29-replay` 的针对性修复：仅在环境登记名与当前线程桌面相同、
桌面名符合自有前缀且不是输入桌面时，禁用测试线程的 IME；带焦点的 EDIT 夹具在首次
focus 前清除输入上下文，销毁后验证 HWND 已失效。登记保护单测保留。
新增模块仅由 `cfg(test)` 编译，已有产品运行逻辑保留。

八个补丁的实际 SHA256、23 个逐文件前后摘要及受测树摘要见 `manifest.json`：

| 补丁 | 测试变更 |
|---|---|
| 001 | 黄历 Tab 焦点和 EDIT 销毁夹具，新增测试线程模块及 API features |
| 002 | 日历原生焦点夹具，新增测试线程模块及 API features |
| 003 | 控制中心自有焦点窗口及托盘 hover 测试，新增测试线程模块 |
| 004 | 控制中心 `visual_api` 集成测试线程隔离，复用 003 模块 |
| 005 | 歌词窗口隐藏生命周期测试线程登记，新增模块及 dev features |
| 006 | 音乐面板公开 self-check 的测试线程登记，新增模块及 dev features |
| 007 | 子任务原生焦点测试线程隔离，新增模块及 dev features |
| 008 | 壁纸面板隐藏 self-check 测试线程登记，新增模块及 dev features |

`.34` 自带的音乐隐藏 worker 逻辑保持原样。补丁 006 只登记外层 libtest 线程。
没有删除原断言、增加 ignore 或延长测试自身断言期限。

## 计数与运行器回归

顶层 Cargo 测试与继承 stdout 的嵌套子进程分别计数；例如 revision allocator
子进程的结果不再加到顶层通过数。未开始／未结束目标、失败名、ignored 名单分别保留。
零目标、仅子进程成功、缺少目标结束汇总均不算通过。

运行器回归需要把临时文件位置指定到独立证据目录：

```powershell
$env:CI34_TEST_ROOT = "$Evidence/ci34-runner-tests-new"
New-Item -ItemType Directory -Path $env:CI34_TEST_ROOT
$env:TEMP = $env:CI34_TEST_ROOT
$env:TMP = $env:CI34_TEST_ROOT
Push-Location tools/ci34-replay
python -B -X utf8 -m unittest -v test_replay test_report test_private_desktop
Pop-Location
```

原树、夹具树和运行器的实测结论分别存放；失败日志保留，不由后续成功覆盖。

## 已准备树的复验和目标核对

`$Prepared` 指向前面夹具运行的输出目录，内部已有独立源码、target 和离线缓存。
复验先核对 `receipt.json.tested_tree`，日志和配置放到新的目录。

```powershell
python -B -X utf8 tools/ci34-replay/recheck.py `
  --prepared $Prepared --out "$Evidence/ci34-recheck-new" --timeout 300

python -B -X utf8 tools/ci34-replay/recheck.py `
  --prepared $Prepared --out "$Evidence/ci34-docs-new" --timeout 300 --doc

python -B -X utf8 tools/ci34-replay/catalog_targets.py `
  --run $Prepared --observed-run "$Evidence/ci34-recheck-new" `
  --out "$Evidence/ci34-targets-new"
```

`catalog_targets.py` 在原私有运行环境执行 `--no-run --message-format=json`，把 Cargo
编译产物中的测试 executable 与实跑 `Running` 列表逐一对应。示例也按 `--all-targets`
生成测试 harness；示例 main 没有被当作现场工具调用。

```powershell
python -B -X utf8 tools/ci34-replay/report.py `
  --baseline $Source34 --original "$Evidence/ci34-original-new" `
  --fixtures $Prepared --recheck "$Evidence/ci34-recheck-new" `
  --targets "$Evidence/ci34-targets-new" --docs "$Evidence/ci34-docs-new" `
  --runner-tests $env:CI34_TEST_ROOT --out "$Evidence/ci34-summary-new"
```

汇总先重读并验证原始 stdout/stderr 散列和计数，确认复验属于该夹具树，再检查完整目标
清单和运行器单测的 OK 结果。`--history` 可显式带入更早的启动／运行失败目录。
报告不会把夹具树的通过写成原树通过。此次固定实测见 `RESULTS.md` 与 `receipts/summary.json`。

## 接续复核

`report.py` 现核对回执中每一项已保存的计数、完成标志、失败名、事件和目标标签；重新解析
Cargo JSON 产物，逐项核对目标数量与名单；并重读夹具源码、补丁散列和23个变更路径。
自然退出、Job清空和非零目标均进入通过条件。夹具退出结果按实际回执生成。
运行器及读回契约的本轮43项测试全部通过。

原先 `ci34-original-1` 的零目标回执把 `all_reported_targets_completed` 写成了 `true`；
该次运行的整体结果一直为失败。新读回检查会拒收这项矛盾，原始回执及日志保持原样，
差异另记在 `receipts/resume-review.json`。

对同一882文件夹具树的新复验在第27个目标停止：Dock外观配置的三项并发测试失败，
完整目标完成27/90。旧的1060项成功运行仍作为历史实测保留，本轮失败另列。
后续配置读写修复在独立 `.35` 源码中验证，入口为 `../preview35/build.py`。
