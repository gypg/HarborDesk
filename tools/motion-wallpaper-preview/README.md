# 本地动态内容窗口预览

这一目录提供一个可单独构建运行的本地视频预览窗口。程序启动时没有媒体；用户点击“选择本地视频…”后才打开自己选定的文件，首帧先保持暂停。按钮支持继续、暂停、停止，关闭窗口会释放解码线程、帧缓冲和 Media Foundation reader。

预览使用普通的自有顶层 Win32 窗口。窗口不查找 `Progman`/`WorkerW`，不调用 `SetParent`，不发送桌面层消息，也不改变系统桌面。它只绘制到自己的窗口客户区；QA 启动器把该窗口和子进程放在一个从未激活的私有 desktop 中。

从 HarborDesk 仓库根目录运行交互预览：

```powershell
python -B -X utf8 tools/motion-wallpaper-preview/preview.py --out ..\motion-wallpaper-preview-run
```

在私有 desktop 上生成自有三色 AVI 并验收一整套生命周期：

```powershell
python -B -X utf8 tools/motion-wallpaper-preview/preview.py --out ..\motion-wallpaper-preview-qa --qa --label acceptance-1
```

命令需要 Windows x64、64 位 Python、Git/Rust MSVC 工具链和 Cargo 离线依赖缓存。输出目录保存构建目录、生成素材、标准输出/错误和脱敏回执；选择新的 `--out` 或 `--label` 会保留已有运行。驱动不固定工程盘符、用户目录或输出路径。

## 已复用的现有模块

预览没有重新实现媒体解码和时间轴：`harbor-moments-media::VideoReader` 负责本地文件准入、Media Foundation 解码、BGRA 帧、时间戳和同线程资源释放；`harbor-moments-playback::Controller` 负责单 worker、最新帧合并、代际切换、暂停 Condvar、按源时间戳推进、循环和 Drop 时唤醒/加入 worker。窗口绘制沿用 `moments-widget` 已验证的 BGRA `StretchDIBits` 路径。

现有 moments 模块的源码哈希、生成素材来源和参考源码哈希记录在 [reuse.json](reuse.json)、[reference-sources.json](reference-sources.json) 和 [REFERENCES.md](REFERENCES.md)。参考差异已经具体核对：Lume 用 mpv 子进程与 IPC，隐藏策略可停放播放器并回收 Job；GlassBoard 当前代码用 WebView2、WorkerW 子窗口和 watchdog 重挂；两者都承担真实桌面层生命周期。本预览只接续 moments 的本地帧管线，刻意保留普通自有窗口边界。

## 本次验收

最终验收使用 `fixtures/synthetic-colors.avi`，素材由现有 `crates/moments-media/tests/generate_synthetic_media.py` 的 AVI 生成逻辑产生，没有读取用户文件。2026-12-12 08:53:31 +08:00 在未激活私有 desktop 完成，退出码 0，自然退出，耗时 5.215 秒。

10 项检查全部通过：

- 空载启动，不自动打开媒体；窗口为普通顶层自有窗口。
- 选择素材后首帧已绘制并保持暂停。
- 继续播放后解码帧序号和绘制像素变化。
- 用户暂停冻结帧；隐藏窗口也暂停 worker；重新显示后继续产生并绘制新帧。
- 停止后可以独占打开素材；重新选择仍可继续播放；关闭后再次独占打开素材。

最终脱敏回执见 [receipts/acceptance.json](receipts/acceptance.json)。前四次验收曾在首帧通知已收到后因启动器的 `SW_HIDE` 使窗口未显示而超时，记录为 [receipts/acceptance-history.json](receipts/acceptance-history.json)；修正为显式 `SW_SHOWNOACTIVATE` 后，`acceptance-5` 和 `acceptance-6` 均通过，最终回执采用 `acceptance-6`。
