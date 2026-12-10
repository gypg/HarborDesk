# `.8` Win10 试用候选：时钟与倒计时

解压 `HarborDock-0.6.0-preview.8-windows-x64-candidate.zip`，双击 `HarborDock.exe`，点 **「面板 → 时钟与倒计时」**。也可以用 `HarborDock.exe --clock` 单独打开。输入 `30`，点「开始」，几秒后点「暂停」，关窗再打开：剩余时间保持不变；点「恢复」后继续计时。「重置」取消本次倒计时。

![时钟原生窗口：五分钟倒计时已暂停](images/clock-paused.png)

| 操作 | Win10 上从真实 Dock 菜单验证的结果 |
| --- | --- |
| 运行时退出再打开 | 新进程读取原 UTC 截止时间，输入框保留上次时长。 |
| 暂停后退出、等待、再打开 | 剩余毫秒不变；「恢复」启用，「暂停」禁用。恢复后以这份余量重新计算截止时间。 |
| 重置后再打开 | 状态为空闲，不出现完成提示。 |
| 设两秒、关窗，等实际截止时间过去再打开 | 出现一次窗口内完成横幅；再次关闭并重开，不重复提醒。关闭期间没有常驻提醒进程。 |
| 移动、重开、再次点击菜单 | 上次位置恢复，重复打开保持单一窗口；写入权交接有单独的关闭竞争回归测试。 |
| 打开更高版本的时钟记录 | 显示只读时钟，计时按钮禁用；关闭后原文件逐字节不变。 |

验收在 Windows 10 19045 x64 的隔离桌面上完成，使用同一份临时配置和 **8 个独立时钟进程**。隐藏窗口另用合成时间回放 Windows 唤醒消息，检查过期处理与横幅像素；真实系统睡眠、物理双屏和 Win11 单列到[实机步骤](field-validation.md)。

全仓 Rust 测试 **239 项通过，0 项失败，1 项手工截图测试忽略**。候选 EXE 同时通过 Dock 点击与固定项重启、控制中心、天气地点和托盘回归。从产品源码离线重建并用 SHA-256 对照；可查阅[`.8` 封存验收数据](https://github.com/gypg/HarborDesk/blob/e5837ed31644b08ee97805f94c9376e06a3fb14e/docs/verification.json)和[对应的产品改动](https://github.com/gypg/HarborDesk/commit/791b1f46e18967e202d7d2320b6970bb85e6620d)。配套源码 ZIP 另含本次验收记录。

```powershell
cargo test --workspace --locked --offline
$exe = (& .\tools\build-public.ps1 -Offline | Select-Object -Last 1)
& $exe --clock-check
python -B -X utf8 tools/clock_restart_smoke.py $exe
```

候选包、源码 ZIP 的校验值见同目录的 `SHA256SUMS.txt`。GitHub Releases 的公开预览仍是 [`.6`](https://github.com/gypg/HarborDesk/releases/tag/v0.6.0-preview.6)。同一份 `.8` 便携包已完成 [Win10 升级与回退验收](upgrade-rollback.md)；稳定版剩余项见[开发计划](../ROADMAP.md)。
