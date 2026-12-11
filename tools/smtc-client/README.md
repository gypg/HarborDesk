# 系统媒体控制外部验收

在仓库根目录运行：

```powershell
python tools/music_transport_smoke.py <HarborDock.exe> --out result.json
python tools/music_transport_smoke.py --self-check --out tool-self-check.json
```

Python 使用标准库，通过临时独立 Cargo workspace 离线构建本目录的 Rust 客户端。原仓库清单、锁文件、产品代码与 Git 索引均不参与构建写入。依赖使用本机已缓存的固定版本。`--client <smtc-client.exe>` 可复用离线构建件；`--expected-sha256 <SHA256>` 可绑定待验收产品版本。

默认在当前输入桌面启动隐藏的原生窗口：`STARTF_USESHOWWINDOW/SW_HIDE` 覆盖首次 ShowWindow，验证窗口仍隐藏后才发送原生播放按钮通知。进程先以 `CREATE_SUSPENDED` 创建，进程外观察器安装完成后才 `ResumeThread`。观察器使用只读的 `SetWinEventHook/WINEVENT_OUTOFCONTEXT`，按本次创建的确切 PID 覆盖该进程所有 UI 线程的前台与显示事件，并每 50 ms 抽查顶层窗口；产品和干扰夹具分别记录。观察器不阻止显示或激活，产品显式激活隐藏窗口也会判失败。每轮为 LOCALAPPDATA、APPDATA、PROGRAMDATA 指定唯一临时目录。产品通过正常 `--music-add` 导入三首独占 WAV，再通过 `--music` 打开面板。样本为 24 秒、16 kHz、单声道、16 位全零 PCM，标题为短文件名 `HD23-<12位随机值>-A.wav` 等，保留扩展名。不会读取个人媒体或改变音量。

`--private-desktop` 将同一用例改为从未切到前台的私有桌面，单独记录场景。本机 Windows 10.0.19045 的私有桌面源未出现在 GetSessions 中；这一路径会报告发现超时。输入桌面隐藏源已能经真实系统 broker 完成定向控制。空集合与 API 返回 HRESULT 不同，报告不会把发现超时标成系统 API 不支持。

## 目标选择与控制

客户端使用 `GlobalSystemMediaTransportControlsSessionManager.RequestAsync/GetSessions`，不使用当前会话捷径或全局媒体键。每条命令需同时匹配：

1. 本轮允许的三个精确合成标题之一，并精确匹配当前指定标题；
2. 配置的来源身份；
3. 指定的 Playing / Paused / Stopped 状态；
4. 唯一一个符合上述条件的会话及它公开的按键可用性。

产品来源优先匹配 `HarborDesk.HarborDock.Music`。对于系统公开完整 EXE 路径的非打包进程，允许其规范化路径与命令行选定产品完全一致。对于系统公开 `HarborDock.exe` 这种来源名的情况，Python 先核对实际面板 HWND 的所属 PID，再用 QueryFullProcessImageNameW 核对选定 EXE；每次定向控制前，原生客户端再次读取该 PID 的完整映像路径核对。只有此链路通过，来源名才可授权命令。不存在“只因标题一致就操作未知来源”的路径。

客户端在调用 Try 方法前重新读取同一会话的来源、标题、状态。调用 TryPauseAsync、TryPlayAsync、TrySkipNextAsync、TrySkipPreviousAsync 后，Python 同时核对真实窗口 STATUS/NOW_PLAYING 控件和系统会话元数据。仅在目标公开 Stop 可用时调用 TryStopAsync；产品停止时需注销会话。随后再次点击 UI 播放，确认创建了活跃会话，再关闭面板并连续三次确认本轮会话消失，独立覆盖“停止注销”和“关窗注销”。

工具同时启动独立可执行文件身份的自有干扰会话，使用相同合成标题。负对照包含错误标题、错误状态、干扰来源与未知来源；产品验收另加“标题、来源均匹配但 PID 无效”的第五项，均须在调用 Try 方法之前拒绝。干扰源原生事件计数及窗口状态贯穿整个用例保持不变。每次回读窗口时另核对它仍隐藏且未成为前台窗口。工具只读观察其他会话，不重命名或控制它们。

窗口控件契约：产品窗口类 `HarborDesk.MusicPanel.v1`；播放按钮 5805、状态 5809、当前曲目 5810。自有源窗口类 `HarborDesk.QA.SmtcFixture.v1`，另有原生事件计数 5899。工具先确认真实播放按钮可用，再向其父窗口发送 `WM_COMMAND/BN_CLICKED`，避免 `BM_CLICK` 的隐式设焦点行为；系统命令经指定 GSMTC session。每次发送窗口消息之前，重新确认 HWND 所属 PID 和保留的进程句柄仍然存活，拒绝已被复用的窗口句柄。

## 结果、超时与清理

stdout 与 `--out` 输出脱敏 JSON，包含二进制 SHA256、时间、操作结果、来源匹配方式和场景。`window_audits` 分别记录各自有进程的监测就绪时序、前台/显示事件计数、采样数量和违规原因；退出清理时仍汇总结果，原始失败原因保留。`validation_kind=product_external_acceptance` 与 `tool_native_self_check` 明确区分；自有源成功不会标成产品通过。原生 API 不可用时记录操作阶段与 HRESULT，退出码为 3；校验失败为 1，通过为 0。

仅在标题精确属于本轮合成样本时，可将未知来源原文保存在临时目录的 `owned-source-identities.local.json`，用于本地定位。该原文从公开 JSON 中删除；顾客会话标题、来源和本机路径不会出现在公开报告。

每个 WinRT 异步操作有两秒完成上限并请求取消，客户端进程另有八秒上限；窗口启动十五秒、状态等待十秒、注销等待十二秒、导入十五秒。构建的每条离线命令最多一百八十秒。创建的产品与干扰进程都保留真实进程句柄，先发送 WM_CLOSE、等待退出，再释放线程和进程句柄。超时仅允许清理工具自己创建的那个进程，并在报告中记为失败。样本在进程退出后核对哈希并实际改名还原，验证解码器已释放文件。

成功默认清理临时目录；`--keep-artifacts` 保留。失败自动保留原始样本、构建日志和本地来源记录，报告只给出临时目录名。独立 workspace 的 Cargo.lock 仅生成在临时目录中。
