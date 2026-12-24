# Example: capture-to-kafka (scaffold)

This example is a **scaffold**. The Kafka sink in `milstd1553-offload` is
feature-gated (`kafka`) and currently returns `SinkError::NotImplemented`.

Intended wiring once the sink body is implemented:

```rust,ignore
use milstd1553_offload::{KafkaSink, Sink};

// let mut sink = KafkaSink::new("localhost:9092", "mil1553.raw")?;
// sink.send(&normalized_event)?;
```

Until then, use `example-capture-to-file` or the `jsonl`/`stdout` sinks via
`buslift-agent`. See `docs/architecture.md` for the offload design.
