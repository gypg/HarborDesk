# `.7` Win10 试用候选：托盘和 Dock

解压 `HarborDock-0.6.0-preview.7-windows-x64-candidate.zip`，双击 `HarborDock.exe`。开发机为 Windows 10 19045 x64、单屏 60 Hz。公开预览下载仍在 [`.6` 发布页](https://github.com/gypg/HarborDesk/releases/tag/v0.6.0-preview.6)。

## 试托盘：鼠标和键盘可以各做各的事

在「控制中心 → 系统托盘」点「刷新列表」。按方向键选中一项后，把鼠标移到另一行：选中项保留左侧色条，鼠标所在行出现悬停底色，键盘焦点另有边框。在筛选框输入时，鼠标扫过列表不会打断输入。加载、超时或刷新失败后，仍可浏览最近成功的列表并用 Enter 查看所选全名。

![候选程序在 100% 布局下显示的托盘列表，首行已选中](images/tray.png)

四档布局（100%、125%、150%、200%）各检查了六种页面状态。另在原生列表上发送鼠标和键盘相关消息，在私有位图上区分普通、悬停、选中、焦点四种画法；滚动、筛选及鼠标移出会清除旧悬停，鼠标在空白处不会误亮最后一项。高对比度检查覆盖系统颜色绘制分支，没有切换开发机的系统主题。

## Dock：可见画面与这次候选的提交节奏

前一轮[可见桌面对照](performance/preview-7-visible.md)在同一位置回放原版 Lume 与 HarborDock 的快扫、反向和移出。透明模式四轮均无超过 25 ms 的画面变化间隔，因此这版保留已有的弹簧和帧时钟。

本次另用**候选 EXE**固定满四个自选应用，连同内置应用共十个可点入口。在隔离桌面记录应用更新到 `Present` 返回的间隔：

| 应用布局 | 每秒更新 | P95 间隔 | >25 ms | 静止后更新 |
| --- | ---: | ---: | ---: | ---: |
| 100% | 59.99 | 18.139 ms | 0 | 0 |
| 150% | 59.99 | 18.450 ms | 0 | 0 |

## 候选包对应的源码

- 产品改动固定在 [051aed7](https://github.com/gypg/HarborDesk/commit/051aed76a65cd5fe008a11374d94a9abf8131731)；[候选包对应的完整源码 dd68db4](https://github.com/gypg/HarborDesk/tree/dd68db461e12ae15389d8ae37c7044abfc636926)另含本次验收记录和打包脚本。两个候选 ZIP 的注释都保存了这个打包提交号。
- 从干净源码归档、空构建目录离线重建，得到与整包验收**逐字节一致**的 `HarborDock.exe`，SHA-256：`8a3b69d4782e6fff29463ae7cfbd35f0287dc4d37fef2269ee54a8edb6bd7334`。两个构建的 12 张 Dock、24 张托盘验收图也逐张一致。
- 全仓 Rust 测试 221 项通过，1 项手工截图测试按标记忽略。用候选 EXE 另验了 Edge 启动参数、控制中心开关、固定项拖排和重启、天气地点跨进程恢复，以及两项无线刷新。[`.7` 封存的整包验收数据](https://github.com/gypg/HarborDesk/blob/dd68db461e12ae15389d8ae37c7044abfc636926/docs/verification.json)。

Windows 开发机按 [README](../README.md) 准备 Rust 与缓存。在对应的 Git 检出中运行以下命令，可重新生成便携包和源码包；打包器只接受验收记录中的 EXE，输出到新目录，不创建发行标签。

```powershell
$exe = (& .\tools\build-public.ps1 -Offline | Select-Object -Last 1)
& $exe --version
& $exe --self-check
& $exe --display-check
$out = Join-Path $env:TEMP ('HarborDesk-candidate-' + [guid]::NewGuid())
python tools/package_public.py --candidate dd68db461e12ae15389d8ae37c7044abfc636926 $exe $out
Get-Content -LiteralPath (Join-Path $out 'SHA256SUMS.txt')
```

这次交付的**便携 ZIP** 的 SHA-256 是 `54484359479e64b327dd1df6f6f22d9671215735ec8b331bd86a29e4df67e48a`。要在解压前检查，从当前仓库运行下列命令，最后一个参数是预期的整包校验值。检查器会同时核对 ZIP 内的 EXE 与验收记录、文件路径和许可索引，不执行程序。

```powershell
.\tools\verify-portable.ps1 .\HarborDock-0.6.0-preview.7-windows-x64-candidate.zip 54484359479e64b327dd1df6f6f22d9671215735ec8b331bd86a29e4df67e48a
```

**下一条实机验收线：** Win11 原版液态材质就绪后的同轨迹对照、物理高刷与混合 DPI 双屏、实际睡眠唤醒、真实通知区域中的第三方菜单。相应结果单列到 [#2](https://github.com/gypg/HarborDesk/issues/2)；这份候选供 Win10 开发侧试用。
