# Edge 历史入口后续说明

## .25 用户操作

在 Dock 的 Edge 图标上打开右键菜单，选择 **“打开绑定 Edge 配置；按 Ctrl+H 查看历史记录”**。这会用绑定的 Edge 可执行文件及原配置参数打开一个新窗口；在该窗口按 **Ctrl+H**，由 Edge 自己切换到该配置的历史记录。

214 不再把 `edge://history/` 当作必达启动页。Edge 158 的本机隔离测试中，外部导航落到了“新建标签页”；因此 HarborDock 明确先打开目标配置，再由用户在这个窗口触发 Edge 原生快捷键。HarborDock 不向活动桌面注入按键。菜单 215 灰色提示 **“在这个 Edge 窗口按 Ctrl+Shift+T 恢复关闭的标签页”**；系统 Recent/Frequent 文档列表不代表 Edge 的最近关闭标签页。

## 参考源码对照

- **01 Lume**：检查 `native-rebuild/apps/**`、`native-rebuild/platform/windows/**` 与 `native-rebuild/tests/unit/**`。相关通用代码包括 `apps/shell/desktop_application.cpp`、`apps/shell/dock_session.cpp` 和 `tests/unit/island_tools_test.cpp`；其中 `history` 匹配项属于提醒账本、剪贴板历史或其他桌面功能，未发现 Edge 的 `edge://history/`、Ctrl+H 或 Ctrl+Shift+T 调用。未发现可复用的 Edge 历史 API。
- **02 GlassBoard**：检查 `src/**` 中 C#/XAML/C++ 源码及文档，检索 Edge 可执行文件、Edge 历史 URL 与对应快捷键；未发现浏览器历史或最近关闭标签的等价 API。
- 两个项目都没有可替代 Edge 原生历史页的接口。本地 Shell Recent/Frequent 属于文档目的地列表；它不提供 Edge 最近关闭标签页状态。

## 发行版菜单基线

冻结 `.24` 继承 `.23` 的 Edge 214/215 旧文案。`.24` 排除的是后续批次的新指引；两个原有菜单仍然存在。源码基线为 `45928f6eb668d2d152e991460b81d503b5a6acc9`：

```powershell
git show 45928f6:crates/dock-preview/src/window/input.rs
```

| 版本 | 214（可用） | 215（灰色） |
| --- | --- | --- |
| .22 / .23 / .24 | 打开此配置的历史记录 | 最近关闭的标签页：请在 Edge 历史记录中查看 |
| .25 | 打开绑定 Edge 配置；按 Ctrl+H 查看历史记录 | 在这个 Edge 窗口按 Ctrl+Shift+T 恢复关闭的标签页 |

## .25 → .24 实测与复验

2026-12-12 使用真实 `.25` 开发 EXE 与 `.24-candidate.1` 便携发行 EXE，`tools/edge_history_ui_smoke.py` 的完整回退检查通过：

| EXE | SHA-256 |
| --- | --- |
| HarborDesk Dock 0.6.0-preview.25（开发件） | `5f6dda656a160e746727ee7b3ea7a1eec59aa5ff6ba7ee85fc033d883164f9da` |
| HarborDesk Dock 0.6.0-preview.24（发行件） | `c0e0665e640337b65a168e17ec02b6f7fb43ed617b120f31a31c2468bdb598a1` |

脚本在未激活的私有桌面、独立临时 `LOCALAPPDATA` 中运行。它逐字检查 `.25` 默认配置、绑定配置和清除绑定后的菜单，并将绑定复制到 `.24` 临时配置，确认原有 214/215 文案、启用状态及菜单顺序。201/202 普通窗口与 InPrivate、203 清除绑定也必须保留并可用。

两版均从真实原生菜单选择 214。通过自建 `.lnk` 绑定临时 `msedge.exe` 参数记录器，核对实际子进程映像与完整参数：`.25` 为 `--profile-directory=QA Edge Profile --new-window about:blank`；`.24` 为 `--profile-directory=QA Edge Profile --new-window edge://history/`。`.24` 操作后，绑定文件逐字节不变。

这轮回执的证据层为 Dock 原生 command 与参数交接，`real_browser_history_or_restore_tested` 记为 `false`。浏览器内 Ctrl+H 与标签恢复需由独立真实 Edge 实验分别记录。WebDriver 在现有会话内导航 `edge://history/` 也属于独立实验，不能计为 Dock 外部启动直达历史页。

`.25` suite 的 Edge 用例必须显式传 `--previous-edge-menu .24`，并将 `--previous` 指向真实 `.24` 发行 EXE：

```powershell
python tools/edge_history_ui_smoke.py $candidate25 --previous $release24 --previous-edge-menu .24 --report $report
```

`--previous-edge-menu` 为必填项，可显式选择 `.22`、`.23` 或 `.24`，脚本会核对 EXE 自报版本及固定的整组旧文案。缺失 214/215、重复 ID、文案不符、启用状态错误或版本旗标与 EXE 不符均判失败。原始 JSON 及运行绝对路径保存在内部 Q 验收目录。

## 冻结 `.25` 的真实 Edge 验收

在 Windows 10 和 Edge 158.0.4370.61 上，Dock 的实际菜单 214 打开了绑定的临时配置；Ctrl+H 后，UI Automation 读到此前不存在的历史浮层及自建页面条目。关闭其中一个测试页后按 Ctrl+Shift+T，在同一配置的新标签中读回相同地址、标题和正文。两次快捷键仅送到测试窗口，输入桌面保持不变。见[分层回执](validation/edge-real-profile-25.json)。
