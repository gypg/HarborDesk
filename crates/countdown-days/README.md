# 倒数日面板

独立 Win32 组件 `harbor-countdown-days`，公开 `run()` 和 `self_check()`。支持最多 128 条带标题、公历日期的事件；日期输入严格为 `YYYY-MM-DD`，非法日期不会进入模型。日状态按本地公历自然日显示为“还剩 N 天”“今天”“已过 N 天”。每 30 秒重新采样 `GetLocalTime`，跨本地午夜更新列表。

## 行为来源

- 日期类型、范围、Gregorian 闰年规则和有符号自然日差复用 `harbor-calendar-widget::Date`，特别是 `Date::days_until`。
- 本地日期作为 UI 今日来源，参考 `crates/calendar-widget/src/state.rs` 的本地日期状态方式；独立窗口、键盘焦点、DPI 与布局菜单结构参考 `crates/clock-widget/src/win32.rs`。
- 窗口控件始终按逻辑 `600×430` 客户区排布，物理缩放只应用于控件定位一次；事件列表标题复用共享 `Heading` 22 DIP 字体与 42 DIP 高标题槽，静态文字与背景使用系统窗口颜色。
- 单实例使用 `harbor_widget_layout::instance::acquire`，并持有 `Instance::Owner(File)` 至窗口退出。
- 锁定与五档缩放使用共享 `Kind::CountdownDays`，偏好单独保存于 `%LOCALAPPDATA%\HarborDesk\WidgetLayout\countdown-days-v1.json`。
- 配置版本、边界验证、快照一致性和原子替换参考同仓日历/布局 sidecar 约定；不读取旧时钟 `HarborDesk/Clock/clock-v1.json`。

## UI 自动化控件

| ID | 语义 |
| ---: | --- |
| 4800 | 事件列表；选择行后填充编辑字段 |
| 4801 | 标题编辑框 |
| 4802 | `YYYY-MM-DD` 日期编辑框 |
| 4803 | 从编辑字段新建 |
| 4804 | 保存选中事件修改 |
| 4805 | 删除选中事件 |
| 4806 | 保存/验证/只读状态 |
| 4807 | 键盘提示 |
| 4808 | 事件列表标题 |
| 4809 | 标题字段标签 |
| 4810 | 日期字段标签 |

`Ctrl+N` 开始新建，`Enter` 激活默认的保存按钮，列表聚焦时 `Delete` 删除选中事件。窗口类名固定为 `HarborDesk.CountdownDays.v1`。菜单沿用布局组件的锁定 ID `4700` 与缩放 ID `4710..=4714`。

## 磁盘 schema

路径：`%LOCALAPPDATA%\\HarborDesk\\CountdownDays\\countdown-days-v1.json`

```json
{
  "version": 1,
  "next_id": 2,
  "events": [
    { "id": 1, "title": "春节", "date": "2025-01-29" }
  ],
  "position": [-1280, 360]
}
```

`position` 也可为 `null`。事件 ID 单调递增、不复用；事件按创建顺序保存。配置损坏、包含非法日期或使用不支持版本时保持原字节并以只读状态打开。保存使用同目录临时文件、跨进程写锁、原快照复核与原子替换；无状态变化时不写入。

## 离线测试

```powershell
cargo test -p harbor-countdown-days --offline
```
