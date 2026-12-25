# buslift

Enterprise Rust workspace for **MIL-STD-1553C** data-bus capture, decoding,
validation, and offload to external processing systems.

`buslift` retrieves MIL-STD-1553 bus traffic from hardware adapters, decodes and
validates it against MIL-STD-1553C, normalizes it into versioned structured
records, and offloads those records to downstream systems (file/JSONL,
Chapter 10 and NATS today; Kafka/gRPC/HTTP/S3 scaffolded).

> **Safety first.** The default build is **passive, read-only** bus monitoring.
> Any transmit / bus-controller capability is feature-gated
> (`unstable-hardware`) and lab-only. Read [`docs/safety.md`](docs/safety.md)
> before connecting to any real bus.

## Why a workspace

The standard model is decoupled from hardware and offload concerns so it can be
reused by other projects. Each crate has a single responsibility:

| Crate | Responsibility |
|-------|----------------|
| [`milstd1553-core`](crates/milstd1553-core) | Pure domain types (newtypes, range-checked fields). No hardware, no async. |
| [`milstd1553-codec`](crates/milstd1553-codec) | Encode/decode words and parity (§4.3.3.5). |
| [`milstd1553-validate`](crates/milstd1553-validate) | Validate words/messages; typed [`Finding`]s with paragraph traceability. |
| [`milstd1553-bm`](crates/milstd1553-bm) | Passive bus-monitor: reconstruct messages, emit a normalized event stream (§4.4.4). |
| [`milstd1553-io`](crates/milstd1553-io) | Vendor-neutral HAL: passive `BusCapture`, mock + file-replay adapters. |
| [`milstd1553-offload`](crates/milstd1553-offload) | Versioned `NormalizedEvent`, pluggable `Sink` trait, batching/retry/dead-letter. |
| [`milstd1553-sim`](crates/milstd1553-sim) | Deterministic fixtures + proptest generators. |
| [`buslift-cli`](crates/buslift-cli) | `buslift` admin/debug CLI (decode/validate/replay/report). |
| [`buslift-agent`](crates/buslift-agent) | Long-running passive capture daemon (tokio). |

See [`docs/architecture.md`](docs/architecture.md) for the data flow and
[`docs/standard-traceability.md`](docs/standard-traceability.md) for the
requirements matrix.

## Quick start

```sh
# Build and test the whole workspace
cargo build --workspace
cargo test --workspace

# Decode a command word
cargo run -p buslift-cli -- decode-word 0x1842 --as command

# Print the standard compliance matrix
cargo run -p buslift-cli -- compliance-report

# Generate a deterministic capture and replay it through the bus monitor
cargo run -p buslift-cli -- generate-fixtures --kind bc-to-rt --rt 3 --sa 1 \
  --data "0xAAAA 0xBBBB" > capture.jsonl
cargo run -p buslift-cli -- replay-file capture.jsonl

# Run the passive agent against that replay file: the shipped example config
# already points its replay adapter at capture.jsonl.
cp crates/buslift-agent/buslift-agent.example.toml agent.toml
cargo run -p buslift-agent -- agent.toml
# (or run with built-in defaults / mock adapter, no config file:
#  cargo run -p buslift-agent)
```

## CLI commands

`decode-word`, `validate-word`, `decode-message`, `validate-message`,
`replay-file`, `capture`, `offload-test`, `print-capabilities`,
`generate-fixtures`, `compliance-report`. Each supports `--json`.

## Normalized output

Events follow a versioned schema
([`docs/schema/normalized-event.schema.json`](docs/schema/normalized-event.schema.json)).
Raw words are **always preserved**, even when decoding or validation fails — no
malformed traffic is discarded.

## Development

- Rust edition 2024, MSRV **1.88**. CI runs on a pinned stable toolchain (1.100.1).
- `cargo fmt`, `cargo clippy --workspace --all-targets`, `cargo test --workspace`
  must pass. Lints are `warn`/`forbid` (no `unsafe` in library crates).
- Property tests: `cargo test -p milstd1553-sim --features proptest`.
- Benchmarks: `cargo bench --workspace` (see [`CONTRIBUTING.md`](CONTRIBUTING.md)).
- Fuzzing: cargo-fuzz targets live in `fuzz/` (nightly; see
  [`fuzz/README.md`](fuzz/README.md)).
- Conventional Commits + SemVer; see [`CONTRIBUTING.md`](CONTRIBUTING.md).

### Roadmap (not in the initial foundation)

- Full Kafka/gRPC/HTTP/S3 sink bodies (currently scaffolded).
- RT-to-RT validation, broadcast edge cases, dynamic bus control.
- Prometheus `/metrics` endpoint and OpenTelemetry export in the agent.

## License

Apache-2.0. See [`LICENSE`](LICENSE).
