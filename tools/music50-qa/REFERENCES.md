# 第1组 D02 音乐源码对照与当前输入

- 01 `music_http_stream.cpp:19,134–178`使用128KiB、有界Range/If-Range和严格206/Content-Range；`music_audio_engine.cpp:274–305`在读取/seek期间释放锁，并按generation丢弃旧代次。
- 01 `music_online_provider.cpp:1452–1486`按音质和URL候选回退；QQ `qqProvider.ts:477–489`消费QRC流水线，酷狗 `kugouProvider.ts:801–843`按候选读取KRC。
- 02 `MusicEngine.cs:18,580`使用WPF MediaPlayer与DrainSeek；`IslandLyrics.cs:223–252`为歌词文件缓存，未实现与当前账号epoch绑定的完整HTTP流缓存。`IslandAudio.cs:15,49,199–234`定义24频段、1024FFT、WASAPI和晚到释放。
- 当前.50流缓存使用完成文件SHA256、同账号generation/音质匹配和原子元数据替换；原attempt35的Io只发生在元数据保存，原Win32码没有记录。
- music50-active已核验：attempt43为13/13，但使用stage41、无Folia ACK；attempt44为9/15且有六个浏览器关闭失败。stage45全部音乐/七QA字节与封存sidecar04相同，没有本阶段累计通过回执。
- 旧782音乐路径与真实合格.49父全部是干净preimage。36支持中仅歌词Cargo的flate2版本有差异，保留已合格.49的1.1.9；36只读依赖的六处新累计差异均保留父字节。
- 根只加music-visuals member并修改三个音乐锁记录、新visuals锁记录及产品Dock版本；其他package记录保持。

- 本阶段新Rust诊断原首个队列测试：原生MoveFileExW返回Win32错误3；源临时文件289 UTF-16字符、目标243字符。新生产改动仅把原生替换两操作数规范为canonical扩展绝对拼写，原写锁/flags/断言保持，新增普通长路径新建、替换与邻居保护测试。原83/11失败和仅日志诊断输入保持。
