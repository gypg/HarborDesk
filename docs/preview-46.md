# HarborDock .46 · 配对试用与完整源码

`.46` 增加可回退的更新安装、独立安装助手与更新面板。本批试用包同时携带 `.46` 与 `.45`，所有用户状态写入包内 `profile`。

完整解压后，双击 `Start-46.cmd` 打开 Dock。`Settings-46.cmd` 打开统一设置，`Updates-46.cmd` 打开更新面板；关闭窗口后用 `Rollback-45.cmd` 回退，再用 `Start-46.cmd` 返回新版。`46/harbor-update-installer.exe` 与主程序保持同目录，每个入口会校验两代主程序、安装助手及完整文件表。

- [`.46/.45` 试用 ZIP：38 文件](downloads/HarborDock-preview46-45-trial-1.zip)
- [完整冻结源码 ZIP：1046 文件、61 个产品 crate、410 个 Rust 文件](downloads/HarborDock-preview46-development-source-1.zip)
- [发布工具 ZIP](downloads/HarborDock-preview46-delivery-tools-2.zip)
- [独立源码验证与重建工具](../tools/preview46/rebuild_source.py)
- [最终交付回执](../tools/preview46/receipts/verified.json)
- [原始证据精确白名单](../tools/preview46/receipts/raw-evidence-whitelist.json)

| 本轮发布验收 | 实际结果 |
|---|---|
| 五组设置配对 | 空、已保存、旧格式、future、corrupt；每组 45→46→45→46，42 个登记进程自然退出 0，39 份配置/相邻文件保持 |
| 双 PowerShell 宿主 | Windows PowerShell 5.1 与 PowerShell 7 各 25 次直接检查、14 条真实 CMD 检查、222 次三 EXE 篡改拒收 |
| 实际提取 GUI | 设置、新版 Dock、回退 Dock、返回更新面板；四级进程父链、自然退出与 Job 回收通过 |
| 独立 source-only | 下载工具在专属 Job 内解压并逐文件回读 1046 文件，源码树与冻结输入一致 |
| 发布工具契约 | 7 项通过，覆盖完整助手绑定、CMD 路径传递、ZIP 原字节回读、重复路径/越界路径/ADS/链接拒收 |
| 冻结累计输入 | 1289 Rust 通过/113 目标，文档 3/60，28 阶段通过；本轮核验对应凭据和字节 |

设置使用普通绝对 profile 路径；通用设置的路径验证明确拒收 Windows 扩展语法。Clock/ClockCheck 入口使用累计 helper 已通过的 Windows 扩展绝对 profile 路径。双宿主通过的真实解压根和路径长度见回执；深层路径下收纳、样式、设置自检的失败原件均已保存。旧 `.45` 时钟在普通长 profile 下的 WM_CLOSE 问题继续登记为 P7。

```powershell
python -B -X utf8 .\rebuild_source.py .\HarborDock-preview46-development-source-1.zip .\source46 --source-only
```

去掉 `--source-only` 后，在 Windows x64 Rust MSVC 环境重建主程序与安装助手，使用 Rust bundled LLD、外置 target、`--locked --offline -j2` 和专属 Desktop/Job。源码包内文件保持原字节；所需 Cargo 依赖须已安装。

真实 45→46 安装、健康/共享冲突回退、中断恢复、WinHTTP 和 helper 使用同批冻结累计证据。外部平台、物理设备、公开 HTTPS、整机会话提醒、干净 Win11 与完整 P1–P7 仍按原台账待验。

源码借鉴记录分别来自 01 Lume 的版本清单、SHA256 下载验证、原子设置保存，以及 02 GlassBoard 的版本文件名、精确 ZIP 白名单、独立更新助手和配置保留。文件路径、原字节哈希和采用方式见 `tools/preview46/references.json`。
