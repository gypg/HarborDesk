# `.23`：桌面歌词与本地音乐控制

[Windows x64 便携 ZIP](https://raw.githubusercontent.com/gypg/HarborDesk/00e14e01d7226a70e555e7d7cbd01bccfed8805e/HarborDock-0.6.0-preview.23-windows-x64-candidate.zip) · [对应源码 ZIP](https://raw.githubusercontent.com/gypg/HarborDesk/00e14e01d7226a70e555e7d7cbd01bccfed8805e/HarborDock-0.6.0-preview.23-source-candidate.zip) · [SHA-256](https://raw.githubusercontent.com/gypg/HarborDesk/00e14e01d7226a70e555e7d7cbd01bccfed8805e/SHA256SUMS.txt) · [真实解压、匿名下载与离线复建](validation/portable-23.json)

在 Dock 点击音乐图标，从本地队列开始播放。要显示歌词，把同名 `.lrc` 放在歌曲旁，点击「桌面歌词」或按 **Ctrl+L**。浮窗按音频的实际播放位置显示当前句与下一句；同一时间的原文与译文可以一起显示。暂停保留当前句；按 Esc 关闭浮窗后音乐继续播放。切换曲目或重播会关闭上一首歌的歌词，再按 Ctrl+L 查看新曲。

例如 `夜曲.wav` 对应 `夜曲.lrc`：

```text
[00:00.00]山风轻轻吹过
[00:03.50]灯火刚刚亮起
```

无歌词、编码错误或没有有效时间标签时，浮窗显示原因，播放队列继续运行。歌词保存在原文件中，无需导入或联网。

**Windows 媒体控制。** 开始播放后，系统媒体会话显示当前音频文件名，可暂停、继续、切换上一首或下一首以及停止播放。单首队列不启用切歌。停止或关闭音乐窗口会释放会话；再次在队列中播放即可重新建立。浏览队列时，系统的切歌命令仍以正在播放的曲目为准。

**回到 `.22`：** 关闭音乐窗口和 Dock，从[保留的 `.22` 修订 2](preview-22.md)启动。队列沿用原有格式，仍可播放和调整选曲；`.22` 不修改歌词文件。

![暂停后当前句和下一句保持不变](images/lyrics-23.png)

[26 组原生回归、媒体命令与全屏恢复](validation/preview-23.json) · [六项实机观察表](field-sheet-23.json)

首批采样时真实指针在采样区内，六次均未取得画面数据。另一批与原生窗口测试重叠，只有最后一对取得有效记录。下表保留所有有效数据；发行判定用最后一批完整六轮，从原始合成帧与命中记录重新核算。

## 冻结 EXE 的贴边 Dock 画面测量

Win10 19045，单屏 60 Hz；十项满载，液态材质。观察器统计桌面合成后可见的变化。100% 和 150% 是窗内布局比例。

| 测量批次 | 布局 | 次数 | 每秒可见变化中位数 | 最高 P95 | 超过 25 ms 的间隔 | 静止变化 |
|---|---:|---:|---:|---:|---:|---:|
| `visible-clear-20261212-000617` | 100% | 1 | 59.98 | 20.371 ms | 0 | 0 |
| `visible-clear-20261212-000617` | 150% | 1 | 60.02 | 20.425 ms | 0 | 0 |
| `visible-isolated-after-native` | 100% | 3 | 59.97 | 20.139 ms | 1 | 0 |
| `visible-isolated-after-native` | 150% | 3 | 60.06 | 20.411 ms | 0 | 0 |

产品提交 `e9e997c0` 从空构建目录离线复建，EXE 的 SHA-256 与冻结件相同；全仓测试 **651 通过、0 失败、2 忽略**。
