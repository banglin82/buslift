//! Networked sink scaffolds.
//!
//! These are intentionally non-functional placeholders that document the
//! integration boundary for each backend. Each is feature-gated and returns
//! [`SinkError::NotImplemented`] so a misconfiguration fails loudly rather
//! than silently dropping traffic. Implementations should add batching via
//! [`crate::Batcher`] and retries via [`crate::RetryPolicy`].

// These imports are only used when at least one sink-backend feature is on.
#[allow(unused_imports)]
use crate::record::NormalizedEvent;
#[allow(unused_imports)]
use crate::sink::{Sink, SinkError};

macro_rules! scaffold_sink {
    ($(#[$meta:meta])* $name:ident, $backend:literal) => {
        $(#[$meta])*
        #[derive(Debug, Default)]
        pub struct $name {
            /// Backend-specific connection/config string (e.g. URL, subject).
            pub target: String,
        }

        $(#[$meta])*
        impl $name {
            /// Create a scaffold sink for the given target.
            #[must_use]
            pub fn new(target: impl Into<String>) -> Self {
                Self { target: target.into() }
            }
        }

        $(#[$meta])*
        impl Sink for $name {
            fn send(&mut self, _event: &NormalizedEvent) -> Result<(), SinkError> {
                // TODO(offload): connect to the backend and publish the event,
                // honouring batching, backpressure, and retry policy.
                Err(SinkError::NotImplemented($backend))
            }
        }
    };
}

scaffold_sink!(
    /// NATS publish sink (feature `nats`).
    #[cfg(feature = "nats")]
    NatsSink,
    "nats"
);

scaffold_sink!(
    /// Kafka producer sink (feature `kafka`).
    #[cfg(feature = "kafka")]
    KafkaSink,
    "kafka"
);

scaffold_sink!(
    /// gRPC streaming sink (feature `grpc`).
    #[cfg(feature = "grpc")]
    GrpcSink,
    "grpc"
);

scaffold_sink!(
    /// HTTP POST sink (feature `http`).
    #[cfg(feature = "http")]
    HttpSink,
    "http"
);

scaffold_sink!(
    /// S3-compatible object-storage sink (feature `s3`).
    #[cfg(feature = "s3")]
    S3Sink,
    "s3"
);
