# HarborDesk Music Panel

`harbor-music-panel` provides `run() -> Result<(), String>` for the profile-local
Chinese Win32 music queue window. The stable window class is
`HarborDesk.MusicPanel.v1`.

## Native controls

| ID | Control |
| ---: | --- |
| 5801 | Queue list |
| 5802 | Refresh |
| 5803 | Add multiple local audio files |
| 5804 | Remove selected queue entry only |
| 5805 | Play selected track |
| 5806 | Pause / resume |
| 5807 | Previous track |
| 5808 | Next track |
| 5809 | Status text |
| 5810 | Current track text |
| 5811 | Queue heading |
| 5812 | Current-track heading |
| 5813 | 桌面歌词 / desktop lyrics toggle |

All command buttons and the queue list are reachable by Tab. With the queue
focused, Enter plays the selection and Delete removes it from the queue.
Ctrl+O adds files, Ctrl+Left/Right navigates, Ctrl+Space toggles pause, and
Ctrl+L toggles desktop lyrics. The lyrics button also supports Enter / Space.
The multi-file picker does not change the working directory or add entries to
Recent.

Playback is delegated to `harbor-music-playback`, and the queue's stable IDs,
insertion order, refresh, and remove-only behavior are provided by
`harbor-music-library`. The UI polls decoder events only while loading or
playing; pause and idle stop the timer. Failed tracks are attempted at most
once per bounded pass through the queue.

## Desktop lyrics

The user opens the non-modal `HarborDesk.MusicLyricsWindow.v1` surface with
button 5813 or Ctrl+L. It uses the music panel's GUI thread and message pump,
shows without activating, and reads the active playback track's same-name
`.lrc` through `harbor-music-lyrics`. Selecting a different row without playing
it leaves lyrics attached to the audible track. Ctrl+L also works while the
lyrics window has focus; Escape and its close button dismiss it.

Only a visible surface loads lyrics or samples `Playback::position_ms()`.
Loading, missing lyrics, no valid timestamps, and encoding/read errors have
distinct text. Bad LRC input leaves audio playback running. One active track's
parsed result, missing-file result, or error is cached in memory across toggles;
ticks do not rescan directories or reopen the sidecar. A later track switch
invalidates this single-track cache on the user's next explicit open. UTF-8,
BOM/UTF-16 and offset/timestamp handling follow the lyrics library; simultaneous
cues are shown together in source order.

The existing Loading/Playing timer drives visible lyrics from the media clock.
The current cue interval is reused until the next timestamp or a backward
seek. Pause updates the hint and samples the position once, then stops the
timer; resume continues from the backend position. No lyrics timer is added.
Identical snapshots do not rewrite native text. Playback changes, including
natural advance and replaying the same track, close the floating surface;
the user can explicitly reopen it for the new playback. Closing the music
window destroys the owned lyrics window and releases audio.

The second row's fourth button slot holds 5813. The existing 5801–5812 controls,
queue refresh algorithm, scroll-anchor preservation, and queue file format
remain unchanged. Opening, closing and ticking lyrics do not write the queue,
LRC, or media files.

## Online music providers and playback

The online panel is configured with an absolute settings file passed to
`harbor-music50.exe --profile <absolute-profile> --config
<absolute-settings-v2.json>`. Settings version 2 contains `providers` (one to
three validated provider configurations), `default_provider`, and `playback`
(`prefetch` or `stream`). Version 1 provider settings remain readable and
default to complete prefetch. Each provider configuration retains its own
`gateway_url`, lower-case `media_hosts` allowlist, timeout and media-size cap,
optional absolute `credential_store` or explicitly named cookie environment
variable, and `allow_quality_fallback`. Credentials are imported to the
provider's protected session store; Harbor account JWT/PKCE credentials do not
authenticate a QQ or KuGou session. A configured cookie variable must use the
`HARBOR_MUSIC50_` or legacy `HARBOR_MEDIA47_` prefix.

| Provider | Track ID | Search and playback contract | Selectable qualities |
| --- | --- | --- | --- |
| `netease-gateway` | Gateway track ID | Existing NetEase gateway routes and provider-issued, allowlisted media URLs | `standard`, `exhigh`, `lossless`, `hires`, `jyeffect`, `sky`, `jymaster` |
| `qq-native` | `qq:<songMid>` | QQ desktop search and song-detail/Vkey resolution; the song MID and media MID stay distinct; playback resolution requires an imported QQ session | `standard`, `high`, `lossless`, `hires` |
| `kugou-native` | `kugou:<32-hex-hash>` | KuGou search and signed `/v5/url` resolution; search can use the public route, while playable output is accepted only from the provider | `standard`, `high`, `lossless`, `hires` |

