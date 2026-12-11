# harbor-music-lyrics

Standard-library-only local LRC loading and seek-safe lyric selection for HarborDesk.
The crate never scans directories, accesses a network, writes to a sidecar, opens the
audio file, or retains an open file handle.

## API

```rust
use harbor_music_lyrics::{load_for_track, Lyrics, TrackLyrics};
use std::{path::Path, time::Duration};

let result = load_for_track(Path::new(r"D:\Music\歌曲.flac"))?;
match result {
    TrackLyrics::Missing { sidecar } => {
        // No same-name .lrc exists.
        let _ = sidecar;
    }
    TrackLyrics::Loaded { sidecar: _, lyrics } => {
        let selected = lyrics.at(Duration::from_millis(42_500));
        let now = selected.current_line();
        let next = selected.next_line();
        let _all_simultaneous_lines = selected.current;
        let _wake_at = selected.next_change();
        let _encoding = lyrics.encoding();
        let _issues = lyrics.diagnostics();
        let _ = (now, next);
    }
}
# Ok::<(), Box<dyn std::error::Error>>(())
```

`sidecar_for_track` replaces only the last extension (`song.mix.flac` becomes
`song.mix.lrc`). Loading requires an absolute local-disk track path. Windows network
shares and mapped network drives are rejected. The track is only used to derive the
sidecar name; it is never opened. The `.lrc` is canonicalized and confirmed to remain
on a local drive before bounded, read-only loading. A missing file is
`TrackLyrics::Missing`; an existing file with no timed cues is `Loaded` with an empty
`Lyrics`.

`Lyrics::parse` detects UTF-8, UTF-8 BOM, UTF-16 LE BOM and UTF-16 BE BOM. BOM-less
UTF-8 is strict; use `parse_as` / `load_for_track_as` for an explicitly known
BOM-less UTF-16 file. Unsupported UTF-32 BOMs, malformed sequences, embedded NUL,
and explicit-encoding/BOM disagreement return a path- and content-free error.

Supported timestamps are `[mm:ss]`, `[mm:ss.d]`, `[mm:ss.dd]` and
`[mm:ss.ddd]` (fractional seconds are scaled to milliseconds). Seconds must be
`00`–`59`; minutes use one to four ASCII digits. Multiple timestamps on one source
line create separate cues with the same text. Duplicate timestamps and translated
lines are kept in stable order, with original 1-based line number and tag index.
`[ar:]`, `[ti:]`, `[al:]`, `[by:]`, `[re:]`, `[ve:]`, `[length:]` and `[offset:]`
are recognized as metadata; metadata is excluded from the display text. Unknown
bracket text after a timestamp remains lyric text (e.g. `[Chorus]`). Malformed or
untimed individual lines are skipped and reported through bounded diagnostics.

### Offset sign

`offset_ms()` returns the last valid `[offset:N]` in the file. Positive `N` means
the cue starts **later**: `effective_media_ms = timestamp_ms + N`. Negative `N`
advances the lyric display. Offset applies exactly once to every cue, independent of
where the offset line appears. Cues earlier than media time zero keep their signed
`start_ms`; at position zero they are already current.

## Position selection and UI fallback

`Lyrics::at(Duration)` and `at_ms(u64)` use an immutable, binary-searched cue index;
call again with any position after a seek or backward scrub. `Selection::current`
and `next` are slices of all cues sharing that timestamp. `current_line()` and
`next_line()` return the first cue in each group for a single-line surface.
`display_lines()` previews the first timed group before its start, clears on a timed
blank line, and remains empty for a lyric-free file. `next_change()` yields the next
group's non-negative media timestamp as a `Duration`, suitable for a one-shot UI
timer.

## Input bounds

| Resource | Maximum |
| --- | ---: |
| Encoded sidecar / parser input | 1 MiB |
| Decoded text | 1 MiB |
| Source lines | 20,000 |
| One decoded line | 16 KiB |
| Timestamp tags on one line | 64 |
| Parsed cues | 50,000 |
| Retained diagnostics | 128 (excess count is reported) |
| Offset magnitude | 24 hours in milliseconds |

All limits are checked before unbounded reads/allocations, arithmetic uses checked
decimal parsing or bounded operands, and exact shared lyric strings are shared
between duplicate tags. Diagnostics report kind and line number only, never lyric
text or a user path.

## Offline isolated tests

The crate has an empty local `[workspace]` section so Cargo can test it without
resolving the concurrently changing HarborDesk root manifest or lock file. Use a
dedicated target directory:

```powershell
$target = Join-Path $env:TEMP 'harbor-music-lyrics-target'
cargo test --offline --manifest-path crates/music-lyrics/Cargo.toml --target-dir $target
```

Tests generate tiny text/UTF fixtures and temporary same-name media/LRC files;
they do not read or alter user media.
