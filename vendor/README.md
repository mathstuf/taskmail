# Temporary vobject dependency

The `vobject/` directory is a temporary, MIT-licensed source snapshot for the
calendar-editing port. Keep the port isolated for review until vobject 0.10 is
released; do not treat this snapshot as a published upstream version.

Upstream: <https://github.com/untitaker/rust-vobject>

| Source | Exact revision |
| --- | --- |
| Common base | `cc161d8e38db6be3acb7ad5ad76f9b710a937a36` |
| [#42: full-line folding](https://github.com/untitaker/rust-vobject/pull/42) | `d103f3f07de29242afa7ad8588be33729549b5ef` |
| [#43: TEXT escaping](https://github.com/untitaker/rust-vobject/pull/43) | `f778cd4bf5ad697bad01f184ae0e06e5514ae981` |
| [#46: parameter values](https://github.com/untitaker/rust-vobject/pull/46) | `d84b17072e8f89b94cad584115126f7fd447b140` |

The snapshot starts at #46 with #43 merged. #42 overlaps the parameter writer:
its changes are applied by assembling each entire property line, including the
RFC 6868-encoded parameters, before folding that line. Continuation whitespace
counts toward the 75-octet limit. The folding fixture is updated accordingly.
Rustfmt may normalize upstream source formatting.

`vobject/Cargo.toml` retains upstream's `0.8.0` package version; it identifies
neither a released 0.8 build nor crates.io 0.9.0. The root path dependency and
these exact revisions identify the code being tested.

Upstream's source, tests, README, manifest, and MIT license are retained.
`tests/taskmail_folding.rs` and `tests/taskmail_text_escaping.rs` add the twelve
original taskmail regressions and controls used to verify #42 and #43.
The vendored lockfile supports reproducible independent upstream tests:

```sh
cargo test --locked --manifest-path vendor/vobject/Cargo.toml --all-targets
```

## Replace after release

1. Confirm the release contains all three fixes, including the combined
   parameter-encoding/full-line-folding behavior.
2. Replace the root path dependency with `vobject = "0.10"` and regenerate the
   root lockfile.
3. Move any still-needed supplemental regression tests into taskmail's tests
   before removing this snapshot and its CI test step.
4. Run taskmail's unit tests, strict Clippy, formatting, and real integration
   checks. A release announcement alone is not validation of the port.
