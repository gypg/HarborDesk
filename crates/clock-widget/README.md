# 时钟与倒计时 .40

已有 Dock「面板 → 时钟与倒计时」和 `HarborDock.exe --clock` 接入本 crate 的 `run()`。时钟窗口菜单提供 Lume、GlassBoard 两套样式和「外观与实例」；独立启动器为 `cargo run --offline --locked -j2 -p harbor-clock-widget --example clock40 -- --run`。

Lume 保留原版 12 个配置槽及顺序，活动样式为福利叠字、Mond、Inside Dream、简约秒钟、大日期、经典指针、数字方卡、极简指针、方形指针、城市方卡。Seven Segment / Pixel 退役槽保留；加载旧选择时按原版控制器切到 Simple，两个槽的配置仍完整保留，读取时不改文件。旧 `legacy_size` 为 320×152 文字钟和 152×152 方卡，当前为 400×190 / 190×190。

GlassBoard 目录提供原版 13 种布局，包含分栏数字、宽距星期、日期海报、纵向数字、细线指针、日程轨道、衬线杂志、等宽电子和横向日历。其日期开关、12/24 小时制、字体、28–100 字号、文字阴影和颜色/透明度均有实际渲染输入。Lume 字体采用系统字体回退；城市方卡显示 Windows 本地时区名称。

外观编辑区可操作 50–300% 全部 26 档缩放（每 10 一档）、三种材质、#RRGGBB 颜色和 0–255 透明度；「应用外观」同时保存这些字段。X/Y 输入配合「应用位置」，菜单可居中、水平居中、锁定以及重置当前样式外观。时钟画布按选择比例重排并重新生成字体；倒计时和编辑控件保持各自逻辑尺寸，再随显示器 DPI 和工作区适配，50% 时仍可操作。工作区过小时按比例适配，保存的缩放值不改。

None 保留原生面板底色。Liquid / Frosted 在窗口上申请 DWM blur，同时绘制两种不同的原生 GDI 材质底板，DWM 失败仍有可用回退。Lume 的独立光学材质库不在 S36 依赖中，此实现没有复制其折射引擎。GDI 字体抗锯齿和部分透明度使用底板混色；透明度 0 完全不绘制墨迹。

「新建时钟」支持最多 16 个独立实例，每个实例有自己的 UI 线程、外观、位置、锁定、缩放和倒计时。「关闭本时钟」释放本实例；下一次新建复用该槽的新代次目录，旧数据原样保留。「隐藏全部并退出（下次恢复）」保存当前活动组，下一次启动恢复整组。隐藏整组不改变倒计时的 UTC 截止时间。第一实例在显式启动时重新打开，其余被关闭的实例不恢复；正常进程退出或异常退出时，活动实例在下次启动恢复。

数据位于 `%LOCALAPPDATA%\HarborDesk\Clock`：

- `clock-v1.json` 继续保存原有计时 wire schema（截止毫秒、暂停余量、最近时长、回退位置），S36 可读。
- `clock-appearance-v1.json` 独立保存版本 1、Lume 的 12 个槽、GlassBoard 的 13 个槽及活动选择。
- `clock-instances-v1.json` 独立保存 16 槽活动/关闭/隐藏状态及代次；额外实例位于 `instances/slot-N/generation-N`，使用同名数据文件。
- 原 `HarborDesk\WidgetLayout\clock-v1.json` 仅在第一实例尚无外观文件时读取。原 75 / 125% 布局按 Lume 四舍五入规则迁移到 80 / 130%，不写回旧布局。

读取不创建偏好文件。已有外观文件即为权威，空文件、空对象、未知字段、损坏或未来版本进入只读，不回退到旧布局覆盖。各文件保存都在持久 OS 文件锁下逐字节检查快照，再同目录写临时文件、刷盘、原子替换；同值保存也检查快照。并发旧快照、外部重排 JSON 或删除原文件均拒写。外观写入失败恢复之前实际窗口矩形并保留输入草稿；倒计时仍是写盘成功后才更新状态。

复验入口位于 `tools/clock40-qa/run.ps1`，自动设置独立 target / LOCALAPPDATA / TEMP 和工具链内置 LLD：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\tools\clock40-qa\run.ps1 -Mode test
powershell -NoProfile -ExecutionPolicy Bypass -File .\tools\clock40-qa\run.ps1 -Mode native
powershell -NoProfile -ExecutionPolicy Bypass -File .\tools\clock40-qa\run.ps1 -Mode restart
```

`test` 为本 crate `--all-targets`、离线锁定、`-j2`、libtest 两线程；`native` 严格传 `--self-check` 创建隐藏窗口；`restart` 用两个独立进程读写每次新建的私有目录，验证关闭、亚秒暂停和外观重启恢复。自检只向自己的隐藏 HWND 发送消息，不注入键鼠或修改桌面设置。命令、环境、进程号、源文件 SHA256、日志与退出码均在 `tools/clock40-qa/receipts`。