The quality selector follows this provider table, so QQ and KuGou do not expose
NetEase-only `jyeffect`, `sky`, or `jymaster` values. NetEase `high` is accepted
as the `exhigh` wire alias. QQ maps Hi-Res/lossless/high/standard to the
`RS01`/`F000`/`M800`/`C400` or `M500` file tiers; KuGou maps its `high`, `flac`,
`320`, and `128` response tiers and validates the reported actual quality.
Requested and actual quality are kept separately. Automatic tier fallback is
disabled by default and requires `allow_quality_fallback: true`; entitlement,
preview-only, expired, rate-limit, transport, and contract failures retain
separate error codes. A lower tier is never reported as the requested tier.

`prefetch` downloads a complete provider file before it enters the queue. In
`stream` mode, the queue stores a versioned `.hstream` descriptor and Media
Foundation asks the provider URL for bounded 64 KiB HTTP byte ranges as the
decoder needs them. A complete stream is hash-named in the profile cache and
indexed by `stream-cache-v1.json`; reopening a matching descriptor validates
provider, track, quality, account generation, file length and SHA-256 before
using the local copy. Part files are removed on cancellation and failed
assembly, and the previous valid index is retained as a content-addressed
backup before replacement. Index writes use a short sibling temporary filename
so long profile paths do not gain another extension-derived path segment.

The online request has a cancellation token and a generation. Cancel and
selection replacement discard stale completions; the cancelled worker remains
owned until its bounded I/O returns, preventing an unbounded sequence of
background workers. Replacing a playing selection closes the previous Media
Foundation source; closing the music panel cancels its request, drops the stream
source, and destroys the owned lyric/visual surfaces. Decoder, HTTP, platform
session and cache-index errors remain observable in the panel status and stream
evidence. A cache-index write warning does not relabel a completed media
download as a platform entitlement failure.

QQ online lyrics are decoded from the provider's QRC response, including its
encrypted form and translation text. KuGou lyrics use the hash candidate and
KRC download endpoints. NetEase lyrics keep the gateway's YRC/QRC/LRC parsing
and translation fields. The resulting timed document is stored beside the
stream descriptor or prefetched media in `lyrics-v1.json`; the lyrics panel and
visual runtime consume that structured document against the active playback
clock. Provider lyric errors are reported separately while usable audio keeps
playing. `.yrc`, `.qrc`, and `.krc` local sidecars remain supported.

Platform qualifications remain separate from controlled loopback contracts:
QQ login, KuGou login where required, full-song entitlement, and the returned
quality must be recorded from actual platform responses. Local loopback tests
verify request shapes, cancellation, byte ranges, cache recovery and UI
integration; they do not qualify real-platform access.

## Optional sourced visual runtime

The visual runtime is enabled only when `--visual-config <absolute-json>` is
provided and the user opens it from the online panel. The version 1 visual
configuration fields are `browser` (absolute Edge executable), `assets`
(absolute directory), `mode`, and optional `headless`. The asset directory must
contain `manifest50.json`, `host50.js`, and `index50.html`; every listed asset is
SHA-256 checked before serving. `harbor-music-visuals` serves the static local
browser modules on an ephemeral loopback port and launches Edge in an owned
profile and Windows Job. Audio playback, provider credentials and the queue
remain in Rust.

The sourced runtime exposes these 15 scene modes: `mineradio`, `classic`,
`cadenza`, `partita`, `fume`, `tilt`, `monet`, `sonnet`, `cappella`, `diorama`,
`pendolo`, `tempera`, `nebbia`, `hanabi`, and `machi`. `mineradio` uses the
standalone Folia/Mineradio Three.js stage. The other 14 modes load the sourced
Folia renderer bundles in a same-origin iframe; the local bundles include React
and ReactDOM 19.3.0 and their mode dependencies. The host passes timed lyrics,
playback state, visibility, preferences, and the validated 32-bin spectrum over
the local message bridge. All browser modules and licenses are under
`crates/music-visuals/assets/` and are SHA-256 checked before serving. Three.js
0.128.0 is part of the Mineradio renderer. esbuild 0.25.12 is recorded as a
build-time bundler; the running program uses the shipped static ESM files.

The sourced scene renderers and their minimal local host are included. Before
removing a Folia iframe, the host requests its upstream `pagehide` cleanup and
waits up to five seconds for an acknowledgment after React unmounts the scene.
The wider Lume online-provider Node runtime, Electron shell, account/provider
UI, remote asset loading, and optional Star River effect are outside this
integration. The configured browser supplies WebGL. Shutdown closes the audio
loopback source, joins its capture worker, disposes the renderer, and closes the
owned browser Job. `visual-owned/visual-shutdown.json` records Folia cleanup
acknowledgment, process and renderer release, audio status, packet count, and
successful worker join.

