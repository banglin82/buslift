# buslift fuzz targets

Coverage-guided fuzzing harnesses ([cargo-fuzz] / libFuzzer) for buslift's
untrusted-input parsers. They assert the **no-panic library contract**: no
input — however malformed — may panic, overflow, or hang the parsers.

This crate is intentionally **excluded from the stable workspace**
(`exclude = ["fuzz"]` in the root `Cargo.toml`) because libFuzzer requires a
nightly toolchain and the sanitizer runtime. It is not part of `cargo build` /
`cargo test`.

## Targets

| Target            | Under test                                              |
| ----------------- | ------------------------------------------------------- |
| `fuzz_decode_word`| Codec word decode + parity. On a successful command/status decode it also asserts the encode round-trip reproduces the original 16 bits. |
| `fuzz_ch10`       | IRIG 106 Chapter 10 1553 Format 1 binary importer (the highest-risk on-the-wire parser). |
| `fuzz_isot_csv`   | ISOT MIL-STD-1553 CSV importer.                         |
| `fuzz_bgu_csv`    | Mendeley/BGU "RT Spoofing" MIL-STD-1553 CSV importer.   |

## Running

```sh
# One-time: nightly toolchain + the tool.
rustup toolchain install nightly
cargo install cargo-fuzz

# Build all targets.
cargo +nightly fuzz build

# Fuzz a single target (Ctrl-C to stop).
cargo +nightly fuzz run fuzz_ch10

# Bounded run, e.g. for CI smoke testing.
cargo +nightly fuzz run fuzz_ch10 -- -runs=50000 -max_total_time=30
```

Any crash is written to `fuzz/artifacts/<target>/`; reproduce it with
`cargo +nightly fuzz run <target> <artifact-path>`. Corpora and artifacts are
git-ignored.

[cargo-fuzz]: https://github.com/rust-fuzz/cargo-fuzz
