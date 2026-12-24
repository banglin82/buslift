//! Error types for domain construction and field validation.
//!
//! All constrained fields defined by MIL-STD-1553C are validated at
//! construction time (ADR-0002). Construction failures return a
//! [`CoreError`] rather than panicking, in keeping with the "no panics in
//! library code" policy.

use thiserror::Error;

/// Errors produced while constructing or validating domain types.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum CoreError {
    /// A field value exceeded the bit-width allowed by the standard.
    ///
    /// MIL-STD-1553C §4.3.3.4 fixes the word at 16 information bits, and
    /// §4.3.3.5.1 partitions the command word into 5-/1-/5-/5-bit fields.
    #[error("field `{field}` value {value} exceeds {bits}-bit range (max {max})")]
    FieldOutOfRange {
        /// Human-readable field name.
        field: &'static str,
        /// The offending value.
        value: u16,
        /// Bit-width permitted by the standard.
        bits: u8,
        /// Maximum legal value for the field.
        max: u16,
    },

    /// A word count outside the legal 1..=32 range was requested.
    ///
    /// MIL-STD-1553C §4.3.3.5.1.5: a maximum of 32 data words may be
    /// transferred; all-ones encodes 31 and all-zeros encodes 32.
    #[error("data word count {0} is out of range 1..=32 (§4.3.3.5.1.5)")]
    WordCountOutOfRange(u16),

    /// A mode-code value outside the 5-bit range was requested.
    ///
    /// MIL-STD-1553C §4.3.3.5.1.7 / TABLE I.
    #[error("mode code {0} is out of 5-bit range 0..=31 (§4.3.3.5.1.7)")]
    ModeCodeOutOfRange(u16),
}

/// Convenience result alias for the core crate.
pub type Result<T> = core::result::Result<T, CoreError>;
