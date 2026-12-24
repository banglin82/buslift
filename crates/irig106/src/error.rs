//! Error type for IRIG 106 Chapter 11 parsing.
//!
//! Following the workspace "no panics in library code" contract, every parse
//! path returns a structured [`Irig106Error`] rather than panicking, indexing
//! out of bounds, or overflowing. The variants map directly onto the failure
//! modes called out by IRIG 106-23 Chapter 11 §11.2.1.

use thiserror::Error;

/// Which checksum failed verification.
///
/// Chapter 11 defines three independent arithmetic checksums: the header
/// checksum (§11.2.1.1j), the optional secondary-header checksum
/// (§11.2.1.2c), and the optional data checksum in the packet trailer
/// (§11.2.1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChecksumKind {
    /// 16-bit packet header checksum (§11.2.1.1j).
    Header,
    /// 16-bit packet secondary header checksum (§11.2.1.2c).
    SecondaryHeader,
    /// 8/16/32-bit packet trailer data checksum (§11.2.1.4).
    Data,
}

impl core::fmt::Display for ChecksumKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let name = match self {
            ChecksumKind::Header => "header checksum",
            ChecksumKind::SecondaryHeader => "secondary-header checksum",
            ChecksumKind::Data => "data checksum",
        };
        f.write_str(name)
    }
}

/// Errors produced while parsing or validating Chapter 11 packets.
///
/// The type is `#[non_exhaustive]` so sibling crates (the body parsers and the
/// Chapter 10 file/stream layer) can rely on it while new variants are added.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum Irig106Error {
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

    /// The packet sync pattern was not `0xEB25` (§11.2.1.1a).
    #[error("bad packet sync pattern {found:#06x}, expected 0xEB25 (§11.2.1.1a)")]
    BadSync {
        /// The 16-bit value found where the sync pattern was expected.
        found: u16,
    },

    /// A computed checksum did not match the value stored in the packet.
    #[error("{kind} mismatch: computed {computed:#x} but packet stored {stored:#x}")]
    BadChecksum {
        /// Which checksum failed.
        kind: ChecksumKind,
        /// The value computed over the covered bytes.
        computed: u64,
        /// The value stored in the packet.
        stored: u64,
    },

    /// A header/body field held a structurally invalid value.
    #[error("malformed field `{field}` (value {value:#x}): {reason}")]
    BadField {
        /// Name of the offending field.
        field: &'static str,
        /// The offending value, widened to 64 bits.
        value: u64,
        /// Why the value is rejected.
        reason: &'static str,
    },

    /// A recognized-but-not-yet-implemented feature was encountered.
    ///
    /// Used as the seam for sibling crates: data-type body parsers and the
    /// Chapter 10 layer return this for formats this foundation crate does not
    /// itself decode.
    #[error("unsupported {feature} (value {value:#x})")]
    Unsupported {
        /// Name of the feature/format.
        feature: &'static str,
        /// The associated value (e.g. a data-type byte).
        value: u64,
    },
}

/// Convenience result alias for the crate.
pub type Result<T> = core::result::Result<T, Irig106Error>;
