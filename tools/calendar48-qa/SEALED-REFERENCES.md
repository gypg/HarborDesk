# .48 参考源码与语义

01 Lume：`F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild`。

- `platform/windows/calendar/calendar_renderer.cpp:377` 起 `DrawTimeGrid`：Day/Week 按周起始构造日期列，分离全天项，画 24 小时网格、开始/结束时间与重叠 lanes；`:423` 首次定位到较早事件/当天时间/08点之前；`:462` 裁剪可点击范围，`:465` 起今天列画当前时间。
- 同文件 `:521` 起 All：从 today 起 14 个日期中选未完成、endAt > now 的最早定时任务；`:550` 起所选日任务；`:605` 起近期两周清单，排除已完成和已结束任务。
- `platform/windows/calendar/calendar_todo_draft.cpp:21` 起改变起点保留时长，`:48` 起 Build 校验标题、起止时间并提交修改过的重复规则。.48 编辑器直接消费完整起止输入，校验正时长，编辑重复源，完成按钮只作用于所选一次。
- `platform/windows/calendar/calendar_todo_editor.cpp:16` 起字段和重复选项；`:148` 起原生编辑窗口；原版在共享 todo schedule 内保存绝对时间，本 Rust 共享 todo-v1 没有该字段，因此使用按 UUID 关联的严格版本侧车，时间采用本地民用日期+分钟及正时长，系统校正后重新采样本地时间。
- `core/calendar/calendar_types.h:84` 的 WeekStartsOn 保持 .38 规则：Spacious/Island 周一，其余主题周日。
- `platform/windows/widget_ui/native_widget_window.cpp:462` 在默认 NCDESTROY 前清理状态。.48 沿用 .42 的先释放借用再 DefWindowProc 原则。

02 GlassBoard：`F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard`。

- `WidgetWindow.cs:3048` ToggleTodos；`:3064` AddTodo；`:3082` UpdateTodos；`:3108` TodoRow 的完成勾选在 `:3124` 通过 M.Todos.SetDone 写回同一 ID。
- `WidgetWindow.cs:1829` 起时钟闹钟设置处理 HH:mm 和每日重复；这是时钟入口。未找到与 Lume 日历 Day/Week 小时网格、All 近期两周/下一项对应的日历板实现。
- `GlassWindow.cs:161` 先释放材质循环再 base.OnClosed；`WidgetWindow.cs:816` 用户关闭与宿主退出区分保留。

最小实验：calendar48 --check 创建真实隐藏日历与编辑窗口，通过 WM_COMMAND 填写和保存起止时间，在共享 tasks-v1.json 中验证 UUID，在 calendar-schedule-v1.json 中验证同一 UUID；走 8主题×4视图，Day/Week 使用产品实际 GDI 时间轴读回。再用同一行测试完成重复一次、午夜/时钟回拨保留草稿、并发新时间拒写、重载后保存和窗口关闭重建；SC_CLOSE 从队列经实际消息循环自然到 WM_QUIT。--process-seed/--process-read 在独立进程验证重启读取不改变数据字节。

复验增加了真实轴坐标双击和起止字段读回；5档继承布局缩放逐档验证内存偏好、磁盘偏好和轴窗口边界；每分钟刷新保持手动滚动。所有测试运行于从未切换为输入桌面的私有 Windows desktop，GDI 背景使用继承 .42 的确定性测试图案，图案并非产品壁纸设置。
