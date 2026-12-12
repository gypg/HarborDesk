# Harbor widget style

公共样式层已接入 `calendar-widget` 与 `countdown-days`。原生菜单“公共样式”提供液态玻璃、磨砂玻璃、实心、透明，以及文字/强调/面板颜色、当前外观重置、材质刷新和关闭组件。日历的 8 个主题各自保留外观；原主题、看板和日期规则仍由日历负责。

液态/磨砂使用只读 `IDesktopWallpaper` 获取显示器、壁纸路径和铺放模式，通过 Windows GDI+ 解码，并由 Rust 对干净静态壁纸做折射/色散或双向模糊。绘制缓存上限为 384×284；移动、尺寸和壁纸通知使其失效。实心用 GDI 绘制准确 `panelColor`；透明使用原生色键。壁纸不可用时玻璃回退透明，菜单显示实际后端。高对比度开启时沿用系统窗口及文字颜色。

这里使用静态壁纸背景，动态壁纸、窗口/图标场景采样和 Lume GPU 光学效果的视觉对齐仍在后续范围账中。原生编辑框、列表和普通按钮保留系统交互表面；日历日期格与标签使用公共样式画笔。

偏好位于各组件原目录下独立的 `widget-style-v1.json`，默认 `enabled=false/placed=false`。正常显式打开组件后保存启用及实际位置；`run_restored()` 只恢复已启用记录。用户关闭保存禁用，`native::SHUTDOWN_MESSAGE` 用于宿主退出并保留启用。旧 `v1/v2` 数据和布局文件的编解码与保护由原组件负责，公共层只打开自己的样式文件。

版本、组件类型、主题槽数、RGB、位置、尺寸和 DPI 均严格验证。损坏、空、未来或未知字段的记录会被保留，显式打开可继续使用只读默认外观。保存持有 OS 写锁，核对精确原始字节，在临时文件落盘后再次核对，再原子替换；同值保存也核对快照。运行时应用或保存失败会回退材质与原生透明状态；错误显示在菜单。

原 `widget-layout` 继续管理锁定与缩放。两组件的缩放菜单同步公共样式的实际尺寸；显式打开时先采用旧布局缩放，再记录实际尺寸，从而兼容旧版本对布局文件的修改。

单 crate 接入顺序：创建原菜单 → `native::append_menu` → 创建 HWND → `attach_default`（隐藏测试用 `attach_in/attach_memory`）→ `activate`。WndProc 先交给 `handle_message`；日历主题变化调用 `set_profile`，布局调整后调用 `remember_bounds`。宿主结束可发送 `SHUTDOWN_MESSAGE`。这些操作只作用于调用方拥有的 HWND。

定向验证入口为副本 `tools/widget-style42-qa/run.py` 的 `check/test/build/native/recovery`；离线 Cargo 使用工具链 LLD、`-j2`，libtest 为两线程，隐藏验证在独立非输入桌面运行。可操作的示例是 `calendar42`、`countdown42`；`--check` 运行隐藏材质矩阵，`--restore` 按启用状态恢复。
