# harbor-moments-library

`.16` 的离线本地媒体记录层，对应 parity catalog 的 `MOM-01` 媒体库和
`MOM-03` 重启恢复部分。它只管理调用方明确传入的绝对照片/视频路径与当前
项，不枚举目录、不下载、不解码、不移动文件，也不删除原媒体文件；因此与
`harbor-moments-media` 的 WIC/Media Foundation 解码层保持独立。

## API

```rust
use harbor_moments_library::{Library, MediaKind};
use std::path::PathBuf;

let mut library = Library::open_in(PathBuf::from(r"C:\profile-data"))?;
let report = library.import_paths([
    PathBuf::from(r"C:\Pictures\one.jpg"),
    PathBuf::from(r"D:\Clips\one.jpg"),
    PathBuf::from(r"C:\Clips\short.mp4"),
])?;
let _ = report.added;
let _ = library.current();
library.next()?;
library.previous()?;
library.select(0)?;
library.remove_current()?;
# Ok::<(), harbor_moments_library::LibraryError>(())
```

核心公开类型与方法：

- `Library::open_in(absolute_profile_dir)`：按 profile 打开独立的
  `moments-library-v1.json`；缺少配置时只在内存返回空库，不创建目录或文件。
- `import_paths(...)`：按传入顺序添加最多 60 条路径，按完整路径去重；同名
  不同目录保留为不同项。返回 `ImportReport`，分别统计新增、重复、非绝对、
  不支持扩展名、过长路径和达到上限的输入。
- `select(index)`、`next()`、`previous()`：更新并保存当前项；空库或单项库
  的无效移动不写入。
- `remove(index)`、`remove_current()`：只删除配置记录，不访问或删除媒体文件。
- `items()`、`current()`、`current_index()`、`MediaItem::availability()`：供
  窗口层恢复列表、当前项和坏/丢失媒体状态。缺失项仍留在 `items()` 中。
- `mode()`、`is_read_only()`：读取配置状态；损坏、非法、超大或未来版本配置
  进入只读模式，普通导入/选择/前后/移除都会返回 `LibraryError::ReadOnly`，
  原字节不变。

支持扩展名复用 Lume Moments 文件选择器范围：照片为 jpg/jpeg/png/bmp/gif/webp/
tif/tiff/heic/heif，视频为 mp4/m4v/mov/wmv/avi/mkv/webm。库只按扩展名分类，
不把“文件存在”当作导入条件，从而能在重启后保留丢失或暂时不可读的媒体记录。

## 存储与配置

配置文件名固定为 `moments-library-v1.json`，格式为：

```json
{
  "version": 1,
  "items": ["C:\\Pictures\\one.jpg", "D:\\Clips\\one.jpg"],
  "current": "D:\\Clips\\one.jpg"
}
```

每次实际状态变化都使用同目录唯一临时文件、完整写入、`sync_all` 后原子替换；
空库初始化和无变化操作不写入。每个 profile 传入独立的绝对目录即可实现隔离。
配置最大 8 MiB，媒体路径最大 32,768 字节。JSON 版本不是 `1`、结构非法、
路径非法、重复结构或文件损坏时不回退覆盖，库保持只读并保留原配置字节。
Windows 路径还必须是本地绝对盘符路径（例如 `C:\Pictures\one.jpg`）：UNC、
设备命名空间、包含 `..` 的父路径和 NTFS ADS 冒号都会在导入及 JSON 打开时被
词法拒绝，拒绝发生在任何媒体存在性查询之前。这样配置中的列表元数据不会触发
远程共享访问。

打开时保留配置的限量字节快照。每次状态变化写入前，在 profile 级 OS 文件锁内
重新读取并做 CAS 比较；外部替换、损坏/未来配置和另一进程的先行写入都会使旧
实例进入只读状态并保留现有字节。写入使用同目录临时文件、完整同步和原子替换，
锁文件为 `.moments-library-v1.writer.lock`，不改变 `moments-library-v1.json`
的 v1 字段结构。

## 验证

```powershell
cargo test --offline --manifest-path crates/moments-library/Cargo.toml
```

当前离线单测覆盖：空库不写盘、保序去重、同名不同目录、60 项上限、照片/视频
分类、当前项恢复、前后循环、只移除记录、缺失媒体保留、损坏/未来配置只读且
原字节不变、有效/坏/未来配置替换与恢复、外部有效配置保护、双进程写入竞态、
不同 profile 隔离、无变化不重写，以及 Windows 本地路径词法规则的纯字符串测试。

本 crate 不加入根工作区、不修改共享 crate、不接入 `moments-media`，本次不提交。
