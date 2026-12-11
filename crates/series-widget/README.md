# HarborDesk 重复待办窗口（.17）

这是独立的原生 Win32 crate。它只读 `harbor-todo-core` 的活动源任务，调用
`harbor-task-series::SeriesStore` 保存旁路重复规则和日期例外；不会把投影任务
写回 `tasks-v1.json`，也不会为一次投影创建新的任务记录。

## 公共入口

```rust
harbor_series_widget::run()?;
harbor_series_widget::run_date("2026-12-11")?;
harbor_series_widget::self_check()?;
```

`run()` 使用本地今天，`run_date` 使用严格 `YYYY-MM-DD`。窗口类为
`HarborDesk.TaskSeries.v1`。按 profile 和查询日期持有独立实例锁：同一日期的
重复启动只激活已有窗口，不会清空该窗口的未保存草稿；不同日期使用不同窗口、
位置和布局偏好。

## 稳定控件 ID

| ID | 控件 | 用途 |
|---:|---|---|
| 5701 | STATIC | 标题 |
| 5702 | STATIC | 查询日期标签 |
| 5703 | EDIT | 查询日期，`YYYY-MM-DD` |
| 5704 | BUTTON | 查询日期 |
| 5705 | STATIC | 源任务标签 |
| 5706 | COMBOBOX | 活动且有截止日期的源任务 |
| 5707 | STATIC | 规则频率标签 |
| 5708 | COMBOBOX | 每日 / 工作日 / 每周同星期 / 每月同月日 |
| 5709 | STATIC | 间隔标签 |
| 5710 | EDIT | 每日、每周或每月的正整数间隔 |
| 5711 | STATIC | 结束日期标签 |
| 5712 | EDIT | 可空的包含式结束日期 |
| 5713 | STATIC | 投影状态 |
| 5714 | BUTTON | 保存规则 |
| 5715 | BUTTON | 取消草稿，恢复已保存规则 |
| 5716 | STATIC | 日期投影标签 |
| 5717 | LISTBOX | 只读日期投影列表 |
| 5718 | BUTTON | 完成一次 |
| 5719 | BUTTON | 跳过此日 |
| 5720 | BUTTON | 撤销当天例外 |
| 5721 | STATIC | 状态/竞争反馈 |
| 5722 | STATIC | 键盘提示 |
| 5723 | BUTTON | 停用已保存重复规则，保留 v1 源任务（扩展 ID，不在 5701–5722 外部契约内） |

按钮和可编辑控件使用标准 Win32 Tab / Shift+Tab / Enter 行为。窗口菜单继续
使用共享 `Kind::TaskSeries` 的锁定和 75%、100%、125%、150%、200% 档位。
缩放、位置、实例锁和日期目录都在 profile 私有的 `TaskSeries/Date/` 下保存。

## 规则与日期操作

- 只展示 `deleted == false`、`completed == false` 且有 `due_date` 的源任务。
- 每日、工作日、每周同星期、每月同月日分别映射到固定 API 的
  `Daily`、`Weekdays`、`Weekly`、`Monthly`；结束日期为空表示无结束日期。
- 保存通过 `SeriesStore` 的 revision CAS。源任务列表或 series sidecar 在操作中
  竞争时显示明确错误并保留当前草稿和上一次成功列表，不把错误显示成空列表。
- “完成一次”和“跳过此日”只写当天 `Done` / `Skip` 例外；“撤销当天例外”用
  当前源任务与日期调用 `clear_exception`。重复规则本身和 `tasks-v1.json` 均不被
  修改，投影锚点只出现一次。

每周规则沿用源任务的星期，每月规则沿用源任务的月日。月末遇到较短的月份时取当月最后一天，下个长月份恢复原月日。

开发隔离验证使用外部 harness 传入临时 `LOCALAPPDATA`，不会写用户配置；停用按钮
只删除旁路 rule，保留 `tasks-v1.json` 中的 v1 源任务。
