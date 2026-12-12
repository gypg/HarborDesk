# 任务栏临时预览与还原：独立开发模块

`TaskbarPreview.exe` 是独立 Win32 进程。默认通过公开
`SHAppBarMessage(ABM_GETSTATE)` 读取系统 Explorer 的任务栏状态，显示原状态和当前状态。
真实系统适配器只有 GETSTATE，真实 setter 调用数恒为 0。

显式传入 `--isolated` 时，预览与还原操作作用于该目录的文件后端。可操作面板、崩溃重开、
Explorer 重建和用户修改的证据均来自这个隔离后端。

## 构建与运行

本目录是独立 Cargo workspace，锁文件随源码保留，依赖不接入产品根清单。

```powershell
cargo test --locked --offline -j2 --manifest-path .\Cargo.toml
cargo build --locked --offline -j2 --manifest-path .\Cargo.toml
.\target\debug\TaskbarPreview.exe

# 目录由操作者明确指定，初始化后可反复打开同一隔离面板。
.\target\debug\TaskbarPreview.exe --isolated .\preview-fixture --action init --flags 2
.\target\debug\TaskbarPreview.exe --isolated .\preview-fixture --report .\panel-new.json

python -B -X utf8 .\verify.py --exe .\target\debug\TaskbarPreview.exe --output-dir .\evidence-new
```

`verify.py` 要求新证据目录。它不激活私有桌面，不注入全局键鼠，不读取或保存桌面画面。
普通桌面仅做 GETSTATE 查询和真实写入命令的拒绝检查。每项失败均保留，其他项继续。
原生测试进程先以挂起方式创建、加入自有 kill-on-close Job，再恢复执行；清理只针对该 Job。

## 界面与键盘契约

类名：`HarborDesk.TaskbarPreview.Development.v1`。

| ID | 控件 |
|---|---|
| 7601 | 原状态，包括完整状态值和其他位 |
| 7602 | 当前状态 |
| 7603 | 明确预览自动隐藏 |
| 7604 | 还原 |
| 7605 | 刷新 |
| 7606 | 结果、不可用或冲突的具体提示 |
| 7607 | 关闭 |
| 7608 | 系统只读／隔离后端模式 |

按钮可 Tab、Shift+Tab、Enter、Space 操作，提供中文名称和助记键。Esc 关闭。
关闭独立进程前尝试恢复自己持有的隔离预览；用户修改、未来记录或 Explorer 重建产生冲突时，
保留现状和 WAL。默认只读模式禁用预览／还原，伪造按钮命令也只能得到只读提示。
空闲时阻塞于消息泵，无轮询定时器；系统设置通知／`TaskbarCreated` 只触发只读刷新。
系统查询在后台执行，不同步阻塞面板。查询仍在执行时保留“正在读取”提示，窗口可以关闭。

控件只有文字和按钮，创建前对本 GUI 线程调用 `ImmDisableIME`。这修复了已在私有桌面
重现的 IME 辅助线程销毁等待，不改变其他进程的输入法配置。

## 位级事务与崩溃恢复

`Controller<B: Backend, J: Journal>` 提供 `preview(transaction)`、`restore()`。
隔离 `Snapshot` 含完整 flags、Explorer epoch、版本、AUTOHIDE 位版本、事务所有权和还原回执。

1. 获取隔离配置独占句柄，重开后先恢复尚未完成的自有事务。
2. 原本已启用 AUTOHIDE 时直接返回 `Unchanged`，不取得所有权、不创建 WAL、不调用 setter。
3. 对初始关闭状态，先把 `Prepared` WAL 原子写入，`sync_all` 后才允许 setter。
4. setter 核对预期快照、事务与 WAL，合并 `(current & !1) | desired`，回读确认后写 `Applied`。
5. 还原前再次验证 epoch、位版本和所有权，先写 `Restoring`，只合并原 AUTOHIDE 位。
6. 回读确认后清理 WAL。若崩溃在还原 setter 后、WAL 清理前，后端事务回执可确认已还原，
   新进程只清理 WAL，不重复调用 setter。

