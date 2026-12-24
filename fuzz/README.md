# buslift fuzz targets

Coverage-guided fuzzing harnesses ([cargo-fuzz] / libFuzzer) for buslift's
untrusted-input parsers. They assert the **no-panic library contract**: no
input — however malformed — may panic, overflow, or hang the parsers.

This crate is intentionally **excluded from the stable workspace**
(`exclude = ["fuzz"]` in the root `Cargo.toml`) because libFuzzer requires a
nightly toolchain and the sanitizer runtime. It is not part of `cargo build` /
`cargo test`.

## Targets

| Target                  | Under test |
| ----------------------- | ---------- |
| `fuzz_decode_word`      | Codec word decode + parity. On a successful command/status decode it also asserts the encode round-trip reproduces the original 16 bits. |
| `fuzz_ch10`             | IRIG 106 Chapter 10 1553 Format 1 binary importer (the highest-risk on-the-wire parser). |
| `fuzz_isot_csv`         | ISOT MIL-STD-1553 CSV importer. |
| `fuzz_bgu_csv`          | Mendeley/BGU "RT Spoofing" MIL-STD-1553 CSV importer. |
| `fuzz_ch11_packet`      | IRIG 106 Chapter 11 packet reader over arbitrary bytes. |
| `fuzz_ch11_roundtrip`   | Chapter 11 packet writer to reader round trip: header fields, secondary header and body must survive. |
| `fuzz_1553_body`        | Chapter 11 body parsers (1553, time, TMATS) and `parse_body` dispatch for every data type. |
| `fuzz_arinc429_word`    | ARINC 429 word accessors and parity helpers. |
| `fuzz_arinc429_decode`  | ARINC 429 BNR/BCD/discrete decoding, with fixed and input-derived `ParameterDef`s; decoded values must be finite. |
| `fuzz_arinc429_body`    | Chapter 11 ARINC 429 (`0x38`) body parser. |
| `fuzz_ch10_stream`      | Chapter 10 UDP transfer headers (Formats 1-3, encode/parse round trip) and datagram reassembly. |
| `fuzz_bm_validate`      | Bus-monitor message reconstruction and MIL-STD-1553 word/message validation over arbitrary timestamped words. |
| `fuzz_ch10_file_replay` | Whole `.ch10` recording reading (scan, 1553 messages, index bodies) and the Chapter 10 replay adapter. |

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
