# `.25`：系统性能与 Edge 历史入口

[Windows x64 便携 ZIP](https://raw.githubusercontent.com/gypg/HarborDesk/e8592bb80684f2f3ccf5d4d660dab1b61c0db773/HarborDock-0.6.0-preview.25-windows-x64-candidate.zip) · [对应源码 ZIP](https://raw.githubusercontent.com/gypg/HarborDesk/e8592bb80684f2f3ccf5d4d660dab1b61c0db773/HarborDock-0.6.0-preview.25-source-candidate.zip) · [SHA-256](https://raw.githubusercontent.com/gypg/HarborDesk/e8592bb80684f2f3ccf5d4d660dab1b61c0db773/SHA256SUMS.txt) · [解压及公开源码回执](validation/portable-25.json)

去无开发工具的目标机试用或回退，请下载[`.25/.24` 配对离线现场包](field-kit-25.md)。

从 Dock 的 **面板 → 系统性能** 打开 CPU 和物理内存用量，也可直接运行 `HarborDock.exe --performance`。打开时内存立即显示；CPU 使用率需要比较两次采样，约一秒后出现。最小化或隐藏窗口会停采；恢复时建立新的 CPU 基线，不把隐藏期间算作一个采样间隔。关闭面板可继续使用 Dock。

要查看绑定的 Edge 配置的历史，右键 Edge 图标，点 **打开绑定 Edge 配置；按 Ctrl+H 查看历史记录**，然后在新窗口按 **Ctrl+H**。要恢复关闭的标签页，在该窗口按 **Ctrl+Shift+T**。[验证记录](edge-history-followup.md)区分 Dock 传递的配置参数、Edge 自己的历史界面和 Windows 的最近文档列表。

在 [Edge 158 的真实独立配置](validation/edge-real-profile-25.json)中，Ctrl+H 打开的是历史浮层，能看到本次创建的页面；Ctrl+Shift+T 在同一配置恢复了已关闭页面，地址、标题和正文均吻合。

**回退到 [`.24`](preview-24.md)：** 关闭 `.25` 的面板和 Dock，打开保留的 `.24` 目录中的 `HarborDock.exe`。两版都支持按配置保存启动材质；在 `.24` 改过的选择，回到 `.25` 仍然生效。系统性能面板不写配置。

**Win10 原生验收：** 在独立配置中通过 Dock 的菜单打开性能面板，观察连续三次自然刷新；最小化和隐藏分别保持至少两个采样周期，再恢复并检查首次 CPU 基线。关闭后确认面板窗口和所属进程已退出。材质往返、歌词和 Edge 菜单使用真实 `.24` 回退件。见[冻结件记录](validation/preview-25.json)和[六项独立现场表](field-sheet-25.json)。

用户级安装器也在 Windows PowerShell 5.1 和 pwsh 7.7 分别完成了 `.24 → .25 → .24 → .25 → 卸载`。每个宿主实际运行 4 次活动 EXE 读取版本；卸载后保留独立配置。[安装回执](../tools/user-install-qa/QA/user-install-24-25-summary-20261212.json)

## 冻结 EXE 的贴边 Dock 画面测量

Win10 19045，单屏 60 Hz；十项满载，液态材质。观察器统计桌面合成后可见的变化。100% 和 150% 是窗内布局比例。

| 测量批次 | 布局 | 次数 | 每秒可见变化中位数 | 最高 P95 | 超过 25 ms 的间隔 | 静止变化 |
|---|---:|---:|---:|---:|---:|---:|
| `visible-after-native` | 100% | 3 | 60.04 | 20.672 ms | 0 | 0 |
| `visible-after-native` | 150% | 3 | 60.01 | 21.069 ms | 4 | 0 |

产品提交 `33d0c693` 从空构建目录离线复建，EXE 的 SHA-256 与冻结件相同；全仓测试 **698 通过、0 失败、3 忽略**。
