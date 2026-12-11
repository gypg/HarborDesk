# harbor-wallpaper-panel

Native Win32 window for selecting a local static image, explicitly applying a
desktop preview, and restoring the captured desktop state.

## Public entry points

```rust,no_run
harbor_wallpaper_panel::run()?;
# Ok::<(), String>(())
```

`run()` opens the visible panel and returns when its window closes. The stable
window class is `HarborDesk.WallpaperPanel.v1`; control IDs are exported under
`control_ids` (`CHOOSE_IMAGE=5903`, `APPLY_PREVIEW=5904`, `RESTORE=5905`,
`CLOSE=5906`).

Opening the panel and choosing a file do not write desktop state or create a
recovery journal. Only the explicit **应用预览** action calls the backend
setter. The panel captures every monitor's original image and keeps the current
global placement, then applies the selected image to each monitor. It uses
`harbor-wallpaper-core`'s durable transaction record and the Windows
`IDesktopWallpaper` backend. Closing an active preview attempts restoration.
An interrupted record is shown at the next launch and can be continued with
**尝试恢复**. A detected external change or unconfirmed write is shown in the
window and is never overwritten by recovery.

The status UI and errors omit monitor identifiers and existing wallpaper
paths. The selected image is local BMP, JPG, JPEG, or PNG. No remote service is
used.

## Isolated tests and UI acceptance

```powershell
cargo test --offline --manifest-path crates/wallpaper-panel/Cargo.toml
```

All workflow tests inject an in-memory backend and use temporary image/profile
files. On Windows, `self_check()` also creates hidden native controls and drives
the real Apply Preview, Restore, and Close buttons with that injected backend;
it never constructs the system backend. No real desktop setter is used by
tests or `self_check()`.

Physical acceptance still includes multiple monitors, Explorer restart, and
one user-confirmed real preview followed by restoration on the target device.
