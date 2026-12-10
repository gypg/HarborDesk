# HarborDock · Windows 11 x64 离线验收包

[下载整份验收包](https://raw.githubusercontent.com/gypg/HarborDesk/refs/heads/artifacts/preview8-field1/HarborDock-preview8-field-kit-1.zip) · [整包 SHA-256](https://raw.githubusercontent.com/gypg/HarborDesk/refs/heads/artifacts/preview8-field1/SHA256SUMS.txt)

这份包把 `.8` 候选便携版、可回退的公开 `.6`、两版对应源码和检查脚本放在一起。目标电脑无需安装 Rust、Python、Lume 或 GlassBoard。两个版本都解压到自己的文件夹，用普通用户账户运行。

## 先运行候选

解压整个验收包。在 `packages` 中找到 `HarborDock-0.6.0-preview.8-windows-x64-candidate.zip`，**解压全部文件**到新文件夹 `candidate`。双击其中的 `HarborDock.exe`，从「面板 → 时钟与倒计时」试用；关掉各面板和 Dock 后即可退出。

## 生成离线检查报告

在解压后的验收包根目录打开 **Windows PowerShell**，执行：

```powershell
$pkg = '.\packages\HarborDock-0.6.0-preview.8-windows-x64-candidate.zip'
.\verify-portable.ps1 $pkg '983adfadca9f11d255abf504f4e2f170b1334f8432c02f03336a6aec667cacfd'
powershell.exe -NoProfile -File .\portable-field-check.ps1 .\candidate .\field-check.json
Get-Content .\field-check.json -Raw -Encoding UTF8
```

报告路径必须是新文件。再次检查时换一个名字。脚本先核对候选 EXE 的版本和 SHA-256，再使用临时配置，分别运行版本、Dock、显示恢复消息、离线天气和时钟五项检查。报告记录实际系统 build、架构和各项结果。`PASS` 表示这五项检查通过；下面列出的设备操作单独记录。

## 在设备上核对

| 项目 | 操作与应看到的结果 |
| --- | --- |
| 混合缩放、高刷新率 | 在两块实际显示器之间移动 Dock 和时钟。逐个点图标，确认命中准确；快速扫过再转向，记录哪块屏、多少 Hz、是否卡顿。 |
| 真实睡眠 | 开始 60 秒倒计时，让电脑睡眠超过截止时间再唤醒，应只提示一次；另用暂停的倒计时重复，余量应不变。 |
| 第三方托盘菜单 | 在「控制中心 → 系统托盘」刷新，点「转到系统托盘」，选一个测试应用，按 `Shift+F10`。应出现该应用自己的菜单，`Esc` 可退出。 |
| 有硬件的 Wi-Fi / 经典蓝牙 | 分别点击刷新，与 Windows 设置对照结果；只记类别、数量和是否一致。 |
| 退出与移除 | 关闭各窗口，确认系统任务栏和通知区域仍可用。关闭后可删除该版本解压目录；个人设置另存在 `%LOCALAPPDATA%\HarborDesk`。 |

## 回到 `.6`

关闭 `.8` 的窗口，解压 `packages\HarborDock-0.6.0-preview.6-windows-x64-public.zip` 到另一个文件夹，双击其中的 `HarborDock.exe`。两个版本读取同一用户配置。`.6` 没有时钟入口，回到 `.8` 时可以继续已暂停的倒计时。不要用旧备份覆盖新版保存的个人设置。

`upgrade-record.json` 是**开发机**的跨版本检查记录；在目标机新生成的 `field-check.json` 单独留存。对应源码分别在 `packages` 的两个 `source` ZIP 里。完整文件对照见 `SHA256SUMS.txt`。
