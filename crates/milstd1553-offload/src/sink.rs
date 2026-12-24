//! Sink trait and error type.

use thiserror::Error;

use crate::record::NormalizedEvent;

/// Errors produced by offload sinks.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum SinkError {
    /// A transient error; the operation may be retried (§ retry policy).
    #[error("transient sink error: {0}")]
    Transient(String),

    /// A permanent error; retrying will not help. The event should be routed
    /// to the dead-letter sink.
    #[error("permanent sink error: {0}")]
    Permanent(String),

    /// Serialization failure.
    #[error("serialization error: {0}")]
    Serialize(String),

    /// The sink backend is a scaffold and not yet implemented.
    #[error("sink backend not implemented: {0}")]
    NotImplemented(&'static str),
}

impl SinkError {
    /// Whether the error is transient (and therefore retryable).
    #[must_use]
    pub const fn is_transient(&self) -> bool {
        matches!(self, SinkError::Transient(_))
    }
}

/// A destination for normalized 1553 events.
///
/// Implementations should be cheap to call per-event; batching and retry
/// behaviour are provided by wrappers ([`crate::Batcher`],
/// [`crate::retry`]) so individual sinks stay simple.
pub trait Sink {
    /// Offload a single event.
    ///
    /// # Errors
    /// Returns a [`SinkError`] describing whether the failure is transient
    /// (retryable) or permanent (dead-letter).
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError>;

    /// Flush any buffered events. Default is a no-op.
    ///
    /// # Errors
    /// Returns a [`SinkError`] if the underlying flush fails.
    fn flush(&mut self) -> Result<(), SinkError> {
        Ok(())
    }
}

impl<S: Sink + ?Sized> Sink for Box<S> {
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        (**self).send(event)
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        (**self).flush()
    }
}
