# harbor-dock-theme

Dock 的应用内配色与显式持久化。`Preset::{DarkViolet, LightBlue}` 是深紫夜色与浅蓝晨光；`None` 是恢复原版。配色独立于透明、磨砂、液态材质和启动位置。

```rust,no_run
use harbor_dock_theme::{Store, Preferences, Preset};
let mut store = Store::open()?;
let saved = store.prefs();
store.save(Preferences(Preset::DarkViolet))?;
store.clear()?;
# Ok::<(), harbor_dock_theme::Error>(())
```

`Store::open_in(绝对目录)` 可用于隔离 profile。`prefs()` 返回缓存；`read()` 刷新并返回 `Result<Option<Preferences>, Error>`。打开、读取和缺省清除不创建目录。相同设置保留原字节、mtime 和文件身份。`Error::Conflict` 后必须重新读取并让用户再次操作，保存失败不会自动重试用户意图。

唯一配置为 `%LOCALAPPDATA%/HarborDesk/Theme/dock-theme-v1.json`：

```json
{"version":1,"theme":"dark_violet"}
```

另一配色为 `light_blue`；显式清除已有文件保存 `theme:null`。缺字段、重复字段、未知字段、损坏、超量文件及非 1 版本返回错误并保留字节。保存采用永久 `.dock-theme-v1.lock`、250ms 有限等待、快照核对和同目录临时文件。Windows 使用 `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)` 提交。跨进程原子性适用于遵守该文件锁的写入者；任意不使用文件锁的外部编辑仍存在最终核对与替换之间的系统级竞态。

`palette(saved, system_colors)` 返回可复用的 RGB 和底板 alpha。无偏好且非高对比度时返回 `None`，窗口可完整使用原版绘制。`SystemColors` 注入系统窗口/文字/选中色，高对比度优先于保存配色；不保存系统配色。`Palette::overlay_plate` 供 CPU 兼容路径使用，GPU 使用同一组颜色并在图标之前叠色。普通透明材质不添加底板；高对比度使用系统实色。图标、位置、缩放和命中几何保持独立。

参考依据（相对本机参考库）：

- `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/dock/dock_window.h:16` 的 `DockAppearance` 及 `apps/shell/dock_session.cpp:434` 的 `Look`：材质/几何/倒影独立；这个结构本身没有应用配色字段。
- 同项目 `core/application_settings/service.cpp:158`、`preferences_codec.cpp:48` 和 `ui/settings-account-protocol.js:27`：只接受 `dark-violet` 与 `light-blue` 并保存应用偏好。它的界面主题不直接给 Dock 底板染色，因此本 crate 借用两值选择与独立偏好的设计，不声称沿用其 Dock 配色代码。
- `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/MenuTheme.cs` 的 `Colors/Palette/Apply` 与 `DockWindow.cs:930,1241`：配色跟随浅深色、材质色调和透明度，并刷新已存在菜单；`GlassWindow.cs:922` 把填充应用到真实 `Surface.Background`。借鉴实际底色与文字对比度的分离；HarborDock 仍使用系统原生菜单，以保留系统高对比度行为。
- 存储代码从 HarborDesk 已验证的 `dock-appearance` 派生，保留 AGPL-3.0-only；采用独立的文件名、字段和锁。

W 不接根工作区。在独立的 `.29` 集成源码中测试：

```powershell
$env:CARGO_BUILD_JOBS='2'
cargo test --offline --locked -p harbor-dock-theme -j2
```

单测均在自有临时目录中验证，包括 Unicode、双进程竞争、损坏/未来配置、同值不重写、有限锁等待、原子替换失败清理、profile 隔离、纯像素叠色和注入高对比度。
