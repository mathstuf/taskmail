# taskmail

Link locally synchronized CalDAV VTODO tasks to email threads, using Todoman,
notmuch, and ordinary Mutt. Licensed under **Apache-2.0 OR MIT**.

This is an early implementation. Features are added in independently tested
commits; see [development notes](docs/development.md) for constraints and gaps.

## Build

Requires a current stable Rust toolchain on a Unix system, plus Mutt, notmuch, Todoman, and
`notify-send` (`libnotify`). Todoman needs its `repl` extra for REPL shell escapes.

```sh
cargo build --release --locked
cargo install --path . --locked
taskmailctl --help
```

Configuration lives at `$XDG_CONFIG_HOME/taskmail/config.toml` (by default
`~/.config/taskmail/config.toml`), or use `--config` / `TASKMAIL_CONFIG`.
`taskmailctl config` prints the effective settings. Paths must be absolute;
neither environment variables nor `~` are expanded inside TOML.

```toml
task_dirs = ["/home/me/.local/share/calendars/tasks"]
cache = "/home/me/.cache/taskmail/cache.sqlite3"
sent_query = "tag:sent"
```

Task directories contain local `.ics` files, normally synchronized by vdirsyncer.
taskmail does not contact a CalDAV server itself.

## Task associations

```sh
taskmailctl tasks
taskmailctl link 42 --message-id '<original@example.org>'
taskmailctl unlink 42 --message-id '<original@example.org>'
taskmailctl unlink 42 --thread --message-id '<reply@example.org>'
taskmailctl refresh
```

Without `--message-id`, link/unlink read the Message-ID from an email on stdin.
Without a task reference, they prompt on `/dev/tty`, keeping the email pipe
separate from interactive input. Linking offers existing Todoman IDs or a new
task; unlinking lists only associated tasks.

```sh
taskmailctl link --new --list tasks < message.eml
taskmailctl link --new --summary 'Follow up on deployment' < message.eml
```

New task creation goes through Todoman and respects its configured defaults.
If creation succeeds but linking fails, the new task is retained, not deleted.

[`examples/taskmail.muttrc`](examples/taskmail.muttrc) provides `,ta` (link),
`,tn` (new task), `,td` (unlink message), and `,tD` (unlink thread). It saves and
restores Mutt's pipe options to pass raw email. Copy/adapt it deliberately;
taskmail never installs bindings into your configuration automatically.

Task references accept a Todoman numeric ID or `uid:the-vtodo-uid`. Set
`todo_config` if Todoman needs a non-default configuration file.

Each watched thread is anchored by a persistent, repeated VTODO TEXT property:

```ical
X-TASK-MAIL-MESSAGE-ID:original@example.org
X-TASK-MAIL-MESSAGE-ID:another@example.net
```

Unknown properties, their duplicates, and unrelated folding are preserved when
taskmail edits a file. Updates replace the file atomically and check for changes
before replacement. Taskmail edits share a stable advisory lock. Do not
edit/synchronize the same task concurrently with other programs: external
programs do not share taskmail's transaction and an optimistic check cannot
eliminate every race. Multi-VTODO files (including recurrence exceptions sharing
a file) are rejected rather than edited ambiguously. File symlinks are not
rewritten, and directory traversal does not follow nested symlinks.

The cache and notifications are local; only task associations synchronize through
CalDAV. Verify unknown-property preservation by your server and Todoman before
using real tasks.

## Navigation and short references

```sh
taskmailctl open 42
taskmailctl reference 42 --message-id '<reply@example.org>'  # e.g. n-a14f7c20
taskmailctl open n-a14f7c20
taskmailctl task n-a14f7c20
taskmailctl task n-a14f7c20 --edit
```

`open` builds a disposable symlink Maildir for the complete thread(s). A short
reference selects its triggering thread and searches for the triggering message.
Mail flags in this view do not propagate to the original folders. Do not edit
message contents through the view: the files are symlinks to the originals.

References and notification history live under
`$XDG_STATE_HOME/taskmail/state.sqlite3` (`~/.local/state/taskmail/state.sqlite3`
by default). Override with `state`. This durable state is separate from the
rebuildable annotation `cache`; back it up if references must survive disk
cleanup. References are never reassigned or expired within that state database.

Todoman's `repl` extra enables shell escapes:

```text
$ todo repl
> !taskmailctl open 42
> !taskmailctl open n-a14f7c20
```

