//! Error type for ARINC 429 decoding.
//!
//! Following the workspace "no panics in library code" contract, every
//! fallible path returns a structured [`Arinc429Error`] rather than panicking,
//! indexing out of bounds, or overflowing. The variants map onto the failure
//! modes encountered when parsing labels and interpreting word fields per
//! ARINC Specification 429.

use thiserror::Error;

/// Errors produced while parsing or interpreting ARINC 429 words.
///
/// The type is `#[non_exhaustive]` so the follow-on interpreter modules
/// ([`crate::bnr`], [`crate::bcd`], [`crate::discrete`],
/// [`crate::engineering`]) can rely on it while new variants are added.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum Arinc429Error {
    /// The input ended before a structurally required field could be read.
    #[error("truncated input: `{context}` needs {needed} byte(s) but only {available} available")]
    Truncated {
        /// Human-readable name of the field/region that could not be read.
        context: &'static str,
        /// Number of bytes the field/region requires.
        needed: usize,
        /// Number of bytes actually available from the current offset.
        available: usize,
    },

    /// A textual label could not be parsed as a 3-digit octal value
    /// (§2.6.1.4).
    #[error("invalid octal label {input:?}: {reason}")]
    InvalidLabel {
        /// The offending input string.
        input: String,
        /// Why the value is rejected.
        reason: &'static str,
    },

    /// A field held a structurally invalid value for the requested
    /// interpretation.
    #[error("malformed field `{field}` (value {value:#x}): {reason}")]
    BadField {
        /// Name of the offending field.
        field: &'static str,
        /// The offending value, widened to 32 bits.
        value: u32,
        /// Why the value is rejected.
        reason: &'static str,
    },

    /// A recognized-but-not-yet-implemented feature was encountered.
    ///
    /// Used as the seam for the interpreter modules: value decoders return
    /// this for formats this foundation crate does not itself decode.
    #[error("unsupported {feature} (value {value:#x})")]
    Unsupported {
        /// Name of the feature/format.
        feature: &'static str,
        /// The associated value.
        value: u32,
    },
}

/// Convenience result alias for the crate.
pub type Result<T> = core::result::Result<T, Arinc429Error>;
