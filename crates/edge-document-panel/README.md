# harbor-edge-document-panel

这是 HarborDesk 的只读 Windows Shell 文档面板。它只呈现调用方传入的
`harbor-edge-destinations::EdgeDestinationSnapshot`，不会读取浏览器 profile、
浏览历史或其他个人数据，也不会自行创建浏览器进程。

## API

```rust
pub fn run(
    label: &str,
    snapshot: EdgeDestinationSnapshot,
    open: impl FnMut(&Destination) -> Result<(), String> + 'static,
) -> Result<(), String>;

pub fn self_check() -> Result<(), String>;
```

`run` 创建稳定窗口类 `HarborDesk.EdgeDocumentPanel.v1`。最近项目与常用项目
分别显示在两个列表中，`Items`、`Empty`、`Unavailable` 和关闭标签页未由应用
文档列表提供的状态在窗口内保持区分。选择项目后按 Enter、双击项目或点击
“打开”会调用 `open`；实际打开动作、目标校验和 AppID 由调用方负责。闭包返回
的错误显示在窗口状态栏中。

固定控件 ID：

| ID | 含义 |
| ---: | --- |
| 6010 | 最近项目标题 |
| 6011 | 常用项目标题 |
| 6001 | 状态 |
| 6002 | 最近项目列表 |
| 6003 | 常用项目列表 |
| 6004 | 打开 |
| 6005 | 关闭 |
| 6006 | 关闭标签页状态 |

`self_check` 使用合成快照、隐藏窗口和注入闭包，验证分类、选择、打开成功、
打开失败提示及 Escape 关闭。离线测试：

```powershell
cargo test --offline --manifest-path crates/edge-document-panel/Cargo.toml
cargo check --offline --manifest-path crates/edge-document-panel/Cargo.toml --all-targets
```
