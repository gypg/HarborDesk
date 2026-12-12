# 任务栏临时自动隐藏：生产后端与独立面板

这是 `tools/taskbar-preview` 的明确替换实现，源码全部位于本目录，不引用、覆盖或修改原模块。它提供真实公开 AppBar 写入能力，和同一事务实现的注入 Shell 测试端。

## 主控接入

依赖包名 `harbor-taskbar34-live`，库名 `harbor_taskbar34_live`。默认 feature 为空。由 Dock 的独立子进程分支调用：

```rust
pub fn taskbar_product_entry() -> Result<(), String> {
    harbor_taskbar34_live::run_product()
}
```

`run_product()` 持有独立消息泵，关闭发 `WM_QUIT`，应在 Dock spawn 的子进程运行。主控在调用前负责“当前线程处于实际输入桌面、环境配置对应系统已知用户配置”的准入；未满足准入时使用主控的无 WAL 只读窗口，不调用本入口。本模块入口会创建事务目录并持有锁，打开窗口和读取状态本身不会调用 setter。

窗口类 `HarborDesk.TaskbarPreview.Live.v1`，标题“任务栏临时自动隐藏与还原”。`WM_NCCREATE` 设置 userdata 后调用 `DefWindowProcW`，私有桌面已对读 `GetWindowTextW` 与 `WM_GETTEXT` 验证标题。

| ID | 控件 |
| --- | --- |
| 7601 | 原状态 |
| 7602 | 当前状态 |
| 7603 | 开启临时自动隐藏；有中断记录时为“保留当前设置” |
| 7604 | 还原；已让出状态时为“保留当前设置” |
| 7605 | 刷新 |
| 7606 | 中文操作状态／具体错误 |
| 7607 | 关闭 |
| 7608 | 系统／注入模式 |

按钮支持 Tab、Enter、Space 和助记键，Esc 关闭。面板无文本输入，创建窗口前禁用本线程 IME。销毁与同步 Win32 回调由重入 guard 隔离。

## 实际事务策略

1. 通过系统 Known Folder API 定位 `LocalAppData/HarborDesk/TaskbarPreview`，不采用环境变量覆盖来选择生产 WAL。持有目录句柄、独占文件锁 `live-owner.lock` 以及会话级命名 mutex `Local\\HarborDesk.TaskbarPreview.AutoHide.Owner.v1`。mutex 在串行工作线程取得和释放，两个 profile 也不能同时持有。
2. 逐层拒绝事务目录及祖先的重解析点；逐层打开目录时使用 `FILE_FLAG_OPEN_REPARSE_POINT`，不共享删除，防止持锁期间目录被改名替换。WAL 和锁文件也拒绝重解析点。相对路径／`..` 不接受。目标文件以原子替换更新。
3. 读取 `Shell_TrayWnd` 的 HWND、PID、进程创建时间、会话和系统 Explorer 映像；在 AppBar 读取前后复核，拒绝不可用或已更换的 Explorer。窗口活性探测超时不能当作 flags=0。
4. 用户按“开启临时自动隐藏”才启动事务。原来已开启则不写、不取得恢复责任。开启前把 `live-autohide-wal-v1.json` 写入临时文件，`sync_all` 后 `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)` 提交。WAL 持久化失败不调用 setter。
5. setter 前重新读取当前身份和状态，只把当前状态中的 `ABS_AUTOHIDE` 位设为目标值。最终适配层再核对一次完整快照；不相等则停止。设置后最多 21 次回读、20 次 50ms 等待确认，不使用 `ABM_SETSTATE` 的返回值推断成功。
6. 成功设置的本次进程会记录“正在预览”，仅此期间每 350ms 复核。空闲时阻塞等待命令，无常驻轮询。观察到自动隐藏位被外部改变、Shell 不可用或 Explorer 更换，即永久让出该事务，不自动重申隐藏；让出状态也先写入 WAL。
7. 正常关闭或按“还原”时：同进程仍持有本次事务且 Explorer 身份相同、当前自动隐藏位仍符合预览，才准备恢复。恢复前持久化 `restoring` 阶段，再以最新当前状态合并原自动隐藏位；其他状态位保留。已观察到外部更改时不恢复，按钮改为“保留当前设置”，仅删除匹配的旧 WAL。
8. 崩溃或不完整操作后重开，**不自动调用 setter**。显示原状态与中断记录，用户可以按“还原”明确请求条件恢复，或按“保留当前设置”放弃事务。若首次读取就发现 Explorer 身份与旧 WAL 不同，立即进入已让出状态，按钮只解除旧记录；同样的 AUTOHIDE 位不会恢复所有权。关闭待确认窗口保留 WAL。坏／未来／重复字段／超限 WAL 保原字节并显示具体错误，不会自动清除。

