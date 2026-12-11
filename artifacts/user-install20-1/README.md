# HarborDock 用户级离线安装 20.1

此目录发布原始离线安装包 `HarborDock-user-install-20.1.zip`。ZIP SHA-256：`a396795852953c16fef571d905643185fd31c6117f66a6d978c6e07a7a76ae90`。

- `SHA256SUMS.txt`：安装包、许可和两份回执的 SHA-256。
- `LICENSE`：安装包附带的许可证文本。
- `receipts/windows-powershell-5.1.json` 与 `receipts/pwsh-7.7.json`：隔离安装验收回执，各记录 38 项断言通过。

下载后用 `Get-FileHash -Algorithm SHA256` 核对 ZIP 与上述散列，再解压并按发行说明提供明确的 ZIP 路径和预期 SHA-256 执行 Install / Upgrade / Rollback / Uninstall。安装位置为 `%LOCALAPPDATA%\Programs\HarborDock`。
