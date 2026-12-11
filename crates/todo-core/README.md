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

## Ordered first-level subtasks

`Store::subtasks()` returns a profile-matched `SubtaskStore` for the independent `subtasks-v1.json` sidecar. `SubtaskStore::open(path)` and `SubtaskStore::open_default()` are also available. The UI-facing API is:

```rust
let store = Store::open_default()?;
let subtasks = store.subtasks();
let rows = subtasks.list(&parent_task_id)?; // insertion order; absent parent is empty
let created = subtasks.create(&parent_task_id, "Prepare materials")?;
let renamed = subtasks.rename(&parent_task_id, &created.id, created.revision, "Gather materials")?;
let done = subtasks.set_completed(&parent_task_id, &renamed.id, renamed.revision, true)?;
let undone = subtasks.set_completed(&parent_task_id, &done.id, done.revision, false)?;
let removed = subtasks.remove(&parent_task_id, &undone.id, undone.revision)?;
```

Each `Subtask` exposes a stable random UUID, a revision starting at 1, a title, and its completion state. Repeated titles are allowed; order is the insertion order returned by `list`, and removing a row closes its position without reordering other rows. Rename, completion changes, and removal compare the expected row revision against the latest record while holding the sidecar's OS lock. Stale writes return `Error::RevisionConflict`; a removed or wrong-parent ID returns `Error::NotFound`. Repeating an identical rename or completion state is a true no-op: it keeps the revision, file bytes, and modification time unchanged.

The sidecar stores only parent UUIDs and child rows. Listing checks only the sidecar. Updating children checks the parent without editing `tasks-v1.json`, so the task document format is unchanged. Soft deletion/restoration and rollback/replacement of the task document preserve the UUID-keyed child relation; children are not automatically hidden or deleted when a parent task is deleted. Parent IDs must be valid lowercase UUID-v4 values. Titles are nonblank, NUL-free, and at most 256 Unicode scalar values. Limits are 1,000 children per parent, 10,000 parent records, 50,000 total children, and 8 MiB serialized JSON. `schema/subtasks-v1.schema.json` documents the version-1 envelope; Rust also enforces unique parent/child IDs and the global child limit.

Every mutation requires an active parent task. The API first checks the parent read-only so an absent or soft-deleted parent does not create profile configuration; it then acquires locks in the fixed order `tasks-v1.json.lock` followed by `subtasks-v1.json.lock`, rereads the parent while holding its lock, and only then applies the subtask mutation. This serializes child writes with deletion/restoration in other processes: a child write either commits while the parent is active before a later deletion, or returns `Error::NotFound` after deletion. Subtask operations only read `tasks-v1.json`; they never write the parent record. Listing remains read-only and can retrieve retained children by UUID while the parent is soft-deleted.

The subtask sidecar is reread under its dedicated lock, then serialized to a sibling temporary file, flushed, and atomically replaced using the shared core writer. Corrupt, oversized, or future-version sidecars cause an error and retain their original bytes. Reads and missing parents do not create directories or files. No-op mutations do not replace the JSON document. No path is serialized or logged. Since the sidecar is independent, task-store fallback continues to read its prior `tasks-v1.json` bytes while the subtask relationship remains available by the same parent UUID.
