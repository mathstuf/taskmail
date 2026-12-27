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
