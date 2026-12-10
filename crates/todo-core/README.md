# HarborDesk shared todo core

`harbor-todo-core` provides a synchronous Rust library for independently running HarborDesk processes. It has no dependency on widget crates, calendars, background services, or OS notification settings. Its only third-party dependencies are the workspace-pinned `serde = 1.0.228` and `serde_json = 1.0.157`.

## Storage and process safety

`Store::open_default()` resolves the profile to `%LOCALAPPDATA%/HarborDesk/Todo` and selects `tasks-v1.json`; resolving the path performs no disk writes. `Store::open(data_directory)` accepts an explicitly configured profile data directory. Both `list` and `get` are read-only; a missing store reads as empty, with no directory or database creation.

Each write creates the profile directory if necessary, acquires an exclusive OS lock on the separate `tasks-v1.json.lock` file, rereads the newest versioned JSON document under that lock, applies one operation, then writes and flushes a uniquely named sibling temporary file and atomically replaces the store. Unix uses `flock`; Windows uses `LockFileEx` and `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)`. Contended locks poll for at most two seconds. The separate lock file remains in place so replacement cannot change the inode/file handle another process is locking. Errors contain no file paths or input text.

Row-changing calls require an `expected_revision`. A mismatch returns `Error::RevisionConflict { expected, actual }` and leaves the document untouched. Independent rows are reloaded and saved serially, so cooperating processes do not overwrite one another's newer records. Revisions increase for content edits, completion/deletion/restoration, and reminder claims. IDs are random version-4 UUIDs from the operating-system CSPRNG.

The entire serialized document is limited to 8 MiB and 10,000 rows; titles are limited to 256 Unicode characters, notes to 16 KiB of UTF-8, and dates to valid Gregorian `YYYY-MM-DD` strings for years 0001–9999. Unknown JSON properties, duplicate or malformed IDs, invalid revisions, malformed dates, and incomplete/corrupt records are rejected. An unsupported future version is surfaced distinctly. Failed reads and mutations do not repair or rewrite bad or future-version files. No log is emitted and file contents never include filesystem paths.

## Public API

* `Store::open_default()` / `Store::open(path)`: configure a profile.
* `Store::list(Query::All)`, `Query::Today(date)`, `Query::Date(date)`, and `Query::Deleted`: read an ordered snapshot. Today and Date are exact-date matches; Deleted provides recovery UI access. Active queries exclude soft-deleted rows.
* `Store::get(id)`: read an active row.
* `Store::create(fields)`, `Store::update(id, expected_revision, fields)`, `Store::set_completed(id, expected_revision, bool)`, `Store::delete(id, expected_revision)`, and `Store::restore(id, expected_revision)`: atomically write one row.
* `Store::claim_due(now_utc_ms)`: atomically find active, incomplete, unclaimed reminders whose absolute UTC timestamps are no later than the supplied timestamp; increment each affected row's revision, persist its claim marker, then return a single batch ordered by reminder timestamp and ID. A large backlog after several offline days is one batch, and subsequent calls and competing processes cannot claim the same items again. Editing a reminder to a different timestamp rearms it. Restoring a task retains any existing claim.

Claims are durable at the store/claim boundary: data is flushed and atomically replaced before the batch is returned. `now_utc_ms` is supplied by the caller; this crate does not inspect the local clock, start a daemon, or send notifications. `schema/tasks-v1.schema.json` describes the on-disk envelope. The Rust decoder additionally enforces Gregorian month/leap-day validity, bounded UTF-8 note length, unique task IDs, and cross-field reminder invariants.

## Isolated offline test harness

Run `pwsh -NoProfile -File crates/todo-core/tools/test-isolated.ps1` from any working directory. The harness copies this standalone crate into a fresh temporary directory, uses an isolated Cargo target directory, and invokes `cargo test --offline`; it changes no workspace manifests, lockfile, other crates, or repository build artifacts. Unit tests cover API semantics, schema, validation, query side effects, corruption/future-version preservation, and bounded locking. Integration tests launch independent OS processes to exercise independent-row updates, a same-row expected-revision race, and exactly-once reminder claims.
