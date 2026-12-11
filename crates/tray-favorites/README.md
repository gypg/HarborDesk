# HarborDesk tray-favorites

独立的本地通知常用项存储层（.18）。调用方只在用户明确选择“加入常用”或
“取消常用”时更新记录。刷新通知清单、筛选及打开通知均使用只读 `read()`，
不会创建 profile 目录、配置文件或保存整份托盘清单。

## API

```rust
use harbor_tray_favorites::{Key, Store};
use std::path::PathBuf;

let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA"));
let store = Store::open_in(local.join("HarborDesk").join("Tray"))?;
let favorites = store.read()?;

// 用户明确选中的本机通知；ordinal 从 1 开始，表示同名通知的第几项。
let key = Key::new("日历提醒", 2)?;
let favorites = store.set(&key, true)?;  // 加入常用
let favorites = store.set(&key, false)?; // 取消常用
# Ok::<(), harbor_tray_favorites::Error>(())
```

- `Key::new(name, ordinal) -> Result<Key, Error>`：构造通知身份；ordinal 必须从
  `1` 开始。名称支持 Unicode，须非空、非纯空白、无控制字符且最多 256 个
  Unicode 字符（Unicode scalar value），与托盘桥接上限一致；超长名称直接拒绝，
  不截断。256 个非 BMP 字符也可完整保存（512 个 UTF-16 code unit、1024 个
  UTF-8 字节）。
- `Store::open_in(absolute_profile_dir) -> Result<Store, Error>`：绑定一个 profile
  的绝对数据目录，不创建目录或文件。
- `Store::read() -> Result<Vec<Key>, Error>`：只读读取最多 24 项；不存在时返回空
  列表而不落盘。未来 schema、损坏/无效配置返回错误，原文件保持不变。
- `Store::set(&Key, enabled) -> Result<Vec<Key>, Error>`：仅用于明确的用户变更，
  返回更新后的清单。重复添加/取消是幂等 no-op，不改写文件或修改时间；新增第
  25 项返回 `LimitExceeded`。

## 文件与并发

唯一配置文件为 `tray-favorites-v1.json`，v1 内容为
`{"version":1,"favorites":[{"name":"日历提醒","ordinal":2}]}`。
`(name, ordinal)` 是键，精确重复不会产生重复项；不同 ordinal 保留为同名通知
的独立实例。每次真正变化都会在 profile 文件锁内重读最新配置、合并指定键、
通过同目录临时文件原子替换，因此不同进程同时更改不同键不会丢失更新。损坏、
非法或未来版本配置不会被普通写入覆盖。

离线测试：

```powershell
cargo test --offline --manifest-path crates/tray-favorites/Cargo.toml
```
