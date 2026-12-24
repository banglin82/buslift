//! Adapter error type.

use thiserror::Error;

/// Errors produced by bus adapters during open/capture.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum AdapterError {
    /// The adapter is not open or has been closed.
    #[error("adapter is not open")]
    NotOpen,

    /// The adapter does not support the requested operation (e.g. transmit on
    /// a passive-only adapter — see docs/safety.md).
    #[error("operation not supported by this adapter: {0}")]
    Unsupported(&'static str),

    /// An underlying I/O error (file replay, device handle, etc.).
    #[error("adapter I/O error: {0}")]
    Io(String),

    /// The capture source has been exhausted (e.g. end of a replay file).
    #[error("capture source exhausted")]
    Exhausted,
}
