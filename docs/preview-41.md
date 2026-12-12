# HarborDock 0.6.0-preview.41 累计开发版

## 下载

- [`.41/.40` 试用与回退](downloads/HarborDock-preview41-40-trial-1.zip)。
- [完整 Rust 源码](downloads/HarborDock-preview41-development-source-1.zip)。
- [独立重建入口](../tools/preview41/rebuild_source.py)。
- [发布载体与草稿](downloads/HarborDock-preview41-delivery-tools-1.zip)。
- [真实交付回执](validation/preview41.json)。

本批在累计 .40 上补齐性能面板的 GPU 与网络速率。面板同时显示 CPU、物理内存、GPU 最忙物理引擎负载、物理网卡上传/下载速率，以及各后端的采样状态。首次读取显示建立基线，真实错误或设备不可用显示对应原因。

面板隐藏或最小化后停止采样，恢复时重建基线。进程内多个订阅者复用采样源，最后一个活动订阅者退出后释放后端查询。关闭性能面板保持 Dock 可用。

完整解压试用 ZIP 后，`Start-41.cmd` 打开 Dock，`Performance-41.cmd` 直接打开性能面板，`Performance-Check-41.cmd` 运行隐藏原生检查。Clock、Organizer、Calendar、Capture、Countdown、Taskbar 的入口及检查保留。关闭组件和 Dock 后，`Rollback-40.cmd` 启动 .40；`Start-41.cmd` 返回 .41。

启动器支持 Windows PowerShell 5.1 与 PowerShell 7，逐次校验选中程序 SHA256。试用配置保存在解压目录 `profile`；收纳状态使用明确选择的目录。

累计 .41 输入已由主线核实：943 个冻结源码文件，完整工作区 1173 passed / 97 targets / 5 ignored，文档 3 passed / 55 targets，性能模块 21 passed。本次发布验证另行记录 5 组真实 40→41→40→41 配对、双宿主的全部检查/CMD/篡改拒收、4 次从实际 ZIP 提取的 CMD GUI 启动，以及有限设备观测和自然回收结果。5组配对已取得44个进程自然退出、27个保护文件保持；4次提取CMD核对了16个进程自然退出；Python发布契约15项通过。实际设备观测5次，其中GPU和网络各4次为available，首次为建立基线，关闭后后端资源和活动消费者均为0。各项最终文件哈希和原始日志以本批 `worker-verified.json` 为准。

独立源码 ZIP 包含完整 943 文件冻结输入；旁置 `rebuild-preview41.py` 可验证提取或使用离线 Cargo/LLD 重建。`--source-only` 已实际执行并核对完整源码 tree；本发布批次复用主线累计 Cargo 回执。

性能共享目前为进程内；灵动岛/频谱生产消费者和跨进程共享尚待接入。真实多 DPI、睡眠恢复与干净 Windows 11 等资格由主线后续统一验收。整体 goal/P5 继续推进。

产品 .41 SHA256：`e3662f2de7ea199716593f3ffe6983c9f4bb158e3aa7643e8f1aa71f487833f0`。

回退 .40 SHA256：`160abbceea575340a63da255f7de21e47611d90c2bc9bf9fef0efea460c57d12`。
