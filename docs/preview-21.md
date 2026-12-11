# `.21` Win10 候选：本地音乐队列

[Windows x64 便携 ZIP](https://raw.githubusercontent.com/gypg/HarborDesk/de4d0f90a9444b5ab7380c3704c1090f08a0508c/HarborDock-0.6.0-preview.21-windows-x64-candidate.zip) · [配套源码 ZIP](https://raw.githubusercontent.com/gypg/HarborDesk/de4d0f90a9444b5ab7380c3704c1090f08a0508c/HarborDock-0.6.0-preview.21-source-candidate.zip) · [SHA-256](https://raw.githubusercontent.com/gypg/HarborDesk/de4d0f90a9444b5ab7380c3704c1090f08a0508c/SHA256SUMS.txt) · [解压、匿名回读及离线复建记录](validation/portable-21.json)

点 Dock 上的音乐图标，或选 **面板 → 本地音乐队列**。要像以前一样打开资源管理器，右键音乐图标并选 **打开音乐文件夹**。

1. 按 **Ctrl+O**，选择要加入的本地音频文件。队列按添加顺序播放；再次添加同一文件不会增加一行。
2. 用方向键选中一首，按 **Enter** 播放。**Ctrl+空格** 暂停或继续，**Ctrl+← / Ctrl+→** 切换上一首或下一首。
3. 在队列中按 **Delete** 只移除所选曲目；原音频仍在磁盘上。若通过命令行或另一个窗口添加了曲目，点 **刷新** 查看。

关闭音乐窗口会停止播放。下次打开会恢复队列和选中项，按播放后才会出声。文件移动、损坏或当前系统没有对应解码器时，播放器尝试下一首；整轮都播不了时停止并显示原因。

**命令行：** `HarborDock.exe --music` 打开窗口。`HarborDock.exe --music-add "D:\音乐\第一首.wav" "D:\音乐\第二首.mp3"` 只加入队列，不自动播放。一次最多传入 256 个文件。

**回退到 `.20`：** 关闭 Dock 和音乐窗口，从原先的 `.20` 目录启动。旧版的音乐图标仍打开文件夹。队列单独保存在 `%LOCALAPPDATA%\HarborDesk\Music\music-queue-v1.json`，再次启动支持音乐队列的版本即可读取。

![中文同名音轨在暂停时显示对应目录](images/music-21.png)

在两个独立配置中实际点击 Dock，已验证跳过坏音频、暂停跨过原曲时长、自然切歌、全坏队列停止、关闭后文件可重命名，以及 `.21 → .20 → .21` 队列保留。65 首队列滚动到第 33 行，播放、刷新、暂停均保持原位置。 [原生验收记录](validation/preview-21.json) · [现场验收表](field-sheet-21.json)

## 冻结 EXE 的贴边 Dock 画面测量

Win10 19045，单屏 60 Hz；十项满载，液态材质。观察器统计桌面合成后可见的变化。100% 和 150% 是窗内布局比例。

| 测量批次 | 布局 | 次数 | 每秒可见变化中位数 | 最高 P95 | 超过 25 ms 的间隔 | 静止变化 |
|---|---:|---:|---:|---:|---:|---:|
| `visible-post-build` | 100% | 3 | 60.02 | 19.418 ms | 2 | 0 |
| `visible-post-build` | 150% | 3 | 60.00 | 20.161 ms | 1 | 0 |

产品提交 `d8e90b95` 从空构建目录离线复建，EXE 的 SHA-256 与冻结件相同；全仓测试 **589 通过、0 失败、1 忽略**。
