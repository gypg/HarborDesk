# 时钟与倒计时

Dock 菜单「面板 → 时钟与倒计时」与 `HarborDock.exe --clock` 打开同一个原生窗口。窗口显示本地时间和日期，接受 1 秒到 24 小时的倒计时。到期改变标题并显示窗口内横幅。关窗期间到期，下次打开时显示一次。

- `rules.rs` 保留交接包的 Rust 计时规则，对应 GlassBoard 的 `ClockRules.cs`。开始时存 UTC 截止毫秒，暂停时存剩余毫秒；界面上的「继续」不将亚秒余量取整。`format.rs` 单独处理显示。
- `store.rs` 只读写 `%LOCALAPPDATA%\HarborDesk\Clock\clock-v1.json`，一并保存最近使用的时长和窗口位置。先写同目录临时文件、刷新后替换；写入成功后才更新界面。遇到损坏或版本不支持的记录，只显示时钟，保留原文件。
- `instance.rs` 的 Windows 文件句柄按配置目录限制写者数。正常退出或进程终止都会释放；重复打开会查找本进程组中对应的时钟窗口。旧窗口开始关闭后隐藏自身，等它释放写入权，新窗口才读取配置。
- `win32.rs` 在启动、计时器消息和系统恢复通知时检查截止时间。到期先把磁盘状态置为空闲，之后显示横幅；横幅本身不跨进程重播。没有常驻通知服务。

从仓库根目录复验：

```powershell
cargo test --locked --offline -p harbor-clock-widget
$exe = (& .\tools\build-public.ps1 -Offline | Select-Object -Last 1)
& $exe --clock-check
python -B -X utf8 tools/clock_restart_smoke.py $exe
```

最后一项从真实 Dock 菜单启动时钟，在隔离配置和未激活的桌面上反复操作、退出并重新启动进程。关窗期间到期的场景实际等待短倒计时结束，不修改机器时间。
