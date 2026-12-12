# .45 图标收纳验证入口

工作副本：`F:/project/codex/rust桌面美化/workcopies/goal39-organizer-parity/organizer45-20261212/HarborDesk`。
独占证据：`F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/organizer45-runtime-cd911b3b2672`。

基线最初来自 S39-1。S39-2 发布后只精确合入 `native.rs` 的 default/NCDESTROY 释放借用修正，`baseline39-2.json` 保存 920 文件哈希及唯一差异；当前旧原生文件与 S39-2 逐字节相同。S39-2 声明 tree 为 `d56f4076e35d3723de556ceb07e9626055ca48524a044312c802245cb0d115cb`。

白名单是 `crates/icon-collections/**` 和本目录。新入口是该 crate 的 `src/bin/organizer45.rs`，Cargo 自动发现二进制。根 Cargo 两文件及 Dock 沿用 S39-2。

## 复跑

从工作副本根目录执行；每个 attempt 使用新名称，保留原始 stdout/stderr、退出与 Job 回执。LLD、RUSTC 代理、独占 target 和两线程由 context 固定。

```powershell
$ctx = 'F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/organizer45-runtime-cd911b3b2672/context.json'
python -B tools/icon-collections45-qa/verify.py --context $ctx --phase test --attempt rerun01
python -B tools/icon-collections45-qa/verify.py --context $ctx --phase build --attempt rerun01
python -B tools/icon-collections45-qa/verify.py --context $ctx --phase native --attempt rerun01
```

原生 QA 使用 `--check 新QA目录`，其中所有写入源都是新建的 User/Public 适配器目录。运行真实窗口消息、实际归档/还原/改名/.lnk、完整与不完整快照、通知防抖、并发冲突、v1→v2 迁移、未来版本保护、创建失败回滚及 SC_CLOSE。窗口保持隐藏，拖动通过自建 HWND 消息完成。真实 User/Public Desktop 只读扫描只保存数量和错误数。

跨进程重启的两步按顺序执行。首次验证时使用：

```powershell
python -B tools/icon-collections45-qa/verify.py --context $ctx --phase restart-write --attempt final
python -B tools/icon-collections45-qa/verify.py --context $ctx --phase restart-read --attempt final
```

这两步共享证据目录下的 `restart-process`，写入端要求其尚不存在。再次复跑时复制 context 到新的独占 QA 目录，并把 `run` 和 `target` 指向该新目录；这样保留原重启数据和回执。

验证分组是 Rust 43 项；沿用 .39 回归 50 项；桌面适配与文件 22 项；v1 迁移 3 项；.45 原生 54 项。后四组共 129 项，计数与名称清单在 `native-final/scenario/result.json`。每个阶段先挂起进程，再分配专属 Job，最后恢复；构建硬超时 900 秒，原生 90 秒，退出等待 5 秒，核对 Job 空、前台与输入桌面一致。

完成五阶段后可运行 `deliver.py --context $ctx --attempt final`。它校验冻结源、白名单、每轮已测源码、真实 EXE 哈希和全部回执，再独占创建 `source_hashes.json` 与 `delivery.json`。总树哈希采用 UTF-8、按路径字符串排序的 `path + NUL + sha256 + LF`。原失败保存在 `test-first`、`test-second` 和 `native-first`。

## 用户入口

```powershell
$exe = 'F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/organizer45-runtime-cd911b3b2672/target/debug/organizer45.exe'
& $exe
```

无参数进入实际 User/Public Desktop 收纳。状态位于 LOCALAPPDATA；扫描和自动维护只写状态，实际文件操作由用户菜单及确认触发。指定目录入口继续保留 .39 的本地操作方式。受控适配器入口：

```powershell
& $exe --controlled '绝对状态目录' '绝对User来源目录' '绝对Public来源目录'
```

三个目录须已存在。原生菜单提供独立集合、标签、图标/列表、锁定、大小、间距、名称、强调色、材质和真实文件操作。标题区长按后拖动标签；标题把手移动整组，松到另一窗标题区合并整组。关闭默认集合关闭整个模块；再次显式启动恢复显示。

## 01 / 02 对照与尚存差异

01 根目录是 `F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild`：

- `core/organizer/organizer_model.h:8`：集合限制、260×680、材质、锁定及图标参数；`organizer_model.cpp:184`、`:199`、`:225`、`:253`：宿主提升、合并、分离、重排。
- `apps/shell/organizer_session.cpp:1683`：每顶层集合独立 Entry/HWND；`:1963`：跨窗合并投递到目标消息队列；`:1983`：重绑保持原 HWND；`:2008`：默认模块关闭及引用处理。
- `platform/windows/organizer/desktop_organizer_source.cpp:28`、`:45`、`:56`、`:103`、`:138`：快捷方式 RAWPATH、双 Known Folder、完整非递归快照、250 ms 防抖、30 秒对账。
- `core/organizer/desktop_organization.cpp:62`、`:78`、`:98`、`:118`：只接受完整快照、移出保持、新增基线及自动引用清理。
- `platform/windows/organizer/organizer_view.cpp:154`、`:196`：DIP 视口及图标/列表自绘。
- `platform/windows/widget_ui/native_widget_window.cpp:121`：先清空句柄再 DestroyWindow；`:460`：关闭投递动作；`:462`：清理 NCDESTROY；`:466`：默认处理。当前参考文件共 498 行，对照采用这些实际行号。

02 根目录是 `F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard`：

- `Controller.cs:61`、`:1149`、`:1221`：单 Board、唯一引用归属及分组移动；`:1701`、`:1782`：User/Public Desktop 来源。
- `DesktopWatcher.cs:28`、`:38`、`:63`：双来源 FileSystemWatcher、2.5 秒防抖，仅 Created/Renamed 补录。
- `BoardWindow.cs:324`：关闭转折叠；`:1039`、`:2843`：页内重排及 WPF 拖动；`GlassWindow.cs:161`：关闭时停止实时模糊计时器。

Lume 的多窗口/异步合并是本轮功能基准；GlassBoard 的单 Board/WPF 关闭语义与该目标不同。两者均无 Rust RefCell 实现，重入修复以本轮 SC_CLOSE 同步嵌套、独立宿主存活和最后消息循环退出的真实实验验证。

外观采用真实系统 Accent 合成与 GDI，回执记录 `system-accent` 或兼容后端。它与 Lume 独立光学材质引擎的像素外观仍有差异。真实桌面本轮完成只读扫描，实际桌面写入验收另列；受控来源已验证真实文件和快捷方式操作。本轮功能与旧单面板 50 项分别记账，全 ORG 外观闭合状态继续保留。
