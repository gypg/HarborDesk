# HarborDock .47 · 在线媒体与配对试用

`.47` 将在线音乐接入累计 Rust 产品，支持有界完整预取后的播放、歌词和原生窗口生命周期。本批同时携带 `.47` 与 `.46`，用户状态写入包内 `profile`。

完整解压后，双击 `Start-47.cmd` 打开 Dock；`Settings-47.cmd` 打开统一设置，`Updates-47.cmd` 打开更新面板。关闭窗口后用 `Rollback-46.cmd` 返回 `.46`，再用 `Start-47.cmd` 返回新版。`47/harbor-update-installer.exe` 与主程序保持同目录，启动器校验两代主程序、安装助手及完整文件表。

- [`.47/.46` 试用 ZIP：38 文件](downloads/HarborDock-preview47-46-trial-1.zip)
- [完整冻结源码：1064 文件、62 个 crate、crate 内 412 个 Rust 文件、全源 417 个 Rust 文件](downloads/HarborDock-preview47-development-source-1.zip)
- [发布工具 ZIP](downloads/HarborDock-preview47-delivery-tools-1.zip)
- [独立源码验证与重建工具](downloads/rebuild_source47.py)
- [交付回执](../tools/preview47/receipts/verified.json)
- [原始证据精确白名单](../tools/preview47/receipts/raw-evidence-whitelist.json)
- [累计原生媒体回执](../tools/preview47/receipts/media-native.json)

| 发布验收 | 实际结果 |
|---|---|
| 五组设置配对 | 空、已保存、旧格式、future、corrupt；每组 46→47→46→47，42 个登记进程自然退出 0，39 份配置与相邻文件保持 |
| 双 PowerShell 宿主 | Windows PowerShell 5.1 与 PowerShell 7 各 25 次直接检查、14 条真实 CMD、222 次三 EXE 篡改拒收 |
| 实际提取 GUI | 设置、新版 Dock、回退 Dock、返回更新面板；4 次父链、自然退出与 Job 回收通过 |
| source-only 验证解压 | 下载工具逐文件读回 1064 文件，源码树与冻结输入一致 |
| 发布工具契约 | 7 项原契约通过，覆盖助手绑定、CMD 路径、ZIP 字节与成员路径拒收 |
| 冻结累计输入 | 1301 Rust 通过/116 目标，文档 3/61，31 阶段通过 |
| 累计原生媒体 | 同批 EXE 的 45 项自有 loopback 契约与 5 次原生生命周期通过，原始结果逐字节绑定 |

设置使用普通绝对 profile 路径；Clock/ClockCheck 使用累计 helper 已验证的 Windows 扩展绝对路径。本次 b2 双宿主完整矩阵在 96 字符解压根通过。首轮 q47-030435-1855 在 109 字符解压根下，Windows PowerShell 5.1 的 `.46 SettingsCheck` 报“组件锁定/五档缩放保存不符”，进程自然退出 1、Job 活跃进程为 0。b2 仅调整 QA 路径，使用同一冻结输入与 ZIP，保留原断言和时限；首轮失败原件及字节绑定见[路径条件回执](../tools/preview47/receipts/package-path-qualification.json)。这组结果尚未定位生产代码中的长路径根因。原 `.45` 普通长 profile 的时钟 WM_CLOSE 问题另记 P7。

验证源码 ZIP 并解压：

```powershell
python -B -X utf8 .\rebuild_source47.py .\HarborDock-preview47-development-source-1.zip .\source47-verify --source-only
```

实际重建下载源码中的主程序与同批安装助手：

```powershell
python -B -X utf8 .\rebuild_source47.py .\HarborDock-preview47-development-source-1.zip .\source47-build
```

实际重建要求 Windows x64 Rust MSVC、已安装的 Cargo 依赖，使用 Rust bundled LLD、冻结 Cargo.lock、`--locked --offline -j2`、专属 Desktop/Job 与输出目录中的独有 `target`。完成后在 `source47-build/bin` 输出 `HarborDock.exe` 和 `harbor-update-installer.exe`，核验主程序版本和助手入口；这一步的实际结果由发布读回回执单独绑定。

累计安装证据覆盖真实 46→47 安装、健康/共享冲突回退、中断恢复、WinHTTP 和验证父进程 helper。外部网易兼容平台的搜索、播放和音质权益仍待真实网关、账号与媒体资格；QQ/酷狗播放及流式由 `.50` 继续。原 P1–P7、物理设备、公开 HTTPS 和干净 Win11 条件保留在对应台账。

源码参考分别来自 01 Lume 的版本/哈希验证、原子保存与多供应商在线媒体会话，以及 02 GlassBoard 的明确发布文件表、原子替换与系统媒体平台识别。真实路径、哈希和差异见 `tools/preview47/references.json`。
