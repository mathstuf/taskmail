# Task storage

Each watched thread is anchored by a repeatable RFC 5545 TEXT property:

```ical
X-TASK-MAIL-MESSAGE-ID;VALUE=TEXT:original@example.org
X-TASK-MAIL-MESSAGE-ID;VALUE=TEXT:another@example.net
```

The property has TEXT semantics; taskmail writes `VALUE=TEXT` explicitly.
`vobject` handles parsing, TEXT escapes, folding, and serialization. Edits
change the selected UID's link properties in the generic calendar tree, retaining
duplicate unknown properties and sibling components. Writing normalizes the
file to CRLF, canonical folding, and property-name ordering; original physical
formatting is not retained. If the requested links already match the current
task, no serialization, temporary file, or task-file write occurs: the original
bytes, inode, and modification time are preserved.

The migration currently uses a [temporary source snapshot](../vendor/README.md)
pending vobject 0.10.

RFC 5545 §3.3.11 permits escaped line breaks in TEXT values such as summaries.
Other raw control characters are not valid iCalendar TEXT, but display adapters
still sanitize them defensively: input may come from malformed external files.

Multiple VTODOs in one calendar are selected by their individual UID. Ambiguous
duplicate UIDs, including recurrence instances requiring an additional selector,
are rejected rather than guessed. Numeric frontend IDs resolve through Todoman's
`path` command; multi-task frontend paths need an explicit `uid:UID` selector.

Updates atomically replace the file after checking for competing changes.
Taskmail instances coordinate through an advisory lock. Other editors, including
direct Todoman invocations, do not share that lock. Optional
[vdirsyncer coordination](vdirsyncer.md) joins its normal item-sync transaction.
Without cooperating locks, the optimistic file check cannot completely exclude
competing writes: it is not atomic compare-and-swap. Symlink rejection is done
when opening the file, and permissions come from that same open descriptor.
A later `taskmailctl refresh` picks up Todoman edits and
calendar changes. File symlinks are not replaced; nested directory symlinks are
not traversed.

`refresh` rebuilds annotations from active tasks and current thread membership,
including notmuch thread merges. It baselines newly watched threads without
acknowledging new messages on already-watched threads. If an edit succeeds but
refresh fails, the edit remains saved; fix the reported error and refresh again.

Verify that your task editor and synchronization provider preserve repeated
unknown properties. The isolated Todoman integration test exercises its normal
editor and task creation paths without touching existing tasks.
