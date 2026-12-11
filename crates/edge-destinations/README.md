# Edge Shell 近期项目能力

本 crate 只读调用 Windows Shell `IApplicationDocumentLists`，分别读取
Recent（最近）和 Frequent（常用）Jump List。每类结果独立表示为 `Items`、
`Empty` 或 `Unavailable`，调用方可通过 facade 注入合成目标进行测试。

这两个 Shell 文档列表不包含 Edge 浏览器会话里的“最近关闭的标签页”。
接口不读取 Edge 历史数据库、Cookies 或浏览跳转文件。

需要打开 Edge 当前配置的内置历史页时，在用户明确执行菜单操作后，Dock
使用 `edge::open_history()`。该函数复用已保存绑定的 Edge 路径及 profile
参数；没有绑定时查找默认 Edge。它直接以独立参数启动浏览器，目标为
`edge://history/`，不通过命令 shell。

独立验证：

```powershell
python tools/edge_history_smoke.py --report "$env:TEMP\edge-history.json"
```

Smoke 使用合成 AUMID、独立临时 `LOCALAPPDATA` 和仅记录 argv 的临时
`msedge.exe`，在私有桌面运行；不会打开个人浏览器页面。
