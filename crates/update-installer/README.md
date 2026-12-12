# Rust portable 更新安装器

`prepare` 从已下载包生成独占 stage；`InstallPlan::new` 绑定旧程序绝对路径和旧 SHA-256；`execute` 备份并同步所有旧文件，持久化 write-ahead journal 后逐项替换，最后切换 HarborDock.exe。每项内容和替换前目标字节都会复验。保留旧二进制、其他程序文件备份、journal 和 receipt，`profile` 与白名单之外文件不进入事务。

成功条件包含 Windows x64 PE 内容校验、包内版本/EXE 哈希证明，以及换件后的真实 `--version` 受控子进程。该子进程先以 suspended 状态创建，加入本轮 Job，核对实际映像绝对路径后恢复，8 秒等待，自然退出且 Job 活跃进程为 0 才通过；stdout 用文件和严格继承句柄列表，不用可能被残留句柄阻塞 EOF 的管道。

换件或健康检查失败会从备份回退；每个 restore 都核对原字节。恢复失败记录 `rollback_failed` 和确切错误，备份继续保留。`recover(JOURNAL)` 为中断恢复入口，拒绝外部改动、重解析路径、profile 路径或非法 journal 身份；已恢复可重复调用。

CLI：

```powershell
harbor-update-installer.exe --apply ABSOLUTE_INSTALL_REQUEST_JSON
harbor-update-installer.exe --recover ABSOLUTE_JOURNAL_JSON
```

助手握手要求 PID、创建时间和映像路径三者一致；等待前写 `helper-waiting.json`，最多 60 秒。`helper-result.json` 的 `status` 仅在实际事务和自然版本探测完成后为 `installed`，失败可为 `rolled_back`、`rollback_failed`、`failed_before_swap` 或 `failed`。

包最多 256 MiB / 512 MiB 解压内容 / 512 项；拒绝目录条目、重解析/链接类型、重复（含大小写别名）、保留设备名、绝对/父路径、ADS、配置文件与未知可执行内容。允许程序、可选本助手、许可证及既有 portable 文档布局。ZIP comment 必须匹配目录固定 commit；`docs/verification.json` 的 version 和 binary_sha256 必须匹配。

主控集成需一并构建和封包 helper（不启用 QA feature）。根 Cargo 仅新增 helper 和只读 app-preferences 基线注册，未改 profile。公开 HTTPS 和干净 Win11 的发行资格由独立复验记录；本批 loopback/temp-tree 结果见 `tools/update46-qa`。
