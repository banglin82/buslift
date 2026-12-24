//! Channel-Specific Data Word (CSDW) access helpers (§11.2.1.3a).
//!
//! Every Chapter 11 packet body begins with one or more channel-specific data
//! words whose meaning depends on the packet data type. This module provides a
//! generic, bounds-safe view over the leading 32-bit CSDW plus bitfield
//! extraction helpers shared by the per-data-type body parsers.

use crate::bytes::le_u32;
use crate::error::Result;

/// Length in bytes of a single channel-specific data word.
pub const CSDW_LEN: usize = 4;

/// A generic 32-bit channel-specific data word (§11.2.1.3a).
///
/// The interpretation of individual bits is data-type specific; this type only
/// provides little-endian access and bitfield extraction so each body parser
/// can name its own fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Csdw(pub u32);

impl Csdw {
    /// Parse the leading 32-bit CSDW from the start of a packet body.
    ///
    /// Returns [`crate::Irig106Error::Truncated`] if fewer than 4 bytes are
    /// available.
    pub fn parse(body: &[u8]) -> Result<Self> {
        Ok(Csdw(le_u32(body, 0, "channel-specific data word")?))
    }

    /// The raw 32-bit value.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Extract the single bit at position `bit` (0 = least significant).
    ///
    /// Positions `>= 32` always read as `false`.
    #[must_use]
    pub const fn bit(self, bit: u32) -> bool {
        if bit >= u32::BITS {
            return false;
        }
        (self.0 >> bit) & 1 != 0
    }

    /// Extract the `len`-bit field whose least-significant bit is at `lsb`.
    ///
    /// Returns `0` if the requested range falls outside the 32-bit word, so the
    /// helper never panics on out-of-range requests.
    #[must_use]
    pub const fn field(self, lsb: u32, len: u32) -> u32 {
        if len == 0 || lsb >= u32::BITS || len > u32::BITS - lsb {
            return 0;
        }
        let mask = if len == u32::BITS {
            u32::MAX
        } else {
            (1u32 << len) - 1
        };
        (self.0 >> lsb) & mask
    }
}
