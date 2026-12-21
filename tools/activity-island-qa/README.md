# 活动小岛隔离开发与 QA

在工作树运行，`$dev` 使用一个尚不存在的新输出目录：

```powershell
$dev = Join-Path $env:TEMP ('HarborIsland-' + [guid]::NewGuid().ToString('N'))
python tools/activity-island-qa/build_isolated.py --output $dev
$hostExe = Join-Path $dev 'target/debug/harbor-activity-island-host.exe'
& $hostExe --self-check
$receipt = Join-Path $env:TEMP ('HarborIsland-native-' + [guid]::NewGuid().ToString('N'))
python tools/activity-island-qa/native_smoke.py --exe $hostExe --output $receipt
python tools/activity-island-qa/test_native_smoke.py
```

编译只复制 activity-island/widget-layout/music-playback 和本目录 host；离线生成独立
Cargo.lock/target。`build-*.log` 保留实际输出；已有目录和回执不能覆盖。

宿主支持：

```text
--island --profile ABS_DIR [--ticket JSON_FILE] [--scale 75|100|125|150|200]
         [--cycles 1..30 --report NEW_JSON --cycle-records EXISTING_EMPTY_DIR]
--player --profile ABS_DIR --media ABS_WAV --ticket-out NEW_JSON --log NEW_JSONL
         [--title SYNTHETIC_TITLE] [--activate-fixture]
--self-check
```

`--player` 是隔离测试宿主，调用现有音乐后端播放明确给入的 WAV；测试使用自生成静音文件。
播放器夹具类 `HarborDesk.ActivityIsland.QAPlayer.v1`，7801 播放、7802 暂停/恢复、7803
关闭音频回空闲、7804 关闭活动发布器。实际集成音乐面板时使用 crate README 的发布 API，
不依赖这些夹具 IDs。票据只在当前进程生命周期有效，不包含媒体文件路径。

`--island` 可独立运行显示空闲；传入同 profile 的有效票据则显示真实播放器发布的状态。
窗口不主动获得焦点。用户点击/自行切入后可用 Tab/Shift+Tab、F6、Enter/Space、Esc。
详情可滚动并选择完整标题。五档缩放是本次运行值，不写用户偏好。

`native_smoke.py` 直接用现有 `p1_window_smoke` / `native_widget_probe` 的消息、进程和
原生截图 helpers，创建独立 LOCALAPPDATA 和两个 profile。始终不调用 SwitchDesktop
或 SendInput；只有夹具在私有桌面主动获取焦点，用于证明小岛首次出现不抢焦点。
控件键盘验证向测试窗口队列投递按键，不向物理键盘发输入。

测试依次覆盖无绑定空闲、两个 profile 同时可见、重复实例、真实 Media Foundation
静音 WAV 播放/暂停/恢复/关闭音频、自然结束、坏/未来/超长 IPC 字节只读及合法发布恢复，
来源关闭/正常退出、长标题/原生详情 PageDown、Tab 离开多行详情、F6/Esc 和五档原生几何。
源码接入契约在 `crates/activity-island/README.md`。

结果是单个 stdout JSON，并另存新建的 `result.json`。它包含 EXE SHA-256、逐项结果、
CPU/唤醒/采样/文本写入计数、原生尺寸/字号与收尾证据，不包含本机路径或用户名。
`player.synthetic.jsonl` 记录真实 backend 的状态/位置/代次；`cycles.json` 和
`cycle-records/` 记录同一宿主 12 次自然关闭后的 handle/GDI/USER 计数。
`expanded-100.png` 仅截图小岛自己的合成测试内容。

每次使用全新的输出目录。已有目录、回执、票据和宿主日志均拒绝覆盖。测试失败保留
FAIL 和已完成阶段；异常清理中如需强停，整轮失败，不能变成 PASS。

本机 2026-12-12 已实跑的 `native-r1`、`native-r2` 均为 PASS，原始证据在
`GitHub/qa-next/activity-island-development-1/`。第二轮含 507 字符的中文与字面 `&` 标题，
只读 EDIT 共 21 行，PageDown 正常滚动；初次显示保留夹具焦点；12 次关闭后资源计数稳定。
空闲与暂停每段 1.6 秒均为 0 CPU 秒、0 来源唤醒/采样/文本重写/定时器消息。
五档原生尺寸与字号均变化、7 个可见控件无交叠。实际 DPI/Windows 版本以最终 `result.json`
和几何数据为准；实体高 DPI 显示器与 Win11 的人工体验留给集成后的实机验收。

Rust 单测覆盖严格记录、代次高水位、profile 隔离、票据身份、无同值通知、坏/未来字节保留、
忙状态和 2000 次并发原子交接；Python 六项回归确认 QA 门槛会识别资源增长/空转、拒绝
覆盖已有回执/构建目录，并拒绝在原工作树内构建。
