# HarborDesk dock-startup

Profile-local storage for the user's explicit next-launch placement preference.
`Mode::Window` is the default; `Mode::Edge` requests edge placement. This crate
stores a preference only and does not implement operating-system startup or
launch HarborDesk automatically.

```rust
use harbor_dock_startup::{Mode, Store};
use std::path::Path;

let store = Store::open_in(Path::new(r"C:\TestProfile\AppData\Local\HarborDesk"))?;
let next_launch = store.read()?;
store.set(Mode::Edge)?;
# Ok::<(), harbor_dock_startup::Error>(())
```

`open_in` requires an absolute profile directory and does not create it.
Reading a missing preference returns `Mode::Window` without creating files.
`set` is the explicit persistence operation. Repeating the already stored mode
does not rewrite the file. The versioned file is `dock-startup-v1.json`.
Malformed or unsupported-version files return an error and are preserved.

Concurrent writes are serialized by a profile-local OS file lock; updates are
written to a same-directory temporary file and atomically replaced.

Offline tests:

```powershell
cargo test --offline --manifest-path crates/dock-startup/Cargo.toml
```
