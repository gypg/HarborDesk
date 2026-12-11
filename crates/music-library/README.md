# HarborDesk local music queue core

`harbor-music-library` stores a profile-local queue of explicitly selected audio files. Test this workspace library with `cargo test --offline --locked -p harbor-music-library`. Playback and the Dock UI are separate from queue storage.

## UI-facing API

```rust
use harbor_music_library::MusicLibrary;

let mut queue = MusicLibrary::open_default()?;
let report = queue.add_selected_files([selected_path_a, selected_path_b])?;
let first_id = queue.tracks().first().map(|track| track.id().to_owned());
let now_playing = queue.current();
let next = queue.next()?;
let previous = queue.previous()?;
if let Some(id) = first_id { queue.remove(&id)?; }
```

`MusicLibrary::open_default()` selects `%LOCALAPPDATA%/HarborDesk/Music/music-queue-v1.json`; `open_in(profile_dir)` supports an explicit absolute local profile directory. Opening and reads do not create profile configuration. Call `add_selected_files` with only paths the user explicitly picked: it does not walk directories. Supported extensions are mp3, m4a/m4b, aac, flac, wav/wave, ogg/oga, opus, wma, aif/aiff, alac, and amr (case-insensitive). Each selection is checked for an absolute local path, supported extension, existing regular file, and readability; rejected selections are reported per-item in `AddReport` and do not block valid neighboring selections.

The queue preserves the order in which tracks were added. Each track has a stable UUID-v4; file names are display titles, so two files named `song.wav` can be selected independently. Re-adding a canonical path is a duplicate. `select(id)` persists the chosen track; `next()` and `previous()` navigate the latest stored queue and wrap at either end. Removing the current track selects the track now in its position (or the last track), and removing the last track clears the cursor. Removal never changes the media file. Reopening restores IDs, paths, order, and cursor. Import checks the selected path and its resolved target, opens the regular file, and leaves decoding to the player. A file that disappears after import stays in the queue so it can be identified and removed.

## Persistence and bounds

The version-1 envelope is `{ "version": 1, "tracks": [{"id":"...","path":"..."}], "cursor":"..." }`; see `schema/music-queue-v1.schema.json`. Limits are 10,000 tracks, 8 MiB JSON, and 32,768 UTF-8 bytes per path. Unknown properties, malformed/duplicate UUIDs, duplicate canonical paths, invalid cursor references, invalid paths, malformed JSON, oversized documents, and unsupported versions do not get repaired or rewritten. Bad or future-version files open in `LibraryMode::ReadOnly(reason)`; mutation returns `LibraryError::ReadOnly` and preserves the original bytes. Errors expose no path or input text.

Each changed operation acquires a bounded OS writer lock, rereads the latest document, applies one mutation, flushes a uniquely named sibling temporary file, and atomically replaces the JSON. Independent process writes therefore retain each other's entries and cursor state. Unix uses `flock`; Windows uses `LockFileEx` and `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)`. Media files are never renamed or deleted.

## Offline isolated tests

Run `pwsh -NoProfile -File crates/music-library/tools/test-isolated.ps1` from the repository root. The script copies this crate to a fresh temporary directory, sets a separate Cargo target directory, runs `cargo test --offline`, and cleans its temporary tree. Unit tests cover import filtering after path resolution, same-name files, insertion order, stale views of a queue that is emptied and refilled, selection by stable ID, cursor restoration, media preservation, read-only missing paths, and byte-preserving corrupt/future-version handling. A separate child-process test repeats concurrent additions five times and checks that both files and their distinct IDs survive.
