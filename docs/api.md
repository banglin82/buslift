# API Overview

Generate the full reference with:

```sh
cargo doc --workspace --no-deps --open
```

This page summarises the primary public entry points per crate.

## milstd1553-core

Domain types, all range-checked at construction:

- `RawWord`, `TimestampedWord`, `Timestamp`, `BusId`, `SyncType`
- `CommandWord`, `StatusWord`, `DataWord`
- `RemoteTerminalAddress`, `Subaddress`, `WordCount`, `TransmitReceive`
- `ModeCode`, `Message`, `MessageType`, `TimestampedMessage`
- Error type: `CoreError`

Enable `serde` for (de)serialization.

## milstd1553-codec

- `decode_command`, `decode_status`, `decode_data`
- `encode_command`, `encode_status`, `encode_data`
- `raw_from_command`, `raw_from_status`, `raw_from_data`
- `decode_command_word`, `decode_status_word` (sync-checked)
- `odd_parity_bit`, `check_odd_parity`, `raw_parity_ok`
- Error type: `CodecError`

## milstd1553-validate

- `validate_raw_word`, `validate_command_status_sync`
- `validate_command_word`, `validate_status_word`
- `validate_message`
- `validate_response_time`, `validate_intermessage_gap`
- Types: `ValidationReport`, `Finding`, `Rule` (with `Rule::paragraph`,
  `Rule::summary`, `Rule::ALL`), `Severity`

## milstd1553-bm

- `BusMonitor::new()` / `BusMonitor::push(TimestampedWord) -> Vec<BmEvent>`
- `BmEvent` (normalized event stream), `ErrorContext`

## milstd1553-io

- Traits: `BusAdapter`, `BusCapture`, `TimestampSource`, `AdapterCapabilities`
- Adapters: `MockAdapter`, `FileReplayAdapter` (feature `replay`),
  `PlaceholderAdapter`
- Transmit (feature `unstable-hardware`): `TransmitCapable`
- Error type: `AdapterError`

## milstd1553-offload

- `NormalizedEvent` (schema 1.0) with `from_message(...)` and `to_json_line()`
- `Sink` trait; `SinkError`
- Built-in sinks: `JsonlSink`, `MemorySink`
- Wrappers: `Batcher`, `DeadLetterSink`, `RetryPolicy`, `TeeSink`
- Encodings: `PayloadEncoding` (JSON, CBOR, Protobuf; schema in
  `docs/schema/normalized-event.proto`)
- NATS (feature `nats`): `NatsSink`, `NatsConfig`, `NatsHandle`
- Stream break-out: `FilterSink`, `RouterSink` (+ `RouterSink::by`), `StreamKey`
- Views: `ValidationView`, `FindingView`
- Feature-gated scaffolds: `KafkaSink`, `GrpcSink`, `HttpSink`, `S3Sink`
  (return `SinkError::NotImplemented`)

## milstd1553-sim

- `fixtures::{bc_to_rt, rt_to_bc, mode_without_data, with_corrupt_parity}`
- `generators::*` (feature `proptest`): strategies + property helpers
