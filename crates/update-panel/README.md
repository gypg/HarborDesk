# Rust 更新面板（.46）

`run(current_version)` 创建原生更新窗口并启动偏好驱动的自动提醒会话。窗口显示当前版本、检查结果、固定提交、预期 SHA-256，以及下载、取消、安装状态。关闭窗口取消目录和下载工作、销毁两个计时器并释放提醒会话。后台线程不持有 HWND。

- 自动检查：实际读取 `.43` 的 `Store::open_in(...).preferences().update_reminders`。关闭该值后自动请求停止，手动检查仍可用；读取错误显示具体失败并暂停自动请求。
- 节流：UTC 日检查，已通知的版本每 6 小时最多提醒一次；错误 15 分钟重试，时钟回退不重复提醒。只有较新结果实际呈现在可见窗口后才记录通知时间。手动检查不消耗自动提醒冷却。
- 当前自动会话随更新窗口运行。`reminders::Reminders` 提供宿主可复用的 `tick / pending / presented / manual_started`；宿主全程提醒调度需要在其生命周期调用。本白名单没有修改 Dock 启动调度。
- 显式下载：只有“下载并校验”或该按钮的 Enter 启动下载；旧的便携包、源码及校验清单链接仍可使用。下载与打开链接是两个独立入口。
- 下载限制：使用现有异步 WinHTTP，精确匹配经过目录校验的官方 commit URL；禁止重定向、认证、Cookie 和非 identity 内容编码。最长 10 分钟、压缩包最多 256 MiB，检查长度、截断及 SHA-256，再校验 ZIP 内容、版本证明和 x64 PE。失败/取消删除 `.part` 和本轮 stage。取消即停止 UI 轮询；关闭不等待线程 join，线程按取消令牌释放其资源。
- 明确安装：校验完成启用“安装已验证更新”；点击原生确认框后，复制本地发行包中的 `harbor-update-installer.exe` 到本轮 stage，传入当前进程路径/PID/创建时间和事务计划。用户须在 60 秒内退出 HarborDock。helper 等待确切进程退出后实际换件，结果写在 stage 的 `helper-result.json`。显示“等待退出”不表示已安装。
- 新检查会废弃上次待安装包，失败检查不保留旧 offer 作为新下载授权。安装助手缺失、权限失败、目标身份变化、换件失败、版本探测失败均返回明确错误；已有 verified package 不因 helper 启动失败而被误标为完成。

发行时需把同批构建的 `harbor-update-installer.exe` 放到 `HarborDock.exe` 同目录。portable ZIP 必须包含 `HarborDock.exe`、`LICENSE`、`NOTICE.md`、`docs/verification.json`；其余内容受 installer 白名单限制。原封存 `.38/.39` EXE 用作 QA 输入；QA 构造的受控 ZIP 不标为公开发行包。

## 参考依据

- 01 Lume `native-rebuild/core/update_notification/update_notification.h:8` 的 6 小时冷却；`update_notification.cpp:94` 的按版本/日期检查、`:105` 的实际显示后通知记账；`apps/shell/update_notification_session.cpp:255` 的 Stop 释放计时器/窗口/展示器。
- 01 `platform/windows/application_settings/update_transport.cpp:226` 下载到独占缓存，`:267` 下载期限、`:301` 取消与哈希、`:311` 打开前重验文件；该实现启动独立安装器，未在该模块中实现便携换件回滚。
- 02 `src/GlassBoard/Controller.cs:748` 每日自动检查和托盘提醒；`OnlineUpdate.cs:331` 明确确认后下载、`:396` 流式 HTTP、`:443` 退出后替换和配置保护。该脚本按进程名等待并覆盖，缺少本批所需的逐文件 journal/哈希身份/失败回滚；本批用 Rust helper 补足。

## 验证入口

在独占副本执行 `python -B tools/update46-qa/run_qa.py PHASE`，依次 `catalog`、`installer`、`panel`、`build`、`native`、`actual-install`、`transfer`、`helper`、`python`。详见 QA README 和逐项 JSON/log 回执。Cargo 固定 offline/locked/-j2，libtest 两线程，使用 Rust 自带 Windows LLD。QA 额外仅对 sha2 和 miniz_oxide 启用依赖优化，根 Cargo profile 保持冻结值。

`qa-loopback` feature 只编译本机传输复验端口和 `update-download-qa`，正常产品构建不启用。生产下载仍由合法 Offer 固定 URL 授权。
