# HarborDesk local music playback core

`harbor-music-playback` opens and controls one explicitly selected local audio file through Windows Media Foundation. It is a root workspace member. Run `cargo test --offline --locked -p harbor-music-playback` from the workspace root; the native integration test uses a generated silent WAV.

## UI API

```rust
use harbor_music_playback::{Playback, PlaybackEventKind, PlaybackStatus};
use std::{path::Path, time::Duration};

let mut playback = Playback::new()?;
let generation = playback.open(Path::new(r"C:\Music\song.wav"))?;
// Poll on a UI timer; ignore events whose generation is stale.
if let Some(event) = playback.poll()? {
    match event.kind {
        PlaybackEventKind::Ready => playback.play()?,
        PlaybackEventKind::Ended => { /* advance the queue */ }
        PlaybackEventKind::Failed(message) => { /* show error and advance */ }
    }
}
playback.pause()?;
playback.resume()?;
playback.stop()?;
let progress = playback.progress()?;
let is_playing = playback.status() == PlaybackStatus::Playing;
let _position: Duration = progress.position;
let _position_ms: Option<u64> = playback.position_ms();
playback.close();
assert_eq!(playback.position_ms(), None);
```

`open` accepts one absolute, readable, regular local file. It canonicalizes the path, loads with Media Foundation's asynchronous media engine, disables autoplay and looping, and returns a new generation. Poll regularly to collect decoder events. Polling yields at most one Ready, Ended, or Failed transition for that selection. An asynchronous codec/decode failure moves the player to Failed and permits an immediate subsequent `open`; a caller can instead replace a still-loading selection immediately. Error text and `Display` never include the selected path or media contents.

`stop` pauses and seeks to zero; `play` starts at zero from Stopped/Ended and resumes Paused playback. `resume` requires Paused. `close` and `Drop` release the engine and source. Progress uses `Duration`; duration remains `None` until the runtime reports usable metadata. No system/master volume control is read or changed. The audio stream is assigned Windows `AudioCategory_Media`.

`position_ms(&mut self) -> Option<u64>` reads the current Media Foundation `IMFMediaEngine::GetCurrentTime` value, in whole milliseconds truncated toward zero. It returns `None` while Empty/Loading/Failed, after close, if the native engine has no ready audio stream or has a media error, and for negative/non-finite/out-of-range clock values. Valid zero is `Some(0)`. Ready/Playing/Paused/Stopped/Ended selections expose their current native position; reading it neither advances controller state nor consumes events. Continue polling for Ready/Failed transitions as usual.

## Injectable backend

UI-independent tests and host integrations can implement `PlaybackBackend` and build `Player::with_backend(backend)`. A backend's `open` should initiate bounded/asynchronous loading; `status` reports readiness, natural completion, or a path-free failure. `PlaybackEvent` carries a selection generation so stale UI work can be ignored.

`PlaybackBackend::position_ms` is an optional method with a default of `None`, preserving existing injected backends. Implement it to supply a valid clock; `Player` also gates access on the controller's ready/failed/closed state.

## Verification

Run from the repository root:

```powershell
pwsh -NoProfile -File crates/music-playback/tools/test-isolated.ps1 -NativeRounds 3 -KeepArtifacts
```

The harness copies the crate to a unique temporary workspace, appends `[workspace]` only to that copy, generates a temporary lockfile offline, then runs `cargo test --locked --offline` with its own target directory. `-KeepArtifacts` retains source, lockfile, binaries and `validation.log`; failures retain them automatically. A successful default run removes its temporary tree.

Deterministic tests cover invalid clock conversion, state gating, pause holding, stop reset, failure recovery and close. The native check creates a corrupt fixture plus 1.2-second and 450-millisecond, 16 kHz, mono, 16-bit all-zero PCM WAVs under names containing Chinese characters, spaces, `#` and `%`. It checks `position_ms` before readiness, on decoder failure, during play/pause/resume/stop, and after close; it also checks natural end and source rename/removal. Paused native sampling permits 80 ms of initial command-settling drift over a 120 ms interval. Sample bytes are digital silence, with no personal-media or volume access.

## Verification record

- Host: Windows 10.0.19045; Rust 1.99.1 / Cargo 1.99.1; `windows` and `windows-core` 0.62.2, `mf.dll` 10.0.19041.4522.
- 2026-12-11 isolated command above: 8 unit tests and doc tests passed, plus 3/3 full native self-check rounds (3.21 s, 3.13 s, 3.07 s).
- Native `position_ms` samples for the three rounds: ready `0`; playing `166, 166, 167`; immediate paused `166, 166, 167`; held after 120 ms `180, 180, 180`; resumed `266, 267, 267`; stopped `0`; closed `None`. Empty, Loading and corrupt-source Failed also returned `None`.
- The byte-stream loading sequence remains `SetPreload` then `SetSourceFromByteStream`, with no subsequent `Load`. All three rounds recovered from a corrupt source, decoded both Unicode/special-character silent WAVs, and released the source for rename/removal.
