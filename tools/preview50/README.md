# HarborDock 0.6.0-preview.50：第1组

音乐离线队列恢复、普通长profile时钟关闭、SettingsCheck路径边界已在同一冻结输入完成回归：1385通过/126目标，0失败、5原有ignored；60阶段，1915源文件。

- 音乐provider48、缓存40、原media47入口50、独立UI13、实际Dock UI13、15视觉模式均为本输入实测。
- 时钟普通202/扩展202/普通短104；SettingsCheck普通109/96根，保留原WM_CLOSE10秒与SettingsCheck180秒。
- 完整解压试用包，Start-50.cmd启动，Rollback-49.cmd回退；两个版本各携带同批安装助手、桌面守护助手和38项taskbar载荷。
- 可选视觉资源来自完整冻结源码。运行独立source-only脚本解压后，用绝对JSON指定`crates/music-visuals/assets`；Start-Trial.ps1支持当前50的`-MusicOnline -VisualConfig`。
- 外部真实音乐平台、物理设备与P1–P7按原台账继续验收；第2–4组保持待启动。

- [试用和49回退](../../docs/downloads/HarborDock-preview50-49-trial-1.zip)
- [完整冻结源码](../../docs/downloads/HarborDock-preview50-development-source-1.zip)
- [交付工具](../../docs/downloads/HarborDock-preview50-delivery-tools-1.zip)
- [独立源码重建](../../docs/downloads/rebuild_source50.py)
