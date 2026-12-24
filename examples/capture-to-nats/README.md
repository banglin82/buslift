# Example: capture-to-nats

`buslift-agent` publishes live to NATS while archiving the same events to a
Chapter 10 recording:

```toml
[offload]
sink = "nats"
nats_url = "nats://127.0.0.1:4222"
subject = "mil1553.raw"
encoding = "protobuf"            # or "cbor" / "json" (default)
split_by = "rt"                  # optional: mil1553.raw.<rt>
ch10_archive_path = "archive.ch10"
batch_size = 100
flush_interval_ms = 500
```

Protobuf consumers in other languages generate bindings from
[`docs/schema/normalized-event.proto`](../../docs/schema/normalized-event.proto).

From Rust (feature `nats` of `milstd1553-offload`), inside a Tokio runtime:

```rust,ignore
use milstd1553_offload::{NatsConfig, NatsSink, PayloadEncoding, Sink};

let config = NatsConfig::new("nats://127.0.0.1:4222", "mil1553.raw")
    .with_encoding(PayloadEncoding::Protobuf);
let mut sink = NatsSink::connect(config).await?;
sink.send(&normalized_event)?; // never blocks; transient error if the queue is full
sink.close().await?;           // drain and flush
```

Delivery is core NATS (at most once, no JetStream acknowledgements), and the
connection is plaintext unless the server requires TLS.
