# Coordinating edits with vdirsyncer

Taskmail always retains its standalone edit lock. By default that coordinates
taskmail instances only; unrelated programs must cooperate to exclude writes.
For **vdirsyncer 0.20.0 normal item synchronization**, taskmail can additionally
join the lock vdirsyncer already holds, without wrapping its scheduled command.

## Inspected locking protocol

In vdirsyncer 0.20.0:

- `cli/utils.py::get_status_path(..., "items")` selects a collection's SQLite
  status database.
- `sync/status.py::_exclusive_transaction` executes `BEGIN EXCLUSIVE TRANSACTION`.
- `sync/__init__.py::sync` holds that transaction while fetching collection
  contents and applying item uploads, updates, and deletions.

There is no corresponding `flock` file. Taskmail instead takes a competing
SQLite `BEGIN IMMEDIATE` write transaction. That excludes vdirsyncer's
transaction in both rollback-journal and WAL modes, without changing its journal
mode or issuing status-data updates. Release rolls back the untouched transaction.

This uses an internal vdirsyncer protocol, not a promised public integration API.
The inspected schema version is **1**; verify the protocol when upgrading
vdirsyncer. `repair`, metadata synchronization, status migrations/replacement,
and unrelated editors are **not** protected by this item-sync transaction.

## Configure each collection

After an initial successful vdirsyncer sync has created its SQLite status files:

```toml
[profiles.work]
task_dirs = ["~/.local/share/calendars/work-tasks"]

[[profiles.work.vdirsyncer_locks]]
task_dir = "~/.local/share/calendars/work-tasks"
status_database = "~/.local/state/vdirsyncer/work/tasks.items"
```

Use the actual status path from vdirsyncer's `[general] status_path`:

- With a collection: `STATUS_PATH/PAIR/COLLECTION.items`.
- With `collections = null`: `STATUS_PATH/PAIR.items`.

`COLLECTION` is the configured collection alias/name, not necessarily the local
directory basename or server collection ID. An explicit collection mapping can
rename it. Do not point at `.metadata`, `.collections`, or the legacy JSON status.

Bindings apply to task paths beneath `task_dir`, with paths canonicalized for
matching. Add more entries for more collections, or multiple pairs that can
write the same collection. Duplicate databases are locked once, in a stable
order. Unmapped collections continue to use standalone taskmail locking only.
Paths support `~` and configuration-relative values like other settings.

## Behavior and limits

- The standalone lock is acquired first and remains enabled with or without
  vdirsyncer bindings.
- Existing-task link/unlink operations acquire the mapped status lock and then
  re-read the VTODO before applying their change. The external transaction is
  released before annotation refresh and notification bookkeeping.
- Noninteractive task creation temporarily locks all configured collections
  because the frontend's destination path is not yet known.
- `taskmailctl task ... --edit` holds the mapped lock while the editor is open.
  This can make vdirsyncer hit its own SQLite busy timeout; retry that sync after
  editing. Direct Todoman invocations do not participate automatically.
- Display/index queries never acquire these locks.
- If synchronization already holds a needed lock, taskmail immediately reports
  that the edit was not made and should be retried. It does **not** queue the
  edit silently. Nonblocking acquisition also avoids waiting on one collection
  while holding another.
- Missing databases, legacy formats, and unsupported schemas are errors; taskmail
  never creates or migrates a vdirsyncer status database or silently downgrades
  to uncoordinated editing.

Do not invoke guarded edits from vdirsyncer's filesystem `post_hook`: that hook
runs inside the transaction already holding the lock. Likewise do not delete or
recreate status databases while editing. These guarantees rely on the configured
database being the one used by every normal sync that writes the collection.

`scripts/check-vdirsyncer.py` runs against the real Python `SqliteStatus`
implementation in separate processes, using disposable task/status files. It
checks both lock directions, rejects missing status, and verifies that taskmail
does not change the status database.
