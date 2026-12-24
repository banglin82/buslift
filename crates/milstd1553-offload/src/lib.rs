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
//! - [`TeeSink`] (two sinks at once, e.g. live publish plus local archive).
//! - [`PayloadEncoding`] (JSON, CBOR or Protocol Buffers payloads) and, with
//!   the `nats` feature, `NatsSink` for live publishing.
//! - Feature-gated scaffolds for Kafka, gRPC, HTTP, and S3 with clear
//!   integration TODOs.

#![forbid(unsafe_code)]

pub mod batch;
pub mod ch10;
pub mod encode;
#[cfg(feature = "nats")]
pub mod nats;
#[cfg(feature = "protobuf")]
mod proto;
pub mod record;
pub mod retry;
pub mod route;
pub mod scaffold;
pub mod sink;
pub mod sinks;
pub mod tee;
#[cfg(test)]
mod testutil;

pub use batch::{Batcher, DeadLetterSink};
pub use ch10::Ch10Sink;
pub use encode::PayloadEncoding;
#[cfg(feature = "nats")]
pub use nats::{NatsConfig, NatsHandle, NatsSink};
pub use record::{Decoded, FindingView, NormalizedEvent, SCHEMA_VERSION, ValidationView};
pub use retry::RetryPolicy;
pub use route::{FilterSink, RouterSink, StreamKey, StreamRouter};
pub use sink::{Sink, SinkError};
pub use sinks::{JsonlSink, MemorySink};
pub use tee::TeeSink;