其他状态位的变更在还原时保留。修改 AUTOHIDE 的用户意图（包括关→开 ABA 和同值重设）
会清除所有权并增加位版本，旧事务拒绝覆盖。Explorer epoch 改变则停止写入，不重新断言隐藏。
坏、未来、重复字段或超限 WAL 保留原字节；记录上限 32 KiB。WAL 写入失败不会继续 setter。

**系统 GETSTATE 本身不能证明 AUTOHIDE 的修改者，也无法识别两次查询之间的 ABA。**
因此本交付的系统后端保持只读。后续启用系统 setter 前需独立解决这项所有权可观察性；
隔离后端的位版本和事务回执不能充当真实 Explorer 证据。

## 隔离命令与故障复验

所有以下操作都必须同时给 `--isolated <目录>`：

| `--action` | 行为 |
|---|---|
| `init --flags N` | 创建新测试状态，拒绝已有状态或 WAL |
| `status` | 输出隔离状态 JSON |
| `preview` | 写前 WAL 后预览 |
| `restore` / `recover` | 还原并回读 |
| `user-flags --flags N [--touch-autohide]` | 模拟其他位变更或用户修改 AUTOHIDE |
| `restart --flags N` | 模拟 Explorer 身份重建 |
| `reject-set` / `ignore-set` / `unsupported` | 注入拒绝／未应用／不支持状态 |
| `clear-fault` | 清除测试故障 |

`preview --crash after_wal`、`preview --crash after_set`、
`restore --crash after_restore_set` 在真实子进程以 exit 86 终止。
然后在新进程执行 `recover` 或重开面板，验证实际持久恢复路径。
CLI 使用通用 JSON，包含 `ok`、`error_code` 或 `outcome`、`real_setter_calls`；退出码 1 表示失败。
`--report` 指向新文件，已有报告会在操作前被拒绝。

## 后续 Dock 接线

当前交付保持独立，产品根清单和已冻结版本不变。累计 `.33` 是后续 `.34/.33` 的固定基线；
主线约定入口为菜单 176。

建议 Dock 通过 `Command::new` 启动独立进程，不经过 shell；默认不传 `--isolated`，
从而打开系统只读面板。测试场景显式传独立目录。关闭子面板只退出这个进程自己的消息泵。
若后续改为同进程窗口，应由宿主拥有消息泵，移除独立入口的 `PostQuitMessage`，
继续复用 Controller 与状态事件，不复用独立窗口的退出语义。

独立 API：`Backend`、`Journal`、`Controller`、`Snapshot`、`Outcome`、`Error` 均为公开 Rust 接口；
`native::run` 是当前独立进程入口。`WM_APP + 62` 是只读自有诊断，返回当前焦点控件 ID，
用于未激活私有桌面的键盘验收，不传递地址或用户文本。

## 两个参考项目的差异

核对了 01 Lume 的 `native-rebuild/core/taskbar/taskbar_controller.cpp`、`taskbar_store.cpp`，
以及 `platform/windows/taskbar/taskbar_port.cpp`、`taskbar_visibility.cpp`、
`taskbar_desktop_recovery.cpp` 和 `taskbar_watch.cpp`：

- 01 在首次改动前写恢复所有权记录；AppBar setter 读当前值后只合并 AUTOHIDE 位，并回读确认。
  控制器看到已确认的 AUTOHIDE 被清除时让出，避免持续争抢。窗口隐藏另有 OwnerMark 和样式 mask，
  恢复验证窗口／Explorer 身份，监听 TaskbarCreated，有界失败重试。
- 02 GlassBoard 的 `src/GlassBoard/DesktopVisibility.cs` 保存原完整 AppBar 状态，在线程池发送
  ABM_SETSTATE，恢复写回完整旧状态；恢复文件记录 ShellState，维护循环在冷却期后重新断言隐藏。
  其长期维护和全窗口隐藏与本次临时位级预览的用途不同。

本模块采用写前事务、位合并和冲突停写；不修改任务栏透明度、窗口可见性、注册表或 Explorer 进程。

## 固定证据

`summary.json` 记录可执行件 SHA、源码摘要、单测和原生证据，`source-inventory.json` 保留每个源码
相对路径和 SHA。各轮 verification 目录独立保存；初始焦点／IME 生命周期失败不会被最终绿回执覆盖。
`baseline33.json` 记录主线提供的 `.33` EXE 与 856 文件源码树的核验结果。
