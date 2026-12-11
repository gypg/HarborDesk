# HarborDesk task-series（.17 旁路规则库）

独立、无 UI 的旁路规则库。规则以旧 `tasks-v1.json` 中任务的稳定 UUID
为键；投影只读计算，不写回 `tasks-v1.json`，也不把投影 occurrence 落盘。
本 crate 不修改根清单、`todo-core` 或 `todo-widget`。

## 固定 API

```rust
pub struct SeriesStore;

pub fn SeriesStore::open(todo_data_dir: impl AsRef<Path>) -> Result<Self, Error>;
pub fn SeriesStore::read() -> Result<SeriesSnapshot, Error>; // 只读，不创建目录/文件

pub fn SeriesStore::set_rule(
    &self,
    source: &Task,
    frequency: Frequency,
    end: Option<CivilDate>,
    expected_revision: Option<u64>, // None=新建；Some=CAS 更新
) -> Result<SeriesRule, Error>;
pub fn SeriesStore::remove_rule(
    &self,
    source: &Task,
    expected_revision: u64,
) -> Result<(), Error>;
pub fn SeriesStore::set_exception(
    &self,
    source: &Task,
    date: CivilDate,
    state: ExceptionState, // Done 或 Skip
    expected_revision: u64,
) -> Result<SeriesRule, Error>;
pub fn SeriesStore::clear_exception(
    &self,
    source: &Task,
    date: CivilDate,
    expected_revision: u64,
) -> Result<SeriesRule, Error>;

pub fn SeriesStore::project_date(
    &self,
    source_tasks: &[Task],
    date: CivilDate,
) -> Result<Vec<ProjectedTask>, Error>;
pub fn SeriesStore::project_month(
    &self,
    source_tasks: &[Task],
    year: u16,
    month: u8,
) -> Result<Vec<ProjectedTask>, Error>;
pub fn SeriesStore::project_date_from_store(
    &self,
    source_store: &Store,
    date: CivilDate,
) -> Result<Vec<ProjectedTask>, Error>;
pub fn SeriesStore::project_month_from_store(
    &self,
    source_store: &Store,
    year: u16,
    month: u8,
) -> Result<Vec<ProjectedTask>, Error>;

pub fn SeriesSnapshot::visit_range(
    &self,
    source_tasks: &[Task],
    from: CivilDate,
    through: CivilDate,
    visit: impl FnMut(&Task, CivilDate, bool, ProjectionState),
) -> Result<(), Error>;
```

`Frequency` 支持 `Daily { interval_days }`、`Weekdays`、
`Weekly { interval_weeks }` 和无参数 `Monthly`。规则创建时的 `due_date` 作为
历史起始日保存；每次只读投影重新使用源任务当前的 `due_date`。源日期移动后，
Daily/Weekdays/Weekly/Monthly 均按新日期锚定；清空日期隐藏投影；源日期晚于 `end`
时该规则不产生投影。读取不改写旁路库或 `tasks-v1.json`。Weekly 使用当前起始日的
星期，Monthly 以当前起始日的月日为锚点并按目标月份末日夹紧。`end` 与查询边界均含首尾。

`ProjectedTask` 包含源任务、投影日期、稳定 `occurrence_id`、是否锚点
`is_anchor` 以及 `ProjectionState::{Pending, Done}`。`Skip` 例外从投影中
隐藏；`Done` 保留为完成投影；清除例外后恢复默认 Pending。源任务软删或完成
时所有投影隐藏，源任务恢复 active 后重新出现。锚点由规则产生一次，不再额外
拼接同一源任务，因此不会双计。新增 Done/Skip 只接受按源任务当前 `due_date`
重新锚定后实际生成的 occurrence（包括 Monthly 月末夹紧日）；周/月规则的非出现日
不会写入例外。源日期或规则范围变化后留下的旧例外仍可读取，并可通过
`clear_exception` 撤销，即使该日期已不在当前投影范围内。

`SeriesSnapshot::visit_range` 和 `project_range` 共用同一投影循环。前者以 `&Task`
回调，适合日历统计而不复制大备注；后者收集投影后按日期、稳定 occurrence ID 排序。
回调参数为 `(&Task, CivilDate, is_anchor, ProjectionState)`；稳定 occurrence ID
可由源 UUID 与 occurrence 日期组成。

## 文件契约

文件固定为 `<Todo数据目录>/task-series-v1.json`，锁为同目录的
`task-series-v1.json.lock`。文档为严格 versioned JSON：当前 `version` 为
`1`，每条规则含 source UUID、历史起始日、频率、可选结束日、例外和 revision。
`next_revision` 是文档级、持久化且永不回退的单调分配器；缺失字段仅为旧 v1 文件
迁移兼容，首次真实写入时从所有存量 revision 的最大值加一继续分配。删除后重建
不复用旧 revision，故进程重启后的过期 CAS 仍冲突。重复设置相同规则/例外和清除
不存在的例外均不写文件、不改变内容或 mtime。写操作在跨进程互斥内重读最新文档、
校验 expected revision、临时文件写入并原子替换；坏 JSON、未知字段、未来版本、
非法规则均保持原文件不变。只读 `read`/投影不会创建目录、文件或锁。

JSON Schema：[`schema/task-series-v1.schema.json`](schema/task-series-v1.schema.json)。

## 离线验收

```powershell
pwsh -NoProfile -File crates/task-series/tools/test-isolated.ps1
```

隔离 harness 复制 `task-series`、`task-recurrence`、`todo-core` 到临时目录，
以 Cargo offline 运行单测和跨进程存储测试，不接触根 workspace。
