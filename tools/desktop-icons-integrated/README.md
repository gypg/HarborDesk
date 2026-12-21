# 桌面图标管理的 .32/.31 独立 Dock 叠加

当前基线为 `island31-development-1/development31-final-r2/HarborDock.exe`：

- EXE SHA256：`e027d97515fb4c110a069b633f5d906ef6dfa3d99d51c34ba4fe19cfb22bfb0e`
- `island31-source.zip` SHA256：`566cff7d191a6548a5c5b8b184f70a8fe4530c95a9b0423b764604c3e7d9a524`
- `source31-manifest.json` 的 836 个文件逐字节核对后才提取叠加。
- 图标模块归档 SHA256：`baaaa4860e701a0e9292d8e6894b982597483f6a8129b13cd0afa5515a6c37e5`

叠加 EXE 自报 `.32`，证据类型为 `development_integration_on_31`。最终结果见产物中的
`development.json` 和 `native-final/result.json`。旧 `.30` 试验保留在父目录，工具的
`--baseline 30` 维持原契约；本轮 `.32/.31` 使用独立 `on31` 子目录和明确的 `--baseline 31`。

## 产品入口

- 原生“面板”菜单 **175「桌面图标管理」**，控制中心图标右键通过同一 `PANELS` 映射继承。
- **174「活动小岛」**在新 `.32` 和回退 `.31` 中均按原 ID 保留；现有面板、外观、音乐、频谱 ID 保持原值。
- `HarborDock --desktop-icons` 打开管理子进程；`--desktop-icons-check` 运行内存 Shell 自检。
- `--help` 列出两个 CLI，原生操作说明解释明确点击、关闭恢复和旧记录恢复。
- 配置固定为 `%LOCALAPPDATA%/HarborDesk/DesktopIcons`，要求 `LOCALAPPDATA` 为绝对路径。
- 管理窗口类 `HarborDesk.DesktopIcons.v1`；`0x5701..0x5707` 分别为隐藏、显示、恢复、刷新、关闭、状态、说明。

只运行 Dock 或只展开菜单不创建图标 profile。打开管理窗口创建独占锁文件；没有明确修改时不创建恢复 WAL 或偏好。
故障后旧 WAL 在重开、关窗和旧 `.31` 运行期间保留原字节/mtime，用户明确恢复后结束事务。
损坏和未来版本记录也分别运行 `.31→.32→.31` 并核对字节/mtime。
持有冲突、坏/未来记录和外部改写保留内容；Shell 不可用时显示原因并禁用修改。
本次隐藏、显示、恢复、Explorer 生命周期变化全部通过显式文件 Shell 夹具验证。

## 制作和编译

`$w` 指向工作树，`$n` 指向 `GitHub/qa-next`。下面命令只写新产物目录：

```powershell
$w = 'C:\Users\GYP\.codex\worktrees\harbor-night9\HarborDesk'
$n = 'F:\project\codex\rust桌面美化\GitHub\qa-next'
$r = "$n\desktop-icons-integrated-reproduce"
python -B -X utf8 "$w\tools\desktop-icons-integrated\prepare.py" `
  --base "$n\island31-development-1" `
  --module "$n\desktop-icons-development-1" --out $r --baseline 31
Set-Location "$r\source"
cargo build -p harbor-dock-preview -p harbor-desktop-icon-visibility --offline -j 2 --target-dir "$r\target"
# 首次仅解析本副本新增的本地 crate；之后均使用 --locked。
cargo test -p harbor-dock-preview -p harbor-desktop-icon-visibility --locked --offline -j 2 --target-dir "$r\target"
```

保存普通 EXE 后，用同一源码另外编译 QA Dock 和模块错误返回器：

```powershell
cargo build -p harbor-dock-preview --features desktop-icons-qa --locked --offline -j 2 --target-dir "$r\target"
cargo build -p harbor-desktop-icon-visibility --features qa-fixture --locked --offline -j 2 --target-dir "$r\target"
```

`desktop-icons-qa` 只增加一个显式环境注入：`HARBOR_DESKTOP_ICONS_QA_FIXTURE=绝对合成 JSON 路径`。
QA 子进程从真实 Dock 继承这个环境块并走原有 `--desktop-icons` 调度。
普通 EXE 编译掉文件 Shell 注入入口。

