# harbor-capture-editor

接收调用方已经取得的 RGBA 图像，提供矩形裁切、有色矩形/箭头标注、撤销/重做和 PNG 另存。纯 Rust + std，无第三方依赖。原生面板负责取得图像、鼠标与键盘交互、坐标转换和保存对话框；本 crate 不读取屏幕。

## 面板接入 API

```rust
use harbor_capture_editor::{Color, Editor, Point, Rect, RgbaImage, Stroke};

// 已有的紧密排列 RGBA8：从上到下，每行 width * 4 字节，非预乘 alpha。
let image = RgbaImage::new(width, height, rgba)?;
let mut editor = Editor::new(image);

// 坐标始终相对于输入图的物理像素。反向拖动会归一化，裁切会夹回图边。
editor.set_crop(Rect::from_points(Point::new(20, 30), Point::new(600, 400)))?;
let red = Stroke::new(Color::rgb(239, 68, 68), 3)?;
editor.add_rectangle(Rect::new(40, 50, 260, 180), red)?;
editor.add_arrow(Point::new(280, 220), Point::new(440, 100), red)?;

let can_undo = editor.can_undo();
editor.undo();
editor.redo();
let view = editor.render()?;
// view.width(), view.height(), view.rgba()；供面板显示，必要时由面板转换成 BGRA。

// new_absolute_png_path 由用户选定；必须是尚不存在的绝对本地文件名。
editor.save_png_new(&new_absolute_png_path)?;
```

其他接口：

| API | 行为 |
| --- | --- |
| `Editor::source()` | 只读原图；编辑、撤销和保存均不改变它 |
| `crop()` / `annotations()` | 读取当前源图坐标选区与有序标注，供绘制操作柄/状态 |
| `set_crop(Rect) -> Result<bool, Error>` | 裁切选区进入同一份撤销历史；返回是否更改 |
| `reset_crop() -> bool` | 恢复全图选区，保留标注，也可以撤销 |
| `add(Annotation) -> Result<bool, Error>` | 提交矩形或箭头；透明标注不产生历史 |
| `render_preview(Annotation)` | 渲染未提交拖动，不改源图或历史 |
| `undo()` / `redo()` | 返回是否成功；新编辑清空重做分支，失败/无变化操作保留分支 |
| `render() -> Result<RgbaImage, Error>` | 返回裁切后的独立 RGBA 图，按提交顺序叠加标注 |
| `write_png(&RgbaImage, &mut impl Write)` | 流式 PNG 编码；写入器的发布与回滚由调用方负责 |
| `save_png_new(&RgbaImage, &Path)` | 直接保存已经渲染的图，使用下述完整文件事务 |

`Error` 区分输入尺寸/长度、空裁切、无效线宽、零长箭头、资源上限、路径无效、`AlreadyExists` 和带 `SaveStage` 的 I/O 错误。保存失败时保留编辑会话，可改名或重试。`std::error::Error::source()` 提供底层 I/O 原因。

## 坐标、像素与历史

- 裁切矩形左上包含、右下不包含，允许 1×1 图；空交集报错。变更选区不丢弃图外标注，所有操作始终使用原图坐标。
- 矩形描边从所选边缘向内增长；裁切只隐藏图外部分，不会在新的裁边生成标注边线。箭头为居中的实心线身和三角箭头，端点落在像素中心。
- 标注按确定性的整数覆盖规则光栅化，不依赖 GDI 或字体。没有抗锯齿；线身宽度按像素中心与线段距离判定，偶数宽度可能覆盖中心两侧的边界像素。
- 透明度使用整数四舍五入的 source-over 合成；同一标注的重叠部分和矩形角只合成一次。输出保留 RGBA 通道，包括透明像素。
- 最多 64,000,000 像素、256 项标注、64 步撤销；线宽为 1–128 物理像素。历史只存编辑状态，原图只存一份；超出历史长度时淘汰最老状态。

## PNG 与保存

PNG 为标准 8 位 RGBA、filter 0、zlib stored DEFLATE，使用 CRC-32 和 Adler-32 校验。编码结果确定，不写入路径、时间或其他元数据。未压缩 DEFLATE 使输出体积接近 RGBA 原始大小，编码临时缓冲不超过 65,535 字节。

已有 Rust `crates/dock-preview/src/capture.rs::bmp` 写出 BMP，未提供 PNG 编码入口；Lume 使用 GDI+，GlassBoard 使用 WPF/System.Drawing。因此这里用 std 独立实现 PNG，不引入 Windows 图形依赖或外部编码包。