Mutt occupies the current terminal until you quit it, then returns to the REPL.
`task` resolves the current Todoman numeric ID rather than trusting an old one.

## Desktop notifications

Set `identity_file` to a **static identity fragment also sourced by Mutt**, and
`sent_query` to a notmuch query matching your actual sent mail. See
[`examples/config.toml`](examples/config.toml) and
[`examples/identities.muttrc`](examples/identities.muttrc).

The fragment supports `set from=...`, `alternates`, `unalternates`, comments,
quoting, and `-group` labels. Patterns are case-insensitive POSIX extended regular
expressions, not Python/Rust regexes or extracted literal addresses. Keep
backslashes in single-quoted patterns. Dynamic `source`, hooks, substitutions,
and unrelated commands are rejected rather than guessed or executed. The rest
of your Mutt configuration must not override these identities without updating
the shared fragment. Non-ASCII locale-specific regex matching is not guaranteed.

```sh
taskmailctl notify --dry-run
taskmailctl notify
```

Chain `taskmailctl notify` into your **existing notmuch `post-new` hook**, after
any tagging that identifies sent mail. Do not replace the existing hook.
OfflineIMAP should continue invoking `notmuch new` as it does today. The hook
needs the desktop user's D-Bus session environment for `notify-send`.

Optional [systemd user units](docs/systemd.md) provide hook-triggered notification
and refresh services plus a desktop-session fallback timer. Installation,
environment overrides, and start-coalescing caveats are documented there.

Example desktop notification:

```text
New task email: Finish deployment

Re: Deployment window
Ref: n-a14f7c20
```

Newly watched threads are baselined silently by link, refresh, or the first
notification check. Subsequent checks use persistent Message-ID sets, not dates
or unread flags. Completed and cancelled tasks are not watched.

Your own mail never generates alerts. A sent reply from an own address also
acknowledges its direct/transitive ancestors, but not sibling branches or later
replies. Drafts do not suppress incoming mail unless your `sent_query`
incorrectly includes them. This works with late-indexed incoming messages, but
cannot anticipate sent mail that has not yet been indexed.

Failed deliveries are retried; successful deliveries are acknowledged even if
another one fails. A crash between desktop delivery and committing state can
still duplicate an alert: desktop delivery and SQLite cannot be one transaction.
Concurrent hooks are serialized. Dry runs do not acknowledge mail or commit
baselines (they may create an empty state database and refresh annotations).

Run `python3 scripts/check-todoman.py` to verify Todoman edits against disposable
local tasks, without reading or changing your real task configuration. CalDAV
server round trips still need testing separately.

`refresh` rebuilds the cache atomically from active tasks and their current
notmuch threads, including thread merges. Link/unlink also refresh it. If the
refresh fails after a successful task edit, the task change remains saved;
fix the error and run `refresh` again. Set `notmuch_config` for a non-default
notmuch database. Calendar synchronization should be followed by `refresh`.

## Mutt annotations

```muttrc
unignore message-id:
set display_filter = "taskmailctl display"
set index_format = "taskmailctl index '%i'|"
```

The formatter prefixes linked messages with `[T]` and asks Mutt to expand the
remaining format normally. Customize with `taskmailctl index --format '...'`
inside the format filter (double `%` signs in that argument to defer expansion
until the second pass). Do not replace an existing display filter blindly;
compose the two filters explicitly if you already use one.

Annotations are display-only: they cannot be searched as real message headers.
Missing, invalid, or locked caches degrade to the original display. The helpers
never run notmuch or scan task directories. Message-ID must be visible to the
display filter. Reopen the message after linking/unlinking to regenerate its
virtual headers. Headers show stable task UIDs; use `uid:UID` in CLI commands.

Benchmark a release build using the executable path printed by Cargo:

```sh
python3 scripts/benchmark.py --binary /path/to/taskmailctl
python3 scripts/check-mutt.py --binary /path/to/taskmailctl
```

This checks a 50-row redraw against a cache containing 10,000 messages. It
includes process startup but is **not** an end-to-end interactive Mutt test.
`check-mutt.py` additionally exercises a real Mutt pseudo-terminal on a generated
10,000-message Maildir and enforces the 200 ms additional-latency budget against
a baseline. It covers failed caches and real link/unlink bindings. Both use
project-local scratch files; neither opens your actual mail or task folders.
