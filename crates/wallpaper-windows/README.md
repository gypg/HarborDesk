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
display count, `IDesktopWallpaper::GetStatus`, and the coarse system
background mode; it never prints monitor IDs or wallpaper paths. The probe
does not invoke any setter.
Native COM activation permits in-process and local `LocalServer32` servers
(`CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER`) and excludes remote activation.
On the current Windows host the read-only probe succeeds with local-server
activation and reports one active display. `GetStatus` reports slideshow while
the user background-mode value reports picture, so the combined static-picture
preflight correctly reports unsupported.

For host-independent tests and other COM wrappers, inject any
`DesktopWallpaperFacade` with `WindowsWallpaperBackend::with_facade`. The
facade returns owned values and coarse, privacy-safe `FacadeError` categories.
The adapter validates candidate paths before querying or setting them, maps a
disappeared display to `CompareSet::Conflict`, and issues one setter call only
after a live read matches the expected value. Immediately before every
wallpaper setter it re-reads the complete target state and requires the
`IDesktopWallpaper::GetStatus` result to be `DWSTATE_NORMAL`. It also requires
Explorer's per-user `BackgroundType` to be the explicitly supported picture
value (`0`), and checks that every captured original target has a non-empty,
readable local file before the first target is changed. Empty paths, solid
color, slideshow, Spotlight, unknown values, missing/unreadable source files,
and unavailable mode information are rejected with a stable
`PreviewRefusal` category. Refusal categories and short display messages are
available through `WindowsWallpaperBackend::last_refusal()` and
`PreviewRefusal::message()`; diagnostic strings never include source paths or
monitor IDs.

Restoration performs the same service/background-mode check immediately
before setting an original path. If the user changes to slideshow, Spotlight,
solid color, or another unsupported mode during preview, the adapter returns a
compare conflict and leaves the recovery journal pending; it does not turn off
the new mode. The caller can show the category using `last_refusal()` and let
the user retry after returning to a supported picture mode.

On Windows 10/11 the adapter is deliberately conservative: it accepts only a
DWORD `BackgroundType=0` (single picture) and `DWSTATE_NORMAL`. `1` (solid
color), `2` (slideshow), and `3` (Windows Spotlight) are left untouched. If a
Windows build, policy, or profile lacks the Explorer value, stores it in an
unexpected type, or denies read access, preview is declined instead of
inferring a static mode from the current image path. Thus some older or
managed installations may keep the desktop unchanged until that setting can
be read explicitly.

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

Tests inject an in-memory facade and temporary image files. They verify
two-display snapshot mapping, read-only status/mode probes, refusal for
`None`/missing/unreadable originals, all-target preflight before the first
setter, rejection of solid-color/slideshow/Spotlight/unknown modes, a slideshow
change before restore, external-change conflicts, one-setter semantics, path
rejection, placement mapping, topology changes, and privacy-safe refusal
categories. Tests never construct the system setter.

## Physical acceptance

The target Windows machine still needs acceptance with its actual multiple
displays, display hot-plug, Explorer restart, managed/background mode
variants, and COM error behavior. Run the read-only `wallpaper-self-check`
first. No real wallpaper change is part of tests or that probe; exercising a
real preview and restoration remains a separate physical-device acceptance
step.