公开 AppBar **没有原子比较交换、写入者身份或 ABA token**。本次成功 setter 和回读是本次操作依据，连续读到同样 bit 不是所有权证明；两次观察之间发生的 off→on／同值写入无法归属。普通关闭的条件恢复仍有最后一次复核与 setter 之间的系统竞态。跨重启不根据相同 bit 恢复所有权，必须由用户再次明确选择；已观察到的冲突永久让出。模型测试把“未观察到 ABA 无法区分”作为边界断言，不为测试 Shell 添加生产接口不存在的归属字段。

所有 AppBar 调用都在工作线程；UI 等待关闭最多 5 秒，超时保留 WAL 并返回错误。公开 Shell API 本身无可取消的调用超时，卡住时不终止 Explorer；宿主应结束此独立子进程，之后重开处理记录。异常结束、系统强制退出均通过同一中断记录策略处理。

## 文件与编译边界

| 文件 | 默认正式构建 | 用途 |
| --- | --- | --- |
| `src/lib.rs` | 是 | `run_product()` 接入入口 |
| `src/core.rs` | 是 | 事务、条件恢复、明确放弃 |
| `src/guarded.rs` | 是 | 写前检查、位合并、有界确认 |
| `src/system.rs` | 是 | 系统 Explorer 身份、公开 AppBar、Known Folder、会话锁 |
| `src/journal.rs`, `src/paths.rs` | 是 | WAL、目录／文件锁、重解析点拒绝 |
| `src/native.rs` | 是 | 中文原生面板与串行 worker |
| `src/main.rs` | 是 | 独立进程入口；默认仅接受 `--version` 或无参面板 |
| `src/injected.rs` | **仅 `test-shell`** | 自有文件 Shell；不调用真实 AppBar |
| 测试 CLI `--injected/--action/--cut` | **仅 `test-shell`** | 故障／崩溃验证；默认构建在任何存储前拒绝 |
| `tests/transactions.rs`、`#[cfg(test)]` | 仅测试 | 模型、临时目录、命名对象与 junction 测试 |
| `verify.py`, `native_probe.py` | 构建不包含 | 自有进程、私有桌面外部回归 |

`system.rs` 的生产适配同时存在于测试构建中，但注入验证所有调用都显式带 `--injected`，不会进入无参生产入口。`test-shell` 不得用于正式产品依赖。`source-manifest.json` 给出完整白名单及逐文件 SHA；`input-inventory.json` 记录原 `taskbar-preview` 的 14 文件字节以复核保持不动。

在本目录运行，目标目录使用独立临时目录：

```powershell
cargo build --offline --no-default-features --target-dir $env:TEMP\harbor-taskbar34-product -j2
cargo test --offline --features test-shell --target-dir $env:TEMP\harbor-taskbar34-tests -j2
cargo build --offline --features test-shell --target-dir $env:TEMP\harbor-taskbar34-tests -j2
python -B -X utf8 verify.py --exe "$env:TEMP\harbor-taskbar34-tests\debug\Taskbar34Live.exe" --output-dir <新的证据目录>
```

`--output-dir` 必须为新目录。测试均使用临时 profile、自有文件 Shell、从未激活的私有桌面和自有 Job。无系统 setter、桌面切换、物理截图或全局键鼠输入。故障进程只终止本工具创建并分配到 Job 的进程。

## 固定实测

37 项 Rust 测试通过：33 项事务／文件测试，4 项原生目录／会话锁测试。独立进程及私有桌面验证 27/27，通过真实自有进程退出断点、两次开关、标题双读、Tab／Enter／Space／Esc、关闭恢复、崩溃确认恢复／放弃、观察到的 ABA、Explorer 身份更换、stale WAL 跨两次重开不取得所有权、其他位保留、损坏／未来文件保留。默认正式构建的两项 CLI 边界验证通过。

固定回执为 `verification.json`。证据目录名 `taskbar34-live-development-1`，保留各次运行；`verification-stale-wal/summary.json` 对应稳定注入 EXE `Taskbar34Live-injected-stable.exe`，正式构建为 `Taskbar34Live-product-stable.exe`。生产 AppBar setter 已编译交付，当前账户真实 setter 调用为 **0**，真实系统设置验收状态是 `not_run`。菜单176及 `.34/.33` 真实产品接线由主控的 `tools/taskbar34/**` 负责，本目录回执不为其发证。

参考：01 Lume `native-rebuild/platform/windows/taskbar/taskbar_port.cpp` 的当前位合并及有界回读，`core/taskbar/taskbar_controller.cpp` 的让出行为，`taskbar_payload.cpp` 的逐级重解析点检查；02 GlassBoard `src/GlassBoard/DesktopVisibility.cs` 的恢复文件原子替换和 worker AppBar 调用。02 的完整旧状态恢复／持续重申隐藏不适用于本临时事务。
