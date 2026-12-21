# 音频频谱面板开发验证

记录日期：2026-12-12，北京时间。Windows 10 build 19045 / AMD64；`rustc 1.99.1 (58cf8f9c3 2026-10-13)`，host `x86_64-pc-windows-msvc`，LLVM 23.1.1。Windows 依赖为 `windows 0.62.2`、`windows-sys 0.52.0`。

这是合成采样和隐藏原生控件的开发验收。真实 WASAPI 适配已编译；真实环回设备及发行验收等待明确安排的隔离声音夹具。本轮未打开真实音频流。

## 隔离方式

把 core 和本 crate 复制到独立临时 workspace；临时根只包含这两个 member，锁和 target 均位于该副本。仓库清单和锁保持原状。原生检查使用新线程上的私有桌面，从未调用 `SwitchDesktop`；没有全局键盘输入或前台激活操作。CLI 另以 `STARTF_USESHOWWINDOW / SW_HIDE` 和 `CREATE_NO_WINDOW` 启动，环境指向测试专用 profile。

合成源在内存生成 48 kHz、双声道反相的 750 Hz / 3000 Hz 双音，振幅分别为 0.5 / 0.25。没有播放或写出这些 PCM。

## 已运行结果

| 检查 | 结果 |
| --- | --- |
| 离线 crate 测试 | 18 通过、0 失败、0 忽略；最新完整运行 1.52 s |
| 库 `cargo rustc … --lib -- -D warnings` | 退出 0，无警告 |
| CLI `cargo rustc … --bin audio-spectrum-panel -- -D warnings` | 退出 0，无警告 |
| 公开 CLI `--self-check` 首轮 | 退出 0，1.1083 s，前台和 profile 文件保持原样 |
| 公开 CLI 第二轮 | 退出 1，1.0330 s，错误 `spectrum probe changed foreground window`；profile 文件保持原样 |
| 增加进程外前台归属观察的第 3 / 4 轮 | 均退出 0，1.0838 / 1.0506 s；前台 HWND 不变，5 ms 观察中测试进程均未成为前台；profile 文件及哨兵的字节、mtime 保持原样 |

第二轮没有采集发生变化时窗口的进程归属，原因尚未归因；原失败保存在 QA 的 `cli-initial-failure.json`，未计为通过，也未修改前台检查门槛。后两轮的归属观察是只读检查。

已运行 CLI 的 SHA-256：`27a258c0b8993125d4abce20a24d002563568e3feac2af5a9cef248b79c8f2d6`。它标识本次临时构建，属于开发证据。

Clippy 在本机工具链中未安装，原调用的失败信息保留于 `clippy.log`；未联网安装。上表记录的警告即错误编译已实际完成。

## 覆盖内容

控制器测试覆盖构造不采样、显式开始、重复开始拒绝、有限频带输出、用户/隐藏/最小化/关闭清零、等待中的 open/read 可取消、创建线程上的 Drop、无设备显式重试、设备变化不自动换源、无包150 ms归零、无效包拒绝、20次 generation 交错，以及故意延迟析构超过1500 ms时仍持有句柄、拒绝重入、最终join。

PCM/格式测试覆盖 float 非有限输入交 core 清洗、PCM16/24/32 小端边界、残缺包无修改拒绝、有效/坏 WAVEFORMATEX、WAVEFORMATEXTENSIBLE PCM24-in32 / float / 未知 subtype；已取消的真实 factory 在初始化 COM 或枚举设备前返回。

隐藏原生测试覆盖：

- 六个稳定控件的直接父窗口、进程归属和边界；初始文字/无线程/无定时器。
- 普通隐藏产品窗口拒绝开始；合成夹具经异步按钮消息显式开始/停止，重复开始不产生第二个源。
- Enter、原生空格按钮消息、Esc；所有输入只针对私有桌面上自有控件。
- 隐藏、最小化清零并join；恢复消息不自动重新采样。
- 无设备状态文字、显式重试、默认设备变化的失败状态和释放计数。
- 760×480、570×390、960×640 三种隐藏窗口几何下控件均位于客户区，并执行真实 GDI 绘制消息。
- 正在打开时同步关闭、空闲和活跃两种独立 GetMessage 循环遭遇跨线程同步 WM_CLOSE 后退出。
- 嵌入式检查不泄漏 WM_QUIT；私有桌面在线程退出后关闭。

## 等待与释放边界

注入后端的正常停止、隐藏、最小化和关闭均在1500 ms预算内释放并join；故意阻塞析构的测试确认超时后显示零和 `Releasing`、保留所有权，夹具解除阻塞后完成join。Windows同步驱动/COM调用不可由该线程安全强制终止，真实设备上的停止延迟须由后续声音夹具测量。窗口路径在回收完成前保留对象，调用方不能把超时返回当作释放完成。

## 复现与证据文件

[README](README.md)提供相同临时 workspace 的离线复现命令。此次 QA 目录内保留 `compile-initial.log`、`compile-second.log`、`tests-initial.log`、`tests-second.log`、`tests-keyboard.log`、`warnings-lib.log`、`warnings-cli.log`、`clippy.log`、`cli-initial-failure.json`、`cli-result.json` 和 `result.json`。最终报告给出本机证据目录；公开文档不嵌入个人临时绝对路径。

初次编译的悬空文档注释、缺少 Variant feature、packed GUID 字段引用错误均已修正，保留原失败日志。当前源码的18项测试及两种编译入口通过。
