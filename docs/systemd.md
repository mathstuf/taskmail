# systemd user deployment

The units in [`contrib/systemd/user`](../contrib/systemd/user) provide:

| Unit | Purpose |
| --- | --- |
| `taskmail-notify.service` | Run `taskmailctl notify`, which also refreshes annotations. |
| `taskmail-refresh.service` | Refresh annotations and baseline newly linked threads after calendar sync, without sending notifications. |
| `taskmail-notify.timer` | Optional fallback: check one minute after activation, then two minutes after each notification check finishes. |
| `taskmail-notify@.service` / `taskmail-refresh@.service` | The same operations for a named configuration profile. |
| `taskmail-notify@.timer` | Independent notification scheduling for a named profile. |

These are **user** units, not root services. They do not synchronize mail or
calendars, run `notmuch new`, or implement a daemon. Keep your existing
OfflineIMAP, notmuch, and vdirsyncer arrangements.

## Install

First install `taskmailctl`, configure task directories, shared Mutt identities,
and `sent_query`, and test `taskmailctl notify --dry-run` in your desktop session.
Then, from the project directory:

```sh
for unit in contrib/systemd/user/*; do
    install -Dm644 "$unit" \
        "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/${unit##*/}"
done
systemctl --user daemon-reload
systemctl --user start taskmail-notify.service
```

Installing files does not enable scheduling. Neither oneshot service needs to
be enabled; start them from hooks or let the optional timer start notification
checks:

```sh
systemctl --user enable --now taskmail-notify.timer
systemctl --user list-timers taskmail-notify.timer
```

For multiple profiles, enable named instances instead of the default-profile timer:

```sh
systemctl --user enable --now taskmail-notify@personal.timer taskmail-notify@work.timer
systemctl --user start taskmail-refresh@work.service
```

Use matching instances in synchronization hooks. The instance explicitly passes
`--profile`, so an environment-file default cannot accidentally select a
different profile.

The timer is attached to `graphical-session.target` and stops with that target.
It is intended for desktop sessions, not headless lingering. If your window
manager does not manage `graphical-session.target`, start and stop the timer
explicitly from your session lifecycle instead. Do not enable lingering merely
to deliver desktop notifications. There is no resume/backlog timer stamp;
the next check discovers unacknowledged mail from taskmail's durable state.

## Executable and configuration paths

The services use `/usr/bin/env` to find `taskmailctl`, with an explicit `PATH`
containing `~/.local/bin`, `~/.cargo/bin`, `/usr/local/bin`, `/usr/bin`, and
`/bin`. This also applies to subprocesses such as notmuch and `notify-send`.
They do not source shell startup files.

By default `TASKMAIL_CONFIG` is explicitly set to
`%E/taskmail/config.toml`, where `%E` is the user manager's XDG configuration
directory (normally `~/.config`). Missing configuration therefore fails visibly
rather than silently rebuilding an empty cache.

For custom locations, create `%E/taskmail/environment`, for example:

```ini
TASKMAIL_CONFIG=/home/me/config/taskmail.toml
TASKMAIL_PROFILE=personal
PATH=/home/me/tools/bin:/home/me/.local/bin:/usr/local/bin:/usr/bin:/bin
```

This optional `EnvironmentFile` is shared by both services. Use literal absolute
paths: this is not a shell script, and `$HOME`, `~`, and `%h` are not expanded
inside its values. Keep XDG paths consistent between Mutt, your shell, and the
user manager; otherwise the annotation cache and durable state may differ.
You can set literal `XDG_CACHE_HOME` / `XDG_STATE_HOME` values in the environment
file, or configure explicit `cache` / `state` paths in taskmail's TOML.

Services use a private umask, disallow privilege escalation, and have a
five-minute timeout. They deliberately do not hide the home directory, D-Bus
socket, or configured mail/calendar mounts. Deployment wrappers that require
privilege escalation are incompatible with `NoNewPrivileges=yes`; use ordinary
user-accessible executables instead. Override service settings with
`systemctl --user edit UNIT`, rather than editing the shipped files.

## Desktop session environment

The user manager must have the desktop session's environment so that
`notify-send` can connect to the correct notification server. Most desktop
environments already arrange this. For a custom session, import only the
variables that it sets, from that session:

```sh
systemctl --user import-environment DBUS_SESSION_BUS_ADDRESS DISPLAY WAYLAND_DISPLAY
```

Omit variable names that are unset in your session. Do not import the entire
shell environment or copy another user's session-bus address. Test delivery
from the service, not just from an interactive shell. A successful
`notify-send` exit means the server accepted the request, not that it displayed
the notification (for example, do-not-disturb may suppress it).

## Synchronization hooks

At the end of the **existing notmuch `post-new` hook**, after sent-mail tagging,
you may use:

```sh
systemctl --user start taskmail-notify.service
```

This waits for the check and reports failures to the hook. With `--no-block`,
it only requests activation; inspect the journal for subsequent failures.
Choose either the existing direct `taskmailctl notify` call or the systemd
activation, not both.

**Systemd coalesces starts while a oneshot is running.** A second synchronization
can therefore finish after that check took its snapshot without causing a
second pass. Enable the fallback timer when using service activations if you
need eventual delivery without another synchronization. Alternatively retain
the direct CLI hook, whose invocations serialize before taking snapshots.

After successful calendar synchronization, start the refresh service:

```sh
systemctl --user start taskmail-refresh.service
```

For a calendar synchronizer already managed by a user service, an optional
drop-in is:

```ini
[Service]
ExecStartPost=/usr/bin/systemctl --user --no-block start taskmail-refresh.service
```

Replace the synchronizer's unit name when running `systemctl --user edit`.
`--no-block` avoids tying the synchronizer's completion to another service's
job. This refresh can also be coalesced; the notification timer refreshes the
cache again as a safety net.

Do not watch notmuch's live database or taskmail's cache/state files with a
`.path` unit: database changes can precede sent-mail tagging, and watching
taskmail's own writes can create activation loops.

## Troubleshoot and disable

```sh
systemctl --user status taskmail-notify.service taskmail-notify.timer
journalctl --user -u taskmail-notify.service -u taskmail-refresh.service
systemctl --user disable --now taskmail-notify.timer
```

Failures are visible in the journal and unit status. No aggressive
`Restart=always` loop is configured: the next hook or timer tick retries.
A timeout/crash can duplicate a notification already delivered but not committed
to SQLite; it does not acknowledge undelivered messages. Disabling the timer
does not remove references, notification history, or hook activations. Remove
or change the hook as well if you want no further checks.