The optional audio feed follows `02` GlassBoard `IslandAudio.cs`: WASAPI render
loopback from the default `eRender/eConsole` endpoint, a 1024-point FFT, and 24
log-spaced display bands. HarborDock publishes those levels as `eq24` and
interpolates them to the Folia host's 32 normalized `analysis.bins`. This is
visual spectrum data; it does not apply equalizer gain to playback. GlassBoard's
`AudioCore.cs` separately controls Windows output-device volume and mute.
GlassBoard's `Controller.ApplyGameMode` and `GameModeRules.Suppressed` coordinate
global window visibility. HarborDock's host owns that policy and can publish
`visible: false` or close the optional runtime; the music crate does not change
Dock or global game-mode code.

`02` GlassBoard's `MusicEngine.cs` provides local `MediaPlayer` playback and
GSMTC session control, and `IslandLyrics.cs` includes QQ lyric lookup. It has no
QQ/KuGou online playback provider chain, so the provider and byte-range
contracts follow `01` Lume and the music parity catalog.

## Rebuild, upgrade, and rollback

The panel owns the configuration bridge to `harbor-online-music`,
`harbor-music-playback`, and `harbor-music-visuals`. The online provider quality
catalog is shared through `Quality::for_provider`; playback uses the existing
`IMFByteStream`/`IMFMediaEngine` source boundary, and account storage continues
to own the protected session format and named cache lock. This change does not
alter the settings v2 schema, queue format, cache index v1 schema, account
store, root Cargo workspace, or Dock baseline.

Build and test from an external staging copy so generated lock changes, targets,
logs, and runtime evidence stay outside the source and frozen baseline. The
staging helper excludes source `target` and old in-copy QA output, preserves the
source tree, and records its input identity outside the repository:

```powershell
$R = 'F:\project\codex\rust桌面美化'
$Q = Join-Path $R 'GitHub\qa-next\resume-ci34-24cdbac3\music50-active'
$source = Join-Path $R 'workcopies\goal42-music-parity\music50-20261212\HarborDesk'
$stage = Join-Path $Q 'stageNN\HarborDesk'
& (Join-Path $source 'tools\music50-qa\Stage-Music50.ps1') `
  -SourceRoot $source -QaRoot $Q -StageRoot $stage
$attempt = 'attemptNN'
$env:HARBOR_MUSIC50_QA_ROOT = Join-Path $Q $attempt
$env:HARBOR_MUSIC50_TARGET_DIR = Join-Path $Q 'target\music50'
Push-Location $stage
python -B tools/music50-qa/run.py "$attempt-panel" `
  cargo test --offline -p harbor-online-music -p harbor-music-playback `
  -p harbor-music-panel -p harbor-music-visuals
Pop-Location
```

The wrapper records the command under a fresh attempt, uses a private
Desktop/Windows Job, and writes command output and cleanup evidence to the
external QA root. Give each code snapshot a new stage path and each run a new
attempt name.

Upgrade by replacing only the built music panel binary and its matching
`crates/music-visuals/assets/` payload; preserve the user's profile and cache.
Roll back by restoring the prior binary and matching visual asset payload. The
stream descriptor and cache index remain v1, so rollback does not require a
profile migration or cache deletion. Controlled loopback receipts qualify the
request, stream, cache, and UI contracts; QQ/KuGou account and entitlement
qualification comes only from real platform responses.

Run the isolated model/native contract tests in the external staging repository
with a fresh external QA root and target directory:

```powershell
$env:HARBOR_MUSIC50_QA_ROOT = 'Q:\music50-qa\attemptNN'
$env:HARBOR_MUSIC50_TARGET_DIR = Join-Path $env:HARBOR_MUSIC50_QA_ROOT 'target'
python -B tools/music50-qa/run.py attemptNN-panel cargo test --offline `
  -p harbor-online-music -p harbor-music-playback `
  -p harbor-music-panel -p harbor-music-visuals --bins
```

`self_check()` uses temporary queue data and locally generated silent WAV
fixtures. On Windows it also runs a hidden/off-screen integration check for
real backend-position lyric changes, pause/resume with no paused timer, cached
LRC after a temporary fixture rename, missing/bad/untimed lyrics, Tab and
Enter/Space/Ctrl+L, a 64-row queue's scroll anchor, source changes, and owned
window release without `WM_QUIT`. Media and LRC reads use these temporary
fixtures.

The wrapper takes the attempt name first and then the exact Cargo command. Give
each rerun a new attempt name; keep failed attempts and their original logs.
