# Development

Run `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`,
`cargo fmt --all -- --check`, and
`zizmor --offline --pedantic --no-ignores --strict-collection .github/workflows`.
CI enforces these checks. No CI step needs repository write permissions.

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

## Documentation and verification gaps

- Real interactive Mutt baseline and end-to-end 10k-Maildir measurements.
- CalDAV server round-trip preservation of repeated unknown properties. An
  isolated Todoman 4.7.0 edit preserves them; the actual server is unavailable.
- Installation and configuration examples for features as they arrive.
- Terminal handoff from Todoman's `click-repl` shell escape.

The isolated Todoman edit check passes an explicit priority because Todoman
4.7.0 with the currently resolved Click dependency attempts to parse the omitted
priority's empty default as an integer. This is separate from property storage.
