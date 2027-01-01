//! Runtime counters surfaced by the health check / metrics scaffold.

use std::sync::atomic::{AtomicU64, Ordering};

/// Runtime counters surfaced by the health check / metrics scaffold.
#[derive(Debug, Default)]
pub struct Metrics {
    /// Words observed on the bus.
    pub words: AtomicU64,
    /// Complete messages reconstructed.
    pub messages: AtomicU64,
    /// Validation errors emitted.
    pub validation_errors: AtomicU64,
    /// Events offloaded to the sink.
    pub offloaded: AtomicU64,
}

impl Metrics {
    /// A snapshot of the counters as a JSON value (used by the health check).
    #[must_use]
    pub fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "words": self.words.load(Ordering::Relaxed),
            "messages": self.messages.load(Ordering::Relaxed),
            "validation_errors": self.validation_errors.load(Ordering::Relaxed),
            "offloaded": self.offloaded.load(Ordering::Relaxed),
        })
    }
}
