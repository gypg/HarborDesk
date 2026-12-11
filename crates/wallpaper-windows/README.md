# harbor-wallpaper-windows

`harbor-wallpaper-windows` adapts Windows `IDesktopWallpaper` to the
`harbor_wallpaper_core::WallpaperBackend` contract. It enumerates display
targets, snapshots per-target wallpaper paths and the global placement, and
implements explicit per-monitor and placement compare-before-write calls.

## API

```rust,no_run
use harbor_wallpaper_windows::WindowsWallpaperBackend;

let mut backend = WindowsWallpaperBackend::connect()?;
let probe = backend.self_check()?;
println!("active display targets: {}", probe.monitor_count);
// `self_check` does not read wallpaper paths/monitor IDs or invoke setters.
# Ok::<(), harbor_wallpaper_windows::FacadeError>(())
```

The crate also includes a small read-only probe:

```powershell
cargo run --offline --manifest-path crates/wallpaper-windows/Cargo.toml --bin wallpaper-self-check
```

It prints only interface availability, API capability flags, and the active
display count; it never prints monitor IDs or wallpaper paths.
Native COM activation permits in-process and local `LocalServer32` servers
(`CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER`) and excludes remote activation.
On this Windows 10 host the count-only probe succeeds with local-server-only
activation and reports one active display.

For host-independent tests and other COM wrappers, inject any
`DesktopWallpaperFacade` with `WindowsWallpaperBackend::with_facade`. The
facade returns owned values and coarse, privacy-safe `FacadeError` categories.
The adapter validates candidate paths before querying or setting them, maps a
disappeared display to `CompareSet::Conflict`, and issues one setter call only
after a live read matches the expected value.

`IDesktopWallpaper::SetWallpaper` documents a full file path and offers no
documented operation for restoring an empty per-monitor path. The native
facade therefore returns `UnsupportedOperation` for that restore case rather
than guessing at null/empty-string behavior; the core keeps its transaction
pending for an explicit caller decision.

The Windows API has no atomic compare-and-set primitive. A different desktop
writer can change state in the narrow interval between the adapter's read and
its single setter call; the adapter describes this as best-effort
compare-before-write, not unconditional race protection. Enumeration and
snapshot likewise span multiple COM calls; a changed monitor count is reported
as `TopologyChanged` rather than returned as a complete snapshot.

## Isolated verification

```powershell
cargo test --offline --manifest-path crates/wallpaper-windows/Cargo.toml
```

Tests inject an in-memory facade and verify two-display snapshot mapping,
read-only self-check behavior, external-change conflicts, one-setter semantics,
path rejection, placement mapping, topology changes and error categories. The
crate does not include a UI or invoke setters during its local self-check.

## Physical acceptance

The target Windows machine still needs acceptance with its actual multiple
displays, display hot-plug, wallpaper replacement and COM error behavior. Run
the read-only `self_check` first; real wallpaper changes remain an explicit
caller action and are not part of tests or self-check.
