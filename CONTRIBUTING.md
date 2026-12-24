# Contributing to buslift

Thank you for your interest in `buslift`. This project implements MIL-STD-1553C
behaviour, so correctness and traceability to the standard matter as much as
working code.

## Ground rules

- **Standard is the source of truth.** Every standard-derived behaviour must
  cite the MIL-STD-1553C paragraph it implements, in code comments *and* tests.
  Update [`docs/standard-traceability.md`](docs/standard-traceability.md) when
  you add or change behaviour. Do not paste large portions of the standard into
  source; summarise in your own words.
- **Test-driven.** Write failing tests that encode the expected behaviour from
  the standard first, then implement the minimum code to pass them. Do not edit
  tests to make code pass.
- **Safety first.** The default build is passive/read-only. Any transmit or
  bus-controller code must stay behind the `unstable-hardware` feature. See
  [`docs/safety.md`](docs/safety.md).
- **No panics in library code.** Use `thiserror` for library errors and
  `anyhow` only at application boundaries (`cli`, `agent`). `unsafe` is
  forbidden in library crates.

## Local checks (must pass before opening a PR)

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p milstd1553-sim --features proptest
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo bench --workspace --no-run        # benches compile
```

Optional (recommended) supply-chain checks:

```sh
cargo deny check        # licenses, bans, advisories (config: deny.toml)
cargo audit             # RUSTSEC advisories
```

## Benchmarks

Criterion benchmarks live under each crate's `benches/` directory and guard the
hot paths against performance regressions:

```sh
cargo bench --workspace                 # run all benches
cargo bench -p milstd1553-codec         # one crate
cargo bench --workspace --no-run        # compile only (what CI checks)
```

## Fuzzing

Fuzz targets (cargo-fuzz / libFuzzer) live in the `fuzz/` crate, which is
excluded from the stable workspace and requires nightly. See
[`fuzz/README.md`](fuzz/README.md):

```sh
cargo +nightly fuzz build --target x86_64-unknown-linux-gnu   # build all targets
cargo +nightly fuzz run fuzz_ch11_roundtrip                   # fuzz one target
```

## Regenerating test data

The synthetic IRIG-106 Chapter 10 recording (`testdata/ch10/sample.ch10`) is
self-generated; regenerate it with:

```sh
cargo run -p milstd1553-sim --example gen_ch10_recording
```

## Commit messages

Use [Conventional Commits](https://www.conventionalcommits.org/): `feat:`,
`fix:`, `docs:`, `test:`, `refactor:`, `chore:`, with an optional scope, e.g.
`feat(validate): add intermessage gap rule`. We follow
[Semantic Versioning](https://semver.org/).

## Pull requests

- Keep PRs small and reviewable; one logical change per PR.
- Explain *why* a module/behaviour exists, with paragraph references.
- Ensure CI is green. Update `CHANGELOG.md` under "Unreleased".

## MSRV

The minimum supported Rust version is **1.88** (required by the current
`proptest` release; the Rust 2024 edition alone needs 1.85). Do not use features
that raise it without discussion.
