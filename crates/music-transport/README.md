# HarborDesk Windows music transport

`harbor-music-transport` publishes a desktop media session through Windows `SystemMediaTransportControls`. HarborDock calls `WindowsTransport::for_window` with the actual music window on its owner thread. `ISystemMediaTransportControlsInterop::GetForWindow` binds the session to that window without opening a second player or an audio source. The stand-alone, windowless probe uses `MediaPlayer` with automatic command handling turned off. The host publishes its active track, playback state and enabled buttons in one transition; only enabled button events are returned to the host.

## API

```rust
use harbor_music_transport::{
    ButtonAvailability, PlaybackStatus, TrackInfo, WindowsTransport,
};

let mut smtc = WindowsTransport::new()?;
smtc.set_button_availability(ButtonAvailability {
    play: true,
    pause: true,
    previous: true,
    next: true,
    stop: true,
})?;
smtc.set_enabled(true)?;
smtc.update_track(
    TrackInfo::new("Song", Some("Artist".into()), Some("Album".into()))?,
    PlaybackStatus::Playing,
)?;
if let Some(action) = smtc.poll_action()? {
    // Dispatch the requested action to the real player, then publish its new
    // metadata/status using update_track or set_status.
}
smtc.close()?; // unregisters the handler, clears the display, closes session
```

The adapter creates its WinRT media session on a private MTA worker thread; all updates are serialized there, keeping WinRT apartment objects off the host UI thread. Creation, metadata, state, availability and shutdown errors carry the operation and HRESULT, without file paths. `close` is idempotent; `Drop` also requests handler removal and player close. Track metadata is trimmed and validated: title is required (1–512 Unicode scalar values), artist/album are optional (at most 256 each), and control characters are rejected. There is no image/artwork input, playback engine, audio device setting, or visible window.

`Transport<B>` and `TransportBackend` provide an injectable platform-independent seam. Accepted snapshots are committed only after backend application succeeds. Events are rechecked against the latest master enable switch, current-track presence and per-button availability, preventing stale or disabled commands reaching the host player.

## GUI wake callback

The existing `WindowsTransport::new()` remains available without a wake callback.
Both `WindowsTransport` and `WindowsBackend` additionally expose:

```rust
pub type WakeCallback = std::sync::Arc<dyn Fn() + Send + Sync + 'static>;
pub fn new_with_waker(waker: Option<WakeCallback>) -> Result<Self, TransportError>;
```

Pass `Some(Arc::new(move || { /* PostMessage or another non-blocking GUI notification */ }))` to wake the host after each supported SMTC button action is successfully queued. Drain `poll_action()` on the GUI thread, dispatch actions to the real player, then publish its resulting status. `None` is equivalent to `new()`.

The callback can run concurrently on WinRT event threads. Queue acceptance and callback reservation share a short internal lock; callback invocation and release of the host callback happen outside that lock. A failed queue send does not wake the host. `close()` first rejects further queue/wake attempts, waits for callbacks already reserved to finish, then unregisters the handler and closes the session. After `close()` returns, retained old handlers cannot queue or wake; the host callback capture has been released. `Drop` uses the same cleanup.

The callback must promptly post a message or signal and return. It must not wait for the GUI, or synchronously call transport methods such as `close()`, because session shutdown waits for the callback to finish. The probe demonstrates this contract with `Thread::unpark` and synthetic metadata.

## Isolated validation

From the repository root run:

```powershell
pwsh -NoProfile -File crates/music-transport/tools/test-isolated.ps1
```

The script copies only this crate to a unique temporary workspace/target directory, runs offline unit/example checks, and compiles all targets for `x86_64-pc-windows-msvc` offline. It does not touch the repository root manifest or lockfile.

To additionally launch the native probe from that temporary copy on Windows:

```powershell
pwsh -NoProfile -File crates/music-transport/tools/test-isolated.ps1 -WakeRaceRounds 20 -NativeProbeSeconds 2 -KeepArtifacts
```

The Windows probe is runnable without an audio file or window:

```powershell
cargo run --manifest-path crates/music-transport/Cargo.toml --example smtc_probe -- --seconds 30
```

It publishes synthetic test metadata with Paused status, enables all five control events, prints any SMTC events received, and closes the session. It also checks that `close` releases a weakly observed capture of the wake callback. The harness generates its lockfile in the temporary workspace and uses `--locked --offline` thereafter. `-KeepArtifacts` retains the temporary source, lockfile, binaries and `validation.log`; failures retain them automatically.

## Current verification record

2026-12-11, Windows 10 Professional for Workstations `10.0.19045`, Rust/Cargo `1.99.1`, `windows` `0.62.2`:

- The isolated command above passed 13 unit tests and compiled the probe example. Seven wake tests ran for 20 rounds in total, including eight parallel producers, queue rejection, enqueue-versus-close races, waiting for an in-flight callback, callback capture release, and proving the gate lock is available inside the callback.
- One wake test deliberately panics in the injected callback to check unwind containment and cleanup. The panic hook appears in `--nocapture` output; the test passes and close completes.
- `cargo check --locked --offline --target x86_64-pc-windows-msvc --all-targets` passed in the temporary workspace.
- The real two-second Windows probe initialized WinRT, registered SMTC, published synthetic metadata, closed the handler/session, and verified wake callback capture release. It observed zero SMTC events/wakes during that interval.

No physical media keys were exercised. The enqueue/wake ordering and concurrency results come from deterministic tests of the same action sink used by the WinRT handler; the native probe covers session and callback lifecycle. It opens no audio or visible window and makes no volume calls. If an API is unavailable, probe startup reports its actual stage and HRESULT.
