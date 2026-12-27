# Development

Run `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`,
`cargo fmt --all -- --check`, and
`zizmor --offline --pedantic --no-ignores --strict-collection .github/workflows`.
CI enforces these checks. No CI step needs repository write permissions.

`python3 scripts/check-systemd.py` checks deployment unit contracts and invokes
`systemd-analyze verify` offline against an isolated user-unit search path. It
does not contact the running user manager, install units, or send notifications.
CI runs it too. Live user-manager activation and desktop-session lifecycle
behavior remain deployment checks.

## Interactive performance contract

Target at most **200 ms additional latency per interaction** relative to plain
Mutt, on a 10,000-message Maildir. Measure opening a mailbox, scrolling, filtering,
and displaying messages, including cold and warm cache cases.

Mutt-facing lookups must not scan calendars, invoke notmuch, or rebuild caches.
Annotation failures must leave the message usable. Benchmark the subprocess
cost across a whole screen as well as the lookup itself. A daemon is an option,
not an assumption that IPC makes per-row process startup free.

The first release-build measurement (2026-12-26) used 10,000 cached message
associations and 50 new formatter processes per screen: first screen 71 ms,
warm median 60 ms, warm p95 83 ms. This supports starting with direct indexed
SQLite reads, not a daemon. These are subprocess-only numbers on the development
machine, not a cold-filesystem or end-to-end Mutt result.

An end-to-end warm-filesystem run on the same machine measured added p95
latency of 23 ms opening, 155 ms page scrolling, 168 ms limiting, and 9 ms
displaying a message. Missing/corrupt/locked cache cases stayed below 166 ms.
These are machine-specific acceptance measurements, not a performance promise
for arbitrary storage or terminal sizes. CI repeats the budget check.

## Documentation and verification gaps

- OS-cold-filesystem Mutt measurements (do not drop system caches to obtain
  them). Existing PTY tests use generated files on a warm filesystem.
- CalDAV server round-trip preservation of repeated unknown properties. An
  isolated Todoman 4.7.0 edit preserves them; the actual server is unavailable.
- Full desktop notification rendering under the user's notification server
  (automated tests replace `notify-send`, and cannot observe desktop policy).

Todoman 4.7.0's porcelain priority parser rejects the omitted priority's empty
default. This is not a Click-version issue. New tasks are therefore created
through normal `todo new`, preserving configured defaults, and identified by
the new VTODO UID in the configured directories. Multiple concurrent creations
are rejected as ambiguous rather than guessing.

`scripts/check-mutt.py` drives real Mutt on a generated 10k-message Maildir in a
54x120 pseudo-terminal. It compares plain/annotated opening, page scrolling,
limiting, and display; checks missing/corrupt/locked caches; tests a hostile
Message-ID against shell evaluation; and uses the actual link/unlink macros and
their `/dev/tty` prompts. The budget is checked against added latency, not total
Mutt time. A screen lock test originally exceeded 500 ms with a 5 ms SQLite busy
timeout; read-side lock waits are now disabled entirely.

Navigation is checked through real Mutt with a notification reference and
message-ID focusing. The Todoman check exercises a REPL shell escape through the
helper with a replacement Mutt executable; together these cover terminal
handoff without opening the user's mailbox.
