//! # milstd1553-offload
//!
//! Offloads normalized MIL-STD-1553C events to external systems through a
//! trait-based [`Sink`] abstraction. The crate provides:
//! - [`NormalizedEvent`], the versioned output record (raw words preserved
//!   even when decoding/validation fails, so malformed traffic is kept).
//! - Always-available [`JsonlSink`] (stdout/file) and [`MemorySink`] (tests).
//! - Composable wrappers: [`Batcher`] (batching + backpressure signal),
//!   [`DeadLetterSink`] (route permanent failures aside), and [`RetryPolicy`]
//!   (exponential backoff for transient failures).
//! - Stream break-out: [`FilterSink`] (isolate one stream by predicate) and
//!   [`RouterSink`] (fan out into separate streams per [`StreamKey`]).
//! - Columnar output (opt-in): the `arrow` feature adds a typed Arrow schema,
//!   record-batch builder, and Arrow IPC file/stream sink; the `parquet`
//!   feature adds a Zstd-compressed Parquet sink.
//! - Feature-gated scaffolds for NATS, Kafka, gRPC, HTTP, and S3 with clear
//!   integration TODOs.

#![forbid(unsafe_code)]

#[cfg(feature = "arrow")]
pub mod arrow;
pub mod batch;
pub mod ch10;
#[cfg(feature = "parquet")]
pub mod parquet;
pub mod record;
pub mod retry;
pub mod route;
pub mod scaffold;
pub mod sink;
pub mod sinks;

#[cfg(feature = "arrow")]
pub use arrow::{
    ArrowIpcFormat, ArrowIpcSink, NormalizedEventBatchBuilder, events_to_record_batch,
    normalized_event_schema,
};
pub use batch::{Batcher, DeadLetterSink, TeeSink};
pub use ch10::Ch10Sink;
#[cfg(feature = "parquet")]
pub use parquet::ParquetSink;
pub use record::{Decoded, FindingView, NormalizedEvent, SCHEMA_VERSION, ValidationView};
pub use retry::RetryPolicy;
pub use route::{
    FilterSink, RouterSink, StreamKey, StreamRouter, hive_partition_dir, sanitize_partition_value,
};
pub use sink::{Sink, SinkError};
pub use sinks::{JsonlSink, MemorySink};
