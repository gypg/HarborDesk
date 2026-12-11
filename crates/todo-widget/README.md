# HarborDesk 待办 / 提醒 Win32 窗口

公开入口：

```rust
harbor_todo_widget::run_all()?
harbor_todo_widget::run_today()?
harbor_todo_widget::run_date("2026-12-11")?
harbor_todo_widget::self_check()?
```

窗口类名依次为 `HarborDesk.Todo.v1`、`HarborDesk.TodayTodo.v1`、`HarborDesk.DayTodo.v1`；全部、今日和按日期视图各自单实例，任务和原子提醒领取则共享 `%LOCALAPPDATA%/HarborDesk/Todo/tasks-v1.json`。日期视图的单实例锁按 `YYYY-MM-DD` 分开，例如 `todo-date-2026-12-11.instance.lock` 与 `todo-date-2026-12-12.instance.lock` 可以同时持有，因此日历入口从日期 A 请求日期 B 时会开启 B 的独立窗口，不会被 A 的已打开窗口吞掉；同一 profile、同一日期的再次请求只激活该日期窗口。锁文件中的 PID 只用于同日期窗口激活，锁句柄负责实际互斥。

日期切换契约：B 请求不会改写或销毁 A 窗口，也不会触碰 A 的编辑控件。A 有未保存草稿时草稿继续留在 A；B 以 B 的筛选日期创建独立编辑上下文。测试覆盖同日期只能一个 owner、不同日期可同时持有锁，以及视图日期的严格路由。

窗口位置通过 `harbor_widget_layout::PositionStore` 保存。全部、今日及每个日期窗口各有自己的 profile 私有目录和 `position-v1.json`；仅用户拖动结束、且窗口未锁定时保存，或用户更改缩放后工作区夹紧确实改变锚点时保存。窗口重开时按保存锚点定位，并由共享布局 placement 将窗口夹回当前显示器工作区。位置 sidecar 的原子提交、writer lock 和损坏/未来版本保护均由共享布局 store 实现。

键盘：Tab / Shift+Tab 前后切换可用控件，Ctrl+S 保存，Ctrl+N 打开新草稿。备注框内 Enter 换行，按钮上 Enter 执行一次，Space 使用标准 BUTTON 激活；已禁用的按钮不会被快捷键触发。

编辑窗的 `重复待办` 原生按钮固定 ID 为 `0x5117`。全部待办视图点击后以
`Command::new(current_exe()).arg("--recurring")` 打开独立的系列窗口；今日视图和
指定日期视图分别以 `--recurring-date YYYY-MM-DD` 传入当前筛选日期。现有编辑窗不
投影系列行，点击成功后状态栏提示“重复项在重复待办中查看”。按钮位于现有第二行
按钮末端，保留既有控件顺序并随五档布局缩放。

布局缩放沿用共享 `widget-layout` 的 75%、100%、125%、150%、200% 档位；内容以 920×700 DIP 基准布置，`placement`/`rescale` 按当前 DPI 和工作区缩放并夹回窗口外框。`self_check()` 会创建三个隐藏原生视图，逐档检查所有控件仍在客户区内，并验证全部/今日/两个不同日期窗口的位置分别保存、重开和夹回工作区；待办窗口不另起后台时钟线程。

STATIC、BUTTON/checkbox 与顶层窗口采用 `GetSysColor(COLOR_WINDOW)` / `GetSysColor(COLOR_WINDOWTEXT)` 的系统配色和透明背景；禁用控件使用系统 `COLOR_GRAYTEXT`，颜色随 Windows 主题及高对比度设置变化。

`control_ids.rs` 导出所有用于自动化的稳定 Win32 控件 ID。编辑已存在的任务时，提醒框以“距现在多少分钟”的显示值便于修改；只要该框内容未被用户更改，保存标题、备注或日期就原样保留存储中的绝对 UTC 毫秒。留空会移除提醒；修改分钟数会从保存操作的当前时刻计算新的绝对 UTC 毫秒。提醒只由可见窗口的轻量定时检查触发：领取先提交到共享存储，再一次性显示“已领取 N 条到期提醒”的聚合状态，不响铃、不创建后台守护进程。

每秒检测任务文件长度、修改时间及稳定文件身份（卷序列号、文件索引），因此等长、同时间戳的原子替换也会触发读取。有效文件变化时刷新列表和未编辑表单；坏记录或未来 schema 会保留上次成功列表及编辑草稿、禁用保存并继续检查，文件恢复有效后自动恢复写入。跨窗口刷新保留脏草稿；同一任务遇到旧 revision 时继续保留草稿与其原始 revision，明确提示冲突。回收站提供独立已删除视图及恢复。

今日视图通过本地日期轮询和 `WM_TIMECHANGE` 更新筛选、标题及空白新建表单的默认日期。跨日刷新保留未保存文本、已选任务及 expected revision；已有编辑中的日期字段不被悄悄改写。固定日期视图不随系统日期变化。模型测试和隐藏原生窗口自测用注入日期跨过闰日验证，不修改系统时钟。

布局偏好使用公开的 `Kind::TodoAll`、`Kind::TodoToday` 与 `Kind::TodoDate`。profile 私有目录分别为 `Todo/WidgetLayout/TodoAll`、`Todo/WidgetLayout/TodoToday`，以及每个日期独立的 `Todo/WidgetLayout/TodoDate-YYYY-MM-DD`；共享布局 API 在目录内管理对应版本化 prefs sidecar、锁和 `position-v1.json`。因此日期 A 与 B 的 zoom/lock 和锚点都有各自的位置存储；全部/今日/日期视图仍共享 `ControlFonts`、DPI 布局与锁定移动处理。

运行 `pwsh -NoProfile -File crates/todo-widget/tools/test-isolated.ps1`，在临时隔离工作区通过 `cargo test --offline` 编译依赖并运行单元、模型、Win32 native-control self-check 与进程竞态测试；脚本运行期间不写仓库中的 Cargo.lock、workspace 根清单或其他 crate。
