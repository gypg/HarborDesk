# Dock 启动外观预设

`harbor-dock-appearance` 保存用户主动选择的启动材质。`Preset` 包括
`Transparent`、`Frosted`、`Liquid`，用 `Preferences(Preset)` 传入。
读取返回 `None` 时由 Dock 沿用既有产品默认；本 crate 不为默认材质赋值。

```rust
use harbor_dock_appearance::{Preferences, Preset, Store};

let mut store = Store::open()?;
let saved: Option<Preferences> = store.prefs();
// 用户明确选择“作为启动默认”时保存。
store.save(Preferences(Preset::Frosted))?;
// 用户明确选择“沿用产品默认”时清除。
store.clear()?;
# Ok::<(), harbor_dock_appearance::Error>(())
```

默认文件为 `%LOCALAPPDATA%/HarborDesk/Appearance/dock-v1.json`。
`Store::open_in(absolute_appearance_directory)` 可指定隔离目录，直接在该目录下
读写 `dock-v1.json`，不再追加 `HarborDesk/Appearance`。

| API | 行为 |
| --- | --- |
| `Store::open() -> Result<Store, Error>` | 从当前 `LOCALAPPDATA` 打开并验证，不创建目录 |
| `Store::open_in(dir) -> Result<Store, Error>` | 打开绝对目录中的独立偏好 |
| `store.prefs() -> Option<Preferences>` | 返回最近成功读取或保存的缓存值 |
| `store.read() -> Result<Option<Preferences>, Error>` | 显式刷新磁盘值和快照；失败保留缓存 |
| `store.save(Preferences) -> Result<(), Error>` | 显式保存；同值保留原字节、mtime 和文件 ID |
| `store.clear() -> Result<(), Error>` | 清空本模块偏好；缺失时不创建文件或目录 |

v1 JSON 的两个字段均必需，枚举值为 `transparent` / `frosted` / `liquid`：

```json
{"version":1,"preset":"frosted"}
```

清除已有偏好会原子写入 `{"version":1,"preset":null}`，不删除目录、永久锁
`.dock-v1.lock` 或邻接文件。已清空的文件再次清除不重写。读操作不创建锁。

保存采用与 `dock-startup` / `widget-layout` 相同的永久 OS 锁、同目录临时文件、
flush 和原子替换策略，复用仓库已缓存的固定版本 `serde` / `serde_json`。
每个打开实例保留原始字节快照；保存、清除以及同值请求都核对当前字节。
其他写入者更改后返回 `Error::Conflict`，调用方可保留草稿，提示用户显式重读。
锁等待上限为 250 ms，忙时返回 `Error::Busy`，失败不更新缓存。

损坏、超限、未知字段、未知预设和未来版本拒绝保存及清除，并保留原字节。
错误类别包括 `CorruptConfig`、`UnsupportedVersion`、`ReadOnly`、`UnsafePath`、
`Busy`、`Conflict` 及 `Io`。打开和读取检查祖先目录及偏好文件，实际写入时再检查
锁文件。Windows 读写期间还持有不共享 DELETE 的目录句柄，阻止祖先被替换成 junction。

从工作区根目录运行存储层和 Dock 菜单的离线测试：

```powershell
cargo test --locked --offline -p harbor-dock-appearance -p harbor-dock-preview
```

测试涵盖三个预设、空偏好、同值文件身份、清除邻接保护、坏/未来热替换、
只读、线程与真实跨进程冲突、互斥超时和进程异常退出释放、并发读取的原子性、
隔离 `LOCALAPPDATA` 及真实 junction/symlink。`child_process` 是默认忽略的测试
进程入口，由父测试显式运行。普通窗口与贴边 Dock 都使用此存储；命令行自检不读取个人配置。
