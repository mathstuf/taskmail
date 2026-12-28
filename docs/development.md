# Development

Use `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`,
and `cargo fmt --all -- --check`.

The Clippy groups follow the webhook-router policy, including pedantic,
restriction, nursery, and Cargo checks. Only allowances that produce findings in
this project are retained. Application-specific exceptions cover console
protocols, non-SDK module APIs, qualified I/O paths, and transformation bindings;
test-module lint expectations cover only fixture operations that need them,
one lint per attribute. Unsafe POSIX regex calls retain explicit safety
justifications.

## Calendar editing

Use the generic `vobject` component tree for edits so repeated properties and
unknown components survive serialization. The crate's writer owns CRLF and
folding; taskmail does not preserve original physical formatting. Round-trip
tests cover escaped literal backslashes, UTF-8 folding with the property name
included in the line-length limit, duplicate properties, alarms, and sibling
VTODOs, quoted parameter lists, and untouched URI values. Decode TEXT only when
reading fields with TEXT semantics; leave unrelated raw property values alone.
The [temporary dependency notes](../vendor/README.md) record the exact upstream
PR revisions and the migration path to vobject 0.10.

If the requested links already match the current task, return before serializing
or creating a temporary file. A no-op must preserve bytes, inode, and modification
time; property reordering and formatting changes are acceptable only on updates.

Atomic replacement prevents partial files, but not concurrent lost updates.
Editors must hold the standalone and configured synchronization locks. The
optimistic content check is only best-effort detection of uncoordinated writes.

## Interactive performance

The guidepost is no noticeable day-to-day lag compared with ordinary Mutt.
Some integrations cannot batch their lookups and instead execute a process for
each displayed row. Repeated process execution and lookup must therefore stay
cheap, including missing/corrupt/locked-cache cases. A daemon is not required
provided this remains the baseline; add one or redesign the interface when it
does not.

Mutt-facing lookups must not scan calendars, invoke notmuch, or rebuild state.
Display filters buffer headers, not bodies. Annotation failures should preserve
the original view; configuration errors must still be visible for diagnosis.

Header sections are limited to 64 KiB as a defensive resource bound, not an RFC
limit. This leaves room for routing, DKIM/ARC, and reply-ancestry headers without
buffering arbitrarily large input. Legitimate exceptional headers can exceed
it: indexing reports and skips them, piped link commands report an error, and
the display filter passes the complete message through unchanged before
reporting the error.

```sh
cargo build --release --locked
python3 scripts/benchmark.py --binary target/release/taskmailctl
python3 scripts/check-mutt.py --binary target/release/taskmailctl
```

Benchmarks report baseline and annotated measurements, rather than imposing a
machine-specific CI timing threshold. Pass `--budget-ms` for an explicit local
acceptance experiment. Keep measurement results in local notes, not source docs.

## Integration checks

- `scripts/check-notmuch.py` uses a disposable real index and a replacement
  viewer/notification sender to capture arguments and deliveries without
  opening the user's terminal or desktop.
- `scripts/check-todoman.py` checks repeated property preservation, normal
  frontend edits, new-task output, and REPL handoff using isolated configuration.
- `scripts/check-mutt.py` drives real Mutt, including display filters, bindings,
  invalid picker input, literal message-ID handling, and read-only navigation.
- `scripts/check-systemd.py` checks packaged deployment files offline with
  dependency stubs. It never contacts a running user manager or installs units.
- `scripts/check-vdirsyncer.py` uses real vdirsyncer collection transactions in
  separate processes to check mutual exclusion without changing status records.
- `cargo test --locked --manifest-path vendor/vobject/Cargo.toml --all-targets`
  also runs the temporary dependency's upstream and supplemental regression tests.

## Outstanding deployment checks

- OS-cold-filesystem behavior without dropping system caches.
- CalDAV-provider round trips for repeated unknown properties.
- Actual desktop notification rendering and desktop-session unit lifecycle.
