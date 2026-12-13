# HarborDock .49 桌面策略与 .48 配对试用

`.49` 加入图标空闲隐藏/输入恢复/空白双击、任务栏迁屏与副栏登记、Appbar/全隐藏转换、不可读Accent与旧journal兼容。当前冻结输入的六个policy49测试逐名通过，三crate137/10；完整累计1370通过/120目标、0失败、5原有ignored，45阶段通过；图标5项及任务栏11项当前原生复验通过。

完整解压后 `Start-49.cmd` 打开Dock，关闭窗口后 `Rollback-48.cmd` 返回`.48`。`Settings-49.cmd`、`Calendar-49.cmd`、`Updates-49.cmd`、`Music-49.cmd`与`MusicOnline-49.cmd`保留既有入口。49目录携带两个图标/任务栏守护助手和完整taskbar-core/2026.1载荷；所有入口核验四个主程序/安装器、40项辅助资产及完整SHA256SUMS。用户数据保存在包内profile。

- [试用与.48回退](downloads/HarborDock-preview49-48-trial-1.zip)
- [完整冻结源码：1133文件](downloads/HarborDock-preview49-development-source-1.zip)
- [配对工具](downloads/HarborDock-preview49-delivery-tools-1.zip)
- [完整交付回执](../tools/preview49/receipts/delivery.json)
- [原始证据白名单](../tools/preview49/receipts/raw-evidence-whitelist.json)

独立重建：将工具ZIP根rebuild_source.py和源码ZIP放在同目录，执行：

```powershell
python -B -X utf8 .\rebuild_source.py .\HarborDock-preview49-development-source-1.zip .\build49
```

重建四个EXE、完整任务栏payload，并用下载源码执行16项原生复验；target与所有证据位于该次全新build49目录。添加`--source-only`可独立核验和解压源码。配对五组48→49→48→49、双宿主/CMD、辅助资产篡改拒收和四GUI实际结果见交付回执。

01 Lume与02 GlassBoard的图标/任务栏源码分别对照；采用耐久日志、精确目标身份和外部编辑让位，差异见tools/preview49/references.json。真实Explorer/ABM、被动鼠标钩子、睡眠、多屏、Win10/Win11/ARM64与账号/外部平台条件保持独立台账。普通长profile时钟关闭、.47路径边界和P1固定六轮按剩余计划顺序继续验收。
