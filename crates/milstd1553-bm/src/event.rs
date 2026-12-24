//! Normalized bus-monitor event stream.

use milstd1553_core::{BusId, TimestampedMessage, TimestampedWord};
use milstd1553_validate::ValidationReport;

/// Context for a validation error that is not tied to a complete message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum ErrorContext {
    /// A single word failed word-level validation (§4.4.1.1).
    Word,
    /// A message could not be fully reconstructed (truncated/interrupted).
    IncompleteMessage,
}

/// Events produced by the [`crate::BusMonitor`] as it processes captured
/// words. This is the normalized stream offload sinks consume.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(tag = "event_type", rename_all = "snake_case")
)]
#[non_exhaustive]
pub enum BmEvent {
    /// A raw word was observed on the bus.
    WordObserved {
        /// The captured word.
        word: TimestampedWord,
    },
    /// A complete message was reconstructed and validated (§4.3.3.6).
    MessageObserved {
        /// The reconstructed, timestamped message.
        message: TimestampedMessage,
        /// Validation outcome for the message.
        validation: ValidationReport,
    },
    /// A validation error not bound to a complete message.
    ValidationError {
        /// Where the error occurred.
        context: ErrorContext,
        /// The findings.
        validation: ValidationReport,
    },
    /// The bus has been idle (no traffic) for `idle_ns` nanoseconds.
    BusIdle {
        /// Bus channel.
        bus: BusId,
        /// Idle duration in nanoseconds.
        idle_ns: u64,
    },
    /// An intermessage gap shorter than the 4.0 µs minimum (§4.3.3.7).
    GapViolation {
        /// Bus channel.
        bus: BusId,
        /// Observed gap in nanoseconds.
        gap_ns: u64,
    },
    /// An RT response that arrived but fell outside the 4.0–12.0 µs response
    /// window — too early or too late but before the no-response time-out
    /// (§4.3.3.8). Distinct from [`BmEvent::ResponseTimeout`], which is a
    /// missing/overdue response.
    ResponseTimeViolation {
        /// Bus channel.
        bus: BusId,
        /// Elapsed time in nanoseconds.
        elapsed_ns: u64,
    },
    /// No RT response within the 14.0 µs no-response time-out (§4.3.3.9).
    ResponseTimeout {
        /// Bus channel.
        bus: BusId,
        /// Elapsed time in nanoseconds.
        elapsed_ns: u64,
    },
    /// The capture adapter reported an error.
    AdapterError {
        /// Human-readable description.
        message: String,
    },
}
