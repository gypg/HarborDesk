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
playback.close();
```

`open` accepts one absolute, readable, regular local file. It canonicalizes the path, loads with Media Foundation's asynchronous media engine, disables autoplay and looping, and returns a new generation. Poll regularly to collect decoder events. Polling yields at most one Ready, Ended, or Failed transition for that selection. An asynchronous codec/decode failure moves the player to Failed and permits an immediate subsequent `open`; a caller can instead replace a still-loading selection immediately. Error text and `Display` never include the selected path or media contents.

`stop` pauses and seeks to zero; `play` starts at zero from Stopped/Ended and resumes Paused playback. `resume` requires Paused. `close` and `Drop` release the engine and source. Progress uses `Duration`; duration remains `None` until the runtime reports usable metadata. No system/master volume control is read or changed. The audio stream is assigned Windows `AudioCategory_Media`.

## Injectable backend

UI-independent tests and host integrations can implement `PlaybackBackend` and build `Player::with_backend(backend)`. A backend's `open` should initiate bounded/asynchronous loading; `status` reports readiness, natural completion, or a path-free failure. `PlaybackEvent` carries a selection generation so stale UI work can be ignored.

## Verification

Run `pwsh -NoProfile -File crates/music-playback/tools/test-isolated.ps1` from the repository root. The harness copies the crate to a fresh temporary location, uses its own Cargo target directory, runs `cargo test --offline`, and removes the temporary tree. Deterministic tests exercise lifecycle transitions, load/decode failure and next-file recovery, invalid input, progress, and release. On Windows the same test command runs `self_check`, which creates a temporary invalid-media fixture and a 1.2-second, 16 kHz, mono, 16-bit all-zero PCM WAV, exercises the actual runtime's load/play/pause/resume/stop/natural-end/close flow, then renames and deletes the WAV to check release. The sample bytes are digital silence; the test changes no system volume and does not scan or read personal media.

## Verification record

- Host: Windows 10.0.19045; Rust 1.99.1 / Cargo 1.99.1; `windows` and `windows-core` 0.62.2, `mf.dll` 10.0.19041.4522.
- `pwsh -NoProfile -File crates/music-playback/tools/test-isolated.ps1`: passed offline; 6 unit tests, 1 Windows native integration test, doc tests; native self-check 2.67 s.
- `cargo test --locked --offline -p harbor-music-playback`: passed in the root workspace; 6 unit tests, 1 Windows native integration test, doc tests; native self-check 2.61 s.
- The first native test iteration treated the deliberately expected corrupt-source `Failed` event as a harness failure. Its assertion helper now waits specifically for that error; both full runs above pass with the corrupt-input-to-valid-WAV transition intact.
- The native test reads no personal audio, creates only a 1.2-second, 16 kHz mono 16-bit zero-valued PCM WAV and a short invalid fixture in a unique temporary folder, makes no system/master-volume calls, and confirms source rename/removal after close.