精确私有桌面登记 `HARBOR_DESKTOP_ICONS_QA_DESKTOP=HarborCaptureQA-<32 hex>` 供普通/QA 原生窗口的隔离验收：
只有当前线程桌面名称完全匹配、且不同于输入桌面，才在第一个 HWND/COM 之前隔离本线程 IME。
普通未登记启动保留输入法。该策略对应此前截图组件对未激活桌面的处理。

## 原生复验

交付目录的 `qa-support` 固定保存复用的 `capture_panel_smoke.py`、`p1_window_smoke.py` 和旧图标窗口事务脚本，
文件哈希列在 `development.json`。辅助程序只在其自建 Job、私有桌面和每进程独立环境块内工作。

```powershell
$r = "$n\desktop-icons-integrated-1\on31"
python -B -X utf8 "$w\tools\desktop-icons-integrated\smoke.py" `
  --exe "$r\final-bin\HarborDock.exe" `
  --fixture-exe "$r\final-qa-bin\HarborDock.exe" `
  --module-fixture-exe "$r\final-qa-bin\desktop-icons-fixture.exe" `
  --previous "$n\island31-development-1\development31-final-r2\HarborDock.exe" `
  --support-root "$r\qa-support" --out "$r\native-reproduce" --baseline 31
python -B -X utf8 -m unittest discover -s "$w\tools\desktop-icons-integrated" -p test_integrated.py -v
```

核心用例核验真实弹出菜单、高亮/Enter 派发、真实子进程与正常退出、Tab/Shift+Tab/Esc、
未打开/打开关闭只读、原生 Shell 劣化、明确恢复后退出、旧/新/旧 WAL 保留、独占冲突、
坏/未来配置、外部选择/新 Explorer、外部文件改写、CLI 参数边界和相邻主题/面板。
输入消息仅发送至自有 HWND；键盘状态只在未激活桌面的自有线程队列中调整并恢复。

`--probe-accessibility` 为独立观察项：`IAccessible::accDoDefaultAction` 的 S_OK 只有在真正出现子窗口时才算成功。
当前保留的诊断中它返回 S_OK 但未启动窗口；投递鼠标消息也未派发命令。这两项不替代已完成的原生菜单键盘证据。
物理鼠标未运行，当前桌面未激活，个人 Shell 修改/恢复仍待专用账户。

父目录的 `native-1..5` 保留 `.30` 开发失败；`.32/.31` 的每轮单独保存在 `on31`，
最终回执将核心用例和可访问诊断分列。
其中原消息框断言写死 ID 1，实机单按钮实际为 ID 2，驱动已改为查找自有 PID 下唯一启用的 Button。
刻意破坏 QA 桌面登记的负向测试由同源码模块运行器通过 stderr 返回，避免为无效登记创建 IME 消息框；
其证据层次单独记为 `same_staged_library_qa_module_guard`。

## 最小补丁和来源

`export.py --out "$r"` 导出 `desktop-icons-on31.patch`，在原 .31 ZIP 的新副本执行 `git apply --check` 和应用回读。
原有文件只改根 manifest/lock、Dock manifest、`main.rs`、`actions.rs`、`window.rs` 的帮助字面量；
新增图标 crate 和 `desktop_icons.rs`。逐字节检查其他基线文件，音乐/频谱/活动小岛 crate 源码保持原归档字节。

01 Lume：`native-rebuild/apps/shell/desktop_icons_session.cpp` 的 `HandlePage/Apply/Shutdown` 与
`apps/shell/desktop_service_lifecycle.cpp`；菜单是明确设置服务，停用/退出进入恢复。
02 GlassBoard：`src/GlassBoard/Controller.cs` 的桌面图标菜单分支与 `Program.cs` 的 Recover/RestoreOriginal；
隐藏可以作为跨重启保留的偏好。两者均无本模块相同的公开 COM + profile WAL 契约。
具体路径、哈希和行号沿用图标模块的 `references.json`，本次另记入口/IME 对照文件的哈希。
