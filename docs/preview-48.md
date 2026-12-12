# HarborDock .48 日历时间轴与 .47 配对试用

`.48` 增加日历日/周/全部/下个任务时间轴、重叠任务列、任务与重复任务关联、材质与状态持久化。本包同时包含 `.48` 与 `.47`。完整解压后 `Start-48.cmd` 打开 Dock；关闭窗口后 `Rollback-47.cmd` 回退，`Start-48.cmd` 返回新版。

`Calendar-48.cmd` 打开日历，`Settings-48.cmd` 打开统一设置，`Updates-48.cmd` 打开更新面板，`Music-48.cmd` 打开本地音乐，`MusicOnline-48.cmd` 打开在线面板。两个版本目录各携带与对应主程序原生凭据匹配的安装助手。所有启动入口先验证四 EXE 和完整文件表，用户数据保存在包内 profile。

- [试用 ZIP](downloads/HarborDock-preview48-47-trial-1.zip)
- [完整冻结源码：1077 文件](downloads/HarborDock-preview48-development-source-1.zip)
- [配对载体与独立源码工具 ZIP](downloads/HarborDock-preview48-delivery-tools-2.zip)
- [完整回执](../tools/preview48/receipts/delivery.json)
- [原始证据白名单](../tools/preview48/receipts/raw-evidence-whitelist.json)

完整累计产品凭据包含 1323 Rust 通过/117 目标、5 ignored、文档 3/61、35 阶段。日历原生凭据包含 114 Rust 测试、32 主题看板、16 queued close、16 时间轴、32 材质及双进程重启；本轮载体绑定这些真实输入，实际配对与封包结果见交付回执。

将工具 ZIP 根 `rebuild_source.py` 与源码 ZIP 放在同目录：

```powershell
python -B -X utf8 .\rebuild_source.py .\HarborDock-preview48-development-source-1.zip .\source48 --source-only
```

源码根为 `source48/HarborDesk/`。去掉 `--source-only` 后重建主程序和安装助手，target 为该次新输出目录下的 `target`，使用已安装的 Windows x64 Rust MSVC 工具链与离线依赖。本轮实际执行 source-only，后续下载重建由主线验收。

01 Lume 按真实起止时间、跨日和重叠 lane 投影日程，材质后端独立管理释放；02 GlassBoard 区分透明、实心和渐变，未发现同等日历时间轴实现。参考与采用方式见 `tools/preview48/references.json`。

普通长 profile 下旧时钟 WM_CLOSE、37 原现场、49/50 独占媒体任务、P1–P7、外部平台、物理显示和设备资格继续按原台账分别记录。在线网关默认未配置，公开 HTTPS、整机会话提醒和干净系统安装资格仍待相应现场。
