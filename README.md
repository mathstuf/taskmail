# taskmail

Cross-link CalDAV tasks and email threads. Associations are stored as repeatable
properties on each VTODO, so they travel with the task. Synchronization is left
to other mechanisms.

The core handles task associations, local state, and cached lookups. The current
deployment adapters use **Todoman** for frontend task IDs/creation/editing,
**notmuch** for thread discovery, **notmuch-mutt/Mutt** for viewing mail and
display annotations, and **notify-send** for desktop notifications. These are
adapters, not interchangeable backends that taskmail already implements.

## Install and configure

```sh
cargo install --path . --locked
taskmailctl --help
```

Use a current stable Rust toolchain and Unix with the required external tools.
Windows is unsupported; non-Unix platform operations are unimplemented.
See [configuration](docs/configuration.md) for every setting and platform-specific
configuration/cache/state locations.

```toml
default_profile = "personal"

[profiles.personal]
task_dirs = ["~/.local/share/calendars/tasks"]
identity_file = "~/.config/mutt/personal-identities.muttrc"

[profiles.work]
task_dirs = ["~/work/tasks"]
identity_file = "~/.config/mutt/work-identities.muttrc"
```

Select a profile with `--profile NAME`, `TASKMAIL_PROFILE`, or `default_profile`,
in that order. Leading `~` is expanded in paths. Relative filesystem paths are
relative to the configuration file, not the caller's working directory.
Unknown settings are accepted to permit staged configuration upgrades.

## Use

```sh
taskmailctl --profile personal tasks
taskmailctl link 42 < message.eml
taskmailctl link --new --summary 'Follow up' < message.eml
taskmailctl unlink 42 --thread < message.eml
taskmailctl open 42
taskmailctl task n-a14f7c20 --edit
taskmailctl notify
```

Generic selectors use `uid:the-vtodo-uid`; numeric IDs are supplied by Todoman.
Short `n-…` references identify a notification's task and message within the
selected profile. The prefix distinguishes them from numeric frontend IDs and
UID selectors.

## Guides

- [Task storage and synchronization](docs/tasks.md)
- [Optional vdirsyncer lock coordination](docs/vdirsyncer.md)
- [Mutt, Todoman, notmuch, and desktop notifications](docs/integrations.md)
- [Configuration and profiles](docs/configuration.md)
- [systemd user deployment](docs/systemd.md)
- [Development](docs/development.md)

Licensed under **Apache-2.0 OR MIT**.
