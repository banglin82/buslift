# Architecture

`buslift` is a layered Rust workspace. Data flows in one direction, from a
hardware adapter to a downstream sink, and the standard model in the middle has
no knowledge of either end.

```
            hardware / file                       downstream
                  │                                    ▲
                  ▼                                    │
   ┌───────────────────────┐   words   ┌──────────────────────────┐
   │  milstd1553-io (HAL)   │ ───────▶ │  milstd1553-bm (monitor)  │
   │  BusCapture (passive)  │          │  reconstruct + validate   │
   │  mock / file-replay    │          └──────────────┬───────────┘
   └───────────────────────┘                          │ BmEvent
                  ▲                                    ▼
                  │ uses                ┌──────────────────────────┐
   ┌───────────────────────┐           │ milstd1553-offload        │
   │ milstd1553-codec       │◀──uses────│ NormalizedEvent + Sink    │
   │ milstd1553-validate    │           │ jsonl/arrow/parquet (+…)  │
   │ milstd1553-core        │           └──────────────────────────┘
   └───────────────────────┘
```

## Layers

1. **Domain (`milstd1553-core`)** — pure types with no I/O or async. Constrained
   fields are newtypes (`RemoteTerminalAddress`, `Subaddress`, `WordCount`, …)
   validated at construction, so illegal states are unrepresentable. `serde`
   support is behind a feature flag.

2. **Codec (`milstd1553-codec`)** — bit-level encode/decode and odd parity
   (§4.3.3.5). The codec is *interpretation-free* at the sync level: command and
   status words share a sync, so the command-vs-status decision is made by the
   bus monitor from protocol context, not the codec.

3. **Validation (`milstd1553-validate`)** — pure functions returning a
   `ValidationReport` of typed `Finding`s. Every `Rule` carries the standard
   paragraph it enforces (`Rule::paragraph`), giving each finding direct
   traceability. No free-form string errors.

4. **Bus monitor (`milstd1553-bm`)** — a state machine that consumes
   `TimestampedWord`s and emits a normalized `BmEvent` stream
   (`WordObserved`, `MessageObserved`, `ValidationError`, `BusIdle`,
   `GapViolation`, `ResponseTimeout`, `AdapterError`). It reconstructs messages
   per transfer format and applies timing rules (§4.3.3.7–§4.3.3.9). Vendor- and
   transport-neutral.

5. **HAL (`milstd1553-io`)** — the `BusCapture` trait is read-only by design
   (passive-first, §4.4.4). `MockAdapter` and `FileReplayAdapter` cover tests
   and golden vectors; `Ch10ReplayAdapter` (feature `ch10`) replays an IRIG-106
   Chapter 10 recording as a `TimestampedWord` stream. Real devices are
   represented by `PlaceholderAdapter` with clear `TODO` integration boundaries.
   Transmit is gated behind `unstable-hardware` + the `TransmitCapable` trait.

6. **Offload (`milstd1553-offload`)** — `NormalizedEvent` is the versioned wire
   record. `Sink` is the pluggable trait; `JsonlSink`/`MemorySink` are built in,
   with `Batcher`, `DeadLetterSink`, and `RetryPolicy` (exponential backoff) as
   composable wrappers. `FilterSink`/`RouterSink` break one capture out into
   isolated streams (by `StreamKey`: bus/RT/subaddress/message type).
   NATS/Kafka/gRPC/HTTP/S3 are feature-gated scaffolds that currently return
   `SinkError::NotImplemented`. `NormalizedEvent` carries optional
   `aircraft_id`/`flight_id`; `StreamKey` can route by `source`, `aircraft`,
   `flight` and the helpers `hive_partition_dir`/`sanitize_partition_value`
   build safe Hive-style (`col=value/`) output paths. With the opt-in `arrow` / `parquet` features,
   `ArrowIpcSink` (file or stream) and `ParquetSink` (Zstd) write the same
   events as fully typed columns (`normalized_event_schema`); both batch rows
   internally and finalize their footer on `finish()` or `Drop`. `Ch10Sink` writes the event stream out as an
   IRIG-106 Chapter 10 recording.

   `TeeSink` duplicates events to a second sink (e.g. a `Ch10Sink` archive).
   **Multi-aircraft ingest** — `irig106::MultiSourceReassembler` keys
   UDP reassembly by `(peer, Format 3 src_id)` so aircraft sharing channel IDs
   never mix, and `milstd1553_io::Ch10PacketDecoder` carries per-aircraft time
   correlation across individually delivered packets. `buslift-agent` runs one
   isolated task per `[[streams]]` entry and, for `ch10-udp`, one pipeline
   (decoder + bus monitor + sink) per source. Each pipeline rotates to a fresh
   flight (own sink, `.ch10` archive of the verbatim packets, decoder and bus
   monitor) on a new TMATS or a silent gap, so one aircraft's recordings never
   mix flights.

7. **Recording/transport framing (`irig106`)** — IRIG-106 Chapter 11 packet
   framing (header/secondary-header/trailer) with a bounds-safe, no-panic
   `PacketReader`/`PacketWriter`, and Chapter 10 layers on top: `Ch10File`
   (read a whole recording with absolute-time correlation) and `Ch10Writer`
   (assemble a spec-compliant recording), recording index packets, and UDP
   streaming reassembly. It is standard-framing only and depends on none of the
   1553 crates, so the dependency arrow points *into* it from `io`/`offload`.

## Applications

- **`buslift-cli`** — synchronous admin/debug tool. Every subcommand is passive.
- **`buslift-agent`** — async (tokio) daemon: open a passive adapter →
  reconstruct/validate → offload, with TOML config, structured logging,
  graceful shutdown, and a metrics snapshot.

## Error-handling strategy

- Library crates use `thiserror` and never panic on input.
- Application crates (`cli`, `agent`) use `anyhow` at the boundary only.
- `unsafe_code = "forbid"` workspace-wide.

## Design decisions

Architecture decisions are recorded as ADRs under [`adr/`](adr/).
