# Example: capture-to-nats (scaffold)

This example is a **scaffold**. The NATS sink in `milstd1553-offload` is
feature-gated (`nats`) and currently returns `SinkError::NotImplemented`.

Intended wiring once the sink body is implemented:

```rust,ignore
use milstd1553_offload::{NatsSink, Sink};

// let mut sink = NatsSink::connect("nats://localhost:4222", "mil1553.raw")?;
// sink.send(&normalized_event)?;
```

Until then, use `example-capture-to-file` or the `jsonl`/`stdout` sinks via
`buslift-agent`. See `docs/architecture.md` for the offload design.
