# .46 更新下载与事务安装交付

独占副本：`F:\project\codex\rust桌面美化\workcopies\goal39-update\update46-20261212\HarborDesk`。

私有副本的原始输入为 `product39-1/source` 的 920 文件；额外只读基线是 `.43` 的 app-preferences 八文件，复制哈希列在 `extra-baseline43.json`。本批最终修改和 base/new SHA-256 见 `whitelist.json`，包括绝对路径；代码/QA 源摘要见 `source_hashes.json`。`worker-verified.json` 将各日志、当前源码和二进制哈希配对，`stage_evidence_hashes.json` 固定原始阶段回执、日志、实际包和事务记录的哈希。

最终实际安装输入使用 `product39-2/HarborDock.exe`，SHA-256 为 `129ebbeb40eeff8e2cb7e563cac2d9dcbb49f46e95ff2d32b4334fe06d40baad`。封存脚本逐文件重新计算 `product39-2/source`，核对 920 文件和树哈希 `d56f4076e35d3723de556ceb07e9626055ca48524a044312c802245cb0d115cb`。树哈希沿用主线 `json.dumps(sorted(files.items()), ensure_ascii=False, separators=(',', ':'))` 的 UTF-8 SHA-256 算法。

## 运行与真实回执

在独占副本根执行：

```powershell
$env:PYTHONUTF8='1'
python -B tools/update46-qa/run_qa.py catalog
python -B tools/update46-qa/run_qa.py installer
python -B tools/update46-qa/run_qa.py panel
python -B tools/update46-qa/run_qa.py build
python -B tools/update46-qa/run_qa.py native
python -B tools/update46-qa/run_qa.py actual-install
python -B tools/update46-qa/run_qa.py transfer
python -B tools/update46-qa/run_qa.py helper
python -B tools/update46-qa/run_qa.py python
python -B tools/update46-qa/finalize.py
```

前三个 Cargo 测试阶段和 build/native 的已通过回执与当前产品源码逐文件一致，本次封存沿用这些真实记录。此次仅重跑三组最终二版实际输入及修改后 runner 的 7 项 Python QA，不重复 Rust 编译/测试。

三组最终二版日志位于 `f39b2/{actual-install,transfer,helper}.{json,log}`。`f39b2/installation-22548-1797078793799964500-0/` 保留受控包、真实安装树、旧 EXE 备份、profile、helper 握手及事务 journal。根目录的同名三组回执原样保留，使用的是首版 `.39`、SHA-256 `2d7a0891b80870184fd01164f4fcc6c4cd73fd057e2b856db101ca6fc75c6155`；封存 manifest 将其标记为 `retained_first39_evidence`，最终结果读取 `f39b2`。

初次最终二版 attempt 的长目录导致暂存 EXE 探测日志路径超过 Win32 常规长度，返回错误 3；现场保留在 `attempt-final39-2-20261212-1/`。随后仅缩短 QA 输出目录名为 `f39b2`，Rust 产品字节保持一致。短目录三阶段分别用时 18.237 / 1.992 / 3.654 秒，均自然退出、exit=0、Job=0、Job 已关闭且无强制清理。当前产品探测路径仍受 Win32 常规路径长度条件约束。

- Rust all-targets：catalog **28**、installer **9**、panel **34**，共 **71**。不含 doc-test。
- Python runner QA：**7** 项。包含实际子进程自然 Job=0、非零退出、超时，以及父进程退出而子孙仍活跃时必须失败的反例。
- `panel.log`：真正监听 127.0.0.1 的 HTTP 服务与同一异步 WinHTTP 代码，复现 503、重定向、超长声明、截断、SHA-256 错误、取消和整体超时，断言临时目录无残留。
- `native.log`：自建隐藏桌面内真实 HWND、WM_COMMAND、BM_CLICK、Enter、取消、关窗，以及计时器/两次下载 worker 释放；无全局输入。
- `f39b2/actual-install.log`：读取封存 `.38/最终 .39二版` 实际 EXE，在新建的 QA 安装树完成真实换件、安装后真实版本/映像路径探测、健康失败回退、Windows 文件占用失败回退、中断 journal 恢复。保留旧二进制并逐字节核对 profile/相邻文件。受控 ZIP 来自最终 `.39二版` EXE，元数据用于本机实验。
- `f39b2/transfer.log`：上述实际受控 ZIP 经 loopback HTTP 下载、SHA-256、ZIP/PE/版本内容验证，核对下载后 EXE 为 `129ebbeb…d40baad`。测试端点仅在 `qa-loopback` feature 编译。
- `f39b2/helper.log`：在自有临时树内启动真实 `.38 --clock`，窗口仅在自建 Desktop，核对父进程 PID/创建时间/映像路径握手，向该进程自有窗口发 WM_CLOSE；父进程自然退出后 helper 安装最终 `.39二版`，并由新 EXE 的 `--version` 自然探测确认。收回全部进程句柄和 Desktop，profile 安装前后哈希相同。

