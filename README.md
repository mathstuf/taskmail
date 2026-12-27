# taskmail

Link locally synchronized CalDAV VTODO tasks to email threads, using Todoman,
notmuch, and ordinary Mutt. Licensed under **Apache-2.0 OR MIT**.

This is an early implementation. Features are added in independently tested
commits; see [development notes](docs/development.md) for constraints and gaps.

## Build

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

## Mutt annotation prototype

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
display filter. The cache refresh command is introduced separately.

Benchmark a release build using the executable path printed by Cargo:

```sh
python3 scripts/benchmark.py --binary /path/to/taskmailctl
```

This checks a 50-row redraw against a cache containing 10,000 messages. It
includes process startup but is **not** an end-to-end interactive Mutt test.
