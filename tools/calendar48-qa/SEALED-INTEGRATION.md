# 日历 .48 交付

可集成源码位于 `F:\project\codex\rust桌面美化\workcopies\goal40-calendar\calendar48-20261212\HarborDesk`。本批产品增量为 `integration-files.txt` 中的 12 个 `crates/calendar-widget/**` 文件，base/new SHA256、长度、绝对路径见 `changed-files.json`。没有新增 crate 或依赖。

## 累计基线

输入为只读 S40 的 936 个文件，再叠加冻结 .42 的 22 个精确产品文件。组装后的 949 文件清单为 `assembled-baseline.json`，逐文件原字节位于 `assembled-baseline/`；该快照是本批 diff 的基线。主线已有 .42 时，只集成本批 12 文件。

组装时根 Cargo.toml 只增加 widget-style workspace member；Cargo.lock 只增加本地 harbor-widget-style 包及 calendar/countdown 的依赖边。与 S40 的 TOML 语义比较记录在 `baseline-audit.json`，S40 的 icon/clock 内容保留。主线尚未累计 .42 时，先按 `.42` 原 manifest 合并其产品白名单；Cargo 文件继续按成员/包/依赖边合并。`.48` 对组装后的根 Cargo.toml/lock、widget-style、countdown 均无进一步改动。

## 真实入口

已构建入口：`tools/calendar48-qa/target/x86_64-pc-windows-msvc/debug/examples/calendar48.exe`。无参数打开原生日历，`--restore` 按已有 placed/enabled 恢复规则启动；现有 calendar38/calendar42 入口链接同一日历实现。主面板增加“新建日程”“编辑日程”“完成/撤销”；选择列表行或日程轴块后可编辑/完成，双击直接打开编辑窗口。编辑窗口提供标题、全天日期、起止时间、备注和重复选项。

- Day/Week 是原生小时轴，跨日事件分段显示，按主题周起始排列，重叠任务分 lane；滚轮/滚动条覆盖全天。
- All 从本地今天起展示 14 个日期，并显示下一项或进行中的定时事件；标题栏展示简洁名称和开始时间，列表保留完整起止；过滤已完成、已结束事件。
- 保存复用共享待办 UUID；日/工作日/周/月重复写入已有 task-series，保留其他间隔规则。编辑重复源时标题明确说明作用范围；完成按钮只完成选定的一次。
- 外部任务插入或时钟刷新导致列表重排时，选择按 UUID+发生日期恢复；原项离开范围时取消选择，避免完成其他行。列表保留顶部位置并提供完整时间/标题的横向滚动。
- 月历键盘、待办、黄历、重复任务入口，以及位置/锁定/缩放和 .42 材质恢复沿用现有实现。

共享日期待办仍在 `%LOCALAPPDATA%/HarborDesk/Todo/tasks-v1.json`；重复规则仍在原 task-series 记录。独立 `calendar-schedule-v1.json` 使用 version=1、generation 和 UUID→日期/开始分钟/时长字段。只有侧车 due_date 与任务当前 due_date 相同才消费时间，旧工具更改日期后按全天呈现。时间采用本地民用日期，日历每分钟及 WM_TIMECHANGE/唤醒重新采样当前时间，未设置系统时钟或时区。

空、损坏、未来版本、未知字段、重复 UUID、非法日期和越界时间保持原字节并使编辑入口显示具体错误。写入使用 OS 文件锁、精确旧字节快照、临时文件 sync 与替换前二次核对。原任务和重复规则继续使用已有公共存储 API。

任务/时间/重复规则跨三个文件，保存按阶段提交。若任务已保存而时间或重复规则保存失败，界面保留草稿与同一 UUID，提示未保存的阶段；“重载版本（保留输入草稿）”后可再次保存。故障注入验证重试不会重复创建任务。

## 复验命令与回执

在副本根目录运行：

```powershell
python -X utf8 tools/calendar48-qa/run.py check
python -X utf8 tools/calendar48-qa/run.py test
python -X utf8 tools/calendar48-qa/run.py build
python -X utf8 tools/calendar48-qa/run.py native
python -X utf8 tools/calendar48-qa/run.py style
python -X utf8 tools/calendar48-qa/run.py recovery
python -X utf8 tools/calendar48-qa/readback.py
python -X utf8 tools/calendar48-qa/audit.py
```

run.py 固定对应单 crate `--offline --locked -j2`、Rust 工具链 LLD、自有 target/profile/TEMP。先构建全部 libtest，再于私有非输入 desktop 逐个执行 `--test-threads=2`；114 个实际单测通过，3 个 example 空 harness 不计入测试数量。隐藏 UI 覆盖 8主题×4视图、真实编辑保存/轴双击/完成重复一次、5档缩放、午夜草稿、时钟回拨、冲突重载、坏/未来回退、窗口重建，以及 8 次实际队列 SC_CLOSE→WM_QUIT。.42 隐藏矩阵又通过 8 次 SC_CLOSE，共16次；32份材质读回和16份日程轴读回保留。两个独立进程验证同一 UUID、时间与重复恢复，重启读取前后数据字节相同。

精确命令、最终源码匹配的原始回执与日志见 `verification-summary.json`；所有早期失败回执保留在 `receipts/`，最终摘要区分旧源码回执与当前通过回执。输出哈希见 `evidence-index.json`。参考依据及差异见 `REFERENCES.md`，只读自审见 `REVIEW.md`。

本交付完成日历 .48 的两项补全，P4 的其他组件继续按主线计划记账。
