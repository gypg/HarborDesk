# HarborDesk wallpaper-core

Recoverable transaction core for explicitly requested local static wallpapers
(WAL-02). It preserves the original placement and per-monitor paths, persists
an apply intent and ownership claims before invoking a backend, and offers an
explicit recovery/restore operation. No system-wallpaper backend is included;
callers supply a `WallpaperBackend`. Unit tests use isolated temporary state
and never access the interactive desktop.

## Public API

```rust
use harbor_wallpaper_core::{DesktopState, MonitorWallpaper, Store};
use std::path::Path;

let store = Store::open_in(Path::new(r"C:\TestProfile\AppData\Local\HarborDesk\Wallpaper"))?;
let candidate = DesktopState::new(
    4, // Windows DesktopWallpaper position: Fill
    vec![MonitorWallpaper::new(
        r"\\?\DISPLAY#MONITOR-1",
        Some(r"D:\Wallpapers\静かな朝.png".into()),
    )],
)?;
// `apply`, `restore`, and `recover` require a caller-provided backend.
# Ok::<(), harbor_wallpaper_core::Error>(())
```

The API consists of `Store::open_in`, read-only `Store::pending`,
`Store::apply(&mut backend, candidate)`, `Store::restore(&mut backend)`, and
`Store::recover(&mut backend)`. `DesktopState` carries the Windows placement
value and the complete monitor-ID-to-wallpaper mapping. Candidate file paths
must be local absolute Windows drive paths; Unicode is preserved, while UNC,
device paths, ADS, parent traversal, and malformed paths are rejected.

`WallpaperBackend` provides snapshots and compare-and-set operations for one
monitor or the shared placement value. A backend must serialize its own state
updates and refuse a write if the current value differs from the supplied
expected value. This is the transaction core's ownership boundary: restore
only changes values still equal to this transaction's candidate; an unrelated
external change is reported as a conflict and left untouched.

The journal `wallpaper-wal-v1.json` stores original and candidate values,
transaction phase, and write ownership claims. It is flushed before the first
backend mutation. A profile-local OS lock serializes writers; journal updates
use a same-directory temporary file and atomic replace. Corrupt or newer
journals are read-only errors and remain byte-identical. If a process exits
during apply or restore, open the profile and call `recover` explicitly.

## Tests

```powershell
cargo test --offline --manifest-path crates/wallpaper-core/Cargo.toml
```

The tests use only isolated temporary directories and an in-memory backend.
Real Windows COM `IDesktopWallpaper` interop, monitor hot-plug/DPI behavior,
Explorer restart, and device-level failure timing remain for the later system
backend and physical-device validation.

## Parity/source references

- `03-桌面美化工程（Win10开发交接包）/HarborDesk-Dev/HarborDesk/docs/port/parity-catalog.md`, P5 `WAL-02`.
- `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WallpaperCore.cs`: per-monitor `IDesktopWallpaper` apply/capture/restore, shared placement, and `SystemParametersInfo` fallback.
- `.../WallpaperOptions.cs` and `.../WallpaperSettingsUi.cs`: original-state capture before first application, explicit restore, and asynchronous apply/restore.

This crate implements the transaction/ownership layer only. The mainline will
choose a user-initiated Windows backend and UI separately.