`save_png_new` 在调用方指定的现有目录中创建唯一 `.harbor-capture-*.tmp`，编码完成后 flush、sync、关闭，再发布到目标。Windows 使用不带 `REPLACE_EXISTING` 的 `MoveFileExW(MOVEFILE_WRITE_THROUGH)`；其他平台以不可覆盖的 hard link 发布。目标已存在、发布前被其他写入者占用、目标是目录/链接时均保留已有目标。这样既保护原图，也保护任何现有导出图。

Windows 输出路径接受绝对盘符与 Unicode，拒绝 UNC、设备路径、相对/父路径、ADS、保留设备名与有歧义的尾部点/空格。路径检查先于文件查询。保存不创建父目录。正常写入、flush、sync 和发布错误会清理临时文件，目标不会出现半张 PNG。进程被强制终止在发布前时可能留下 `.tmp`，目标仍未发布。

## 两份本地参考源码

路径相对于开发机的源码集合根目录：

| 项目与真实位置 | 参考行为与本 crate 的差异 |
| --- | --- |
| `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/screenshot/editor_model.h:31–33,124–159` | 反向拖动归一化、边界夹取、有界历史、撤销/重做分支。Lume 支持画笔、文本、马赛克等工具；这里实现矩形/箭头，并把裁切也纳入历史，允许 1 像素裁切。 |
| 同一 Lume 根下 `platform/windows/screenshot/screenshot_render.cpp:172–218,251–277` | 源图上按序合成标注、按选区裁边。Lume 由 GDI+ 抗锯齿渲染；这里使用可逐像素复验的整数光栅化和 RGBA alpha 合成。 |
| 同一 Lume 根下 `platform/windows/screenshot/screenshot_image.cpp:101–157` | 逐行裁切、PNG、同目录临时文件及完整图发布。Lume 的 GDI+ 保存允许替换已存在目标；这里固定另存新文件，包含并发发布时的拒绝覆盖。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/GlassCapture.cs:157–238` | 为玻璃背景缓存整层快照并按物理像素 1:1 裁片；不是用户截图标注编辑器。这里由调用方传入已取得图像，不接它的 WorkerW/背景捕获。 |
| 同一 GlassBoard 根下 `BoardEditHistory.cs:46–106` | 板面编辑撤销/重做，忽略无变化状态，真实更改清空重做分支。它保存板面配置快照；这里保存图像编辑状态。 |
| 同一 GlassBoard 根下 `FeatureUi.cs:175–192` | `PngBitmapEncoder` 将图标写入新 GUID 文件；是 WPF 图标编码，不是截图编辑器。本 crate 输出 RGBA PNG 并增加完整文件发布和失败清理。 |

实现为 Rust 重写，参考目录中的行为与设计，不包含上游源码副本。包许可证沿用当前工程的 `AGPL-3.0-only`。

## 独立离线验证

此目录没有独立 `[workspace]`，也未接入主工作区。把整个 crate 复制到临时 workspace 的 `crates/capture-editor`，临时根清单内容为：

```toml
[workspace]
resolver = "2"
members = ["crates/capture-editor"]
```

然后运行：

```powershell
cargo test --offline --manifest-path <临时workspace>/Cargo.toml --target-dir <临时workspace>/target
```

测试分类：

- `tests/pixels_history.rs`：合成 RGBA 的确定性像素、裁边、极端坐标、透明度、源图保持、撤销/重做、预览和资源上限；纯图像测试。
- `tests/png_format.rs`：PNG 黄金字节、独立 CRC/zlib/Adler/行数据核对、跨 65,535 字节块边界、短写；纯内存测试。黄金字节由 Python 标准库 `struct + zlib` 独立产生。
- `src/save/tests.rs`：仅测试自有临时目录，注入写入/flush/sync/发布失败，检查临时文件清理、竞争目标保留和 Windows 字符串路径规则。
- `tests/save_transaction.rs`：仅临时目录，检查 Unicode 保存、原图/硬链接/已存在目标保护、失败后状态保持和两个子进程竞争同名目标。
- Rustdoc 示例：合成图像的 API 接入，不输出文件。

原生面板交互、DPI 画面映射和真实保存对话框由后续面板批次验收；本批测试不抓屏、不创建窗口。

2026-12-12 在 Windows 独立临时 workspace 实跑：37 项单元/集成测试和 1 项 Rustdoc 全部通过。另以公共 API 导出合成的 48×36 RGBA PNG，Python 标准库 zlib/CRC 和 Pillow 独立解码均与渲染缓冲的全部字节一致。
