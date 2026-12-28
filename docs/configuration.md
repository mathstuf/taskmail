# Configuration and profiles

`--config PATH` overrides `TASKMAIL_CONFIG`. Otherwise taskmail uses the OS
configuration directory's `taskmail/config.toml`. Missing or invalid files and
unknown profile selections are reported on stderr, including from Mutt-facing
commands. Display filters preserve message bytes even when configuration fails.

The `dirs` crate supplies native directories:

| Data | Linux | macOS |
| --- | --- | --- |
| Configuration | `$XDG_CONFIG_HOME` / `~/.config` | `~/Library/Application Support` |
| Cache | `$XDG_CACHE_HOME` / `~/.cache` | `~/Library/Caches` |
| Durable state | `$XDG_STATE_HOME` / `~/.local/state` | application-support directory |

Windows is unsupported; non-Unix platform operations are unimplemented.

Cache and durable state default to `taskmail/PROFILE/cache.sqlite3` and
`taskmail/PROFILE/state.sqlite3` beneath those roots. Profile names contain only
ASCII letters, digits, hyphens and underscores. Defaults keep profiles isolated;
explicitly sharing a cache/state path between profiles forfeits that isolation.
Back up durable state if old notification references must survive disk cleanup.

```toml
default_profile = "personal"

[profiles.personal]
task_dirs = ["~/tasks"]
identity_file = "~/.config/mutt/personal-identities.muttrc"

[profiles.work]
task_dirs = ["~/work/tasks"]
todo_config = "~/.config/todoman/work.py"
notmuch_config = "~/.config/notmuch/work"
identity_file = "~/.config/mutt/work-identities.muttrc"
```

`--profile` takes precedence over `TASKMAIL_PROFILE`, which takes precedence over
`default_profile` (or `default` if the setting is omitted). Run
`taskmailctl --profile work config` to inspect effective settings.

Each profile supports:

| Setting | Default | Meaning |
| --- | --- | --- |
| `task_dirs` | `[]` | Recursively searched local iCalendar directories. |
| `cache` | OS cache directory/profile | Rebuildable annotation database. |
| `state` | OS state directory/profile | Durable message history, references, and edit lock. |
| `todo` | `todo` | Todoman executable. |
| `todo_config` | frontend default | Optional Todoman configuration file. |
| `notmuch` | `notmuch` | notmuch executable for indexing queries. |
| `notmuch_config` | frontend default | Optional notmuch configuration, also passed to notmuch-mutt. |
| `notmuch_mutt` | `notmuch-mutt` | View-preparation executable; it invokes `notmuch` from its PATH. |
| `mutt` | `mutt` | Thread viewer executable. |
| `notify_send` | `notify-send` | Desktop notification executable. |
| `identity_file` | absent | Shared static Mutt identity fragment; required for notifications. |
| `sent_query` | absent | Optional extra notmuch filter for replies that should acknowledge ancestors. |
| `vdirsyncer_locks` | `[]` | Optional directory/status-database mappings for existing vdirsyncer collection locks. |

Leading `~` is expanded in all path settings. Relative filesystem paths resolve
against the configuration directory; bare executable names remain PATH lookups.
Environment-variable interpolation inside TOML is deliberately not performed.
If using a custom notmuch executable, make its `notmuch` entry available on the
PATH used by notmuch-mutt too.

Unknown fields are tolerated so a configuration can be deployed before a binary
upgrade. Invalid types and missing selected profiles are still errors.

See [vdirsyncer coordination](vdirsyncer.md) for the inspected SQLite lock
protocol, mapping examples, and its scope. Standalone taskmail locking remains
enabled independently.