每阶段 JSON 均记录 `exit_code`、`natural_exit`、`forced_cleanup`、`job_active_before_close`、`job_closed`、`source_unchanged`、`source_hashes` 及日志 SHA-256。成功要求退出码 0、Job 活跃进程 0、没有强制清理、源码一致。使用文件输出和有界等待，避免残留继承管道阻塞。helper 的 Desktop 关闭另有实际回执；该测试不涉及剪贴板或 Station 隔离。

Cargo 固定 `--offline --locked -j2`、`RUST_TEST_THREADS=2`、`--test-threads=2` 和 Rust 自带 LLD。实际 20 MiB EXE 的 debug 哈希/解压曾使 60/180 秒整轮 QA 超时；失败日志及现场保留为 `*-previous-*` 和旧 installation 目录。最终 QA 命令仅给 sha2/miniz_oxide 依赖使用优化级别 3，根 profile 未变。历史 helper QA 还保留了路径前缀比较、空 Desktop 枚举，以及把旧程序首次配置写入误计为安装改动的失败日志。最新回执以进程退出后的安装前快照与安装后快照比较，同时保留启动前已有 sentinel；这些修正均在本 QA 目录。

## 集成接口与入口

产品入口为原生“检查更新”“下载并校验”“取消下载”“安装已验证更新”，按钮可 Tab/Enter。保留原三个固定提交链接。安装按钮有明确原生确认；helper 缺失或启动失败有具体错误，等待退出不标成安装成功。

自动提醒实际消费 `.43` 的 `update_reminders`，窗口内会话具备每日检查、6 小时通知冷却、15 分钟错误重试及关闭释放。`Reminders::{tick,pending,presented,manual_started}` 可供宿主全程调度；本批宿主启动调度未接入 Dock，当前生效周期为更新窗口存活期间。通知时间只在可见结果实际显示后记录。

主控需将本批 `harbor-update-installer.exe` 与 HarborDock 同目录封包。事务 API 是 `prepare`、`InstallPlan::new`、`execute`、`recover`；`launch_helper` 绑定当前 HarborDock 的确切进程身份。新 crate 与只读偏好基线在副本根做最小成员注册；原成员/默认成员/profile 与既有依赖版本保持一致。

主线以 `.41` 累计为基准，按 `whitelist.json` 的 `integration.copy_product_paths` 合入 update-panel、新 update-installer 增量；update-catalog 字节未变。`.43` app-preferences 接口按八文件原哈希复用。根 Cargo.toml/lock 只合成员和依赖增量，保留主线版本、其他成员与 profile。原副本与最终二版唯一上游差异是 `crates/icon-collections/src/native.rs`，已在清单列为保留主线的路径；本副本的旧收纳、Dock、根版本及其他模块均不作为集成输入。

`worker-verified.json` 将公开 HTTPS 下载/发行回读、干净 Win11、宿主全程提醒接入分别列为后续资格/集成项。这里的本机真实测试不将这些资格记成通过；整体 goal/P5 退出保持未闭合。

## 源依据

01 根：`F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild`。

- `core/update_notification/update_notification.h:8`，6 小时提醒间隔。
- `core/update_notification/update_notification.cpp:94`、`:105`，按日/版本检查和实际显示后记账。
- `apps/shell/update_notification_session.cpp:255`，Stop 取消会话、销毁计时器/窗口。
- `platform/windows/application_settings/update_transport.cpp:193`、`:226`、`:267`、`:311`，文件复验、独占下载、期限、安装器启动前再验。

02 根：`F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src/GlassBoard`。

- `Controller.cs:748`，每天一次自动检查，提醒与下载分离。
- `OnlineUpdate.cs:331`、`:396`、`:443`，显式确认、流式下载、退出后替换及配置保护。

01 该下载模块交给独立安装器；02 的覆盖脚本没有本批所需的逐文件恢复 journal 与精确进程身份。HarborDock 通过上述实际临时树实验验证新增 Rust 事务及 helper 差异。
