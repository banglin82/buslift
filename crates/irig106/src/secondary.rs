//! Optional packet secondary header (§11.2.1.2, Figures 11-4/5/6).
//!
//! When packet-flags bit 7 is set, a fixed 12-byte secondary header follows the
//! primary header: an 8-byte time field, a 2-byte reserved field, and a 2-byte
//! secondary-header checksum. The time field's interpretation is selected by
//! packet-flags bits 3-2 ([`SecondaryTimeFormat`]).

use crate::bytes::{le_u16, le_u32, le_u64};
use crate::error::{ChecksumKind, Irig106Error, Result};
use crate::packet::SecondaryTimeFormat;

/// Fixed length of the packet secondary header in bytes (§11.2.1.2).
pub const SECONDARY_HEADER_LEN: usize = 12;

/// Decoded secondary-header time, per the format selected in the packet flags.
///
/// The 8-byte time field is two little-endian 32-bit long words: the least
/// significant long word (LSLW) first, then the most significant long word
/// (MSLW) (Table 11-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecondaryTime {
    /// IRIG 106 Chapter 4 binary-weighted 48-bit time (Figure 11-4). The raw
    /// 64-bit field is preserved; the two least-significant bits are
    /// zero-filled per §11.2.1.1g.
    Chapter4 {
        /// Raw 64-bit time field (`MSLW << 32 | LSLW`).
        raw: u64,
    },
    /// IEEE 1588 time (Figure 11-5): seconds in the MSLW, nanoseconds in the
    /// LSLW.
    Ieee1588 {
        /// Seconds since the IEEE 1588 epoch.
        seconds: u32,
        /// Nanoseconds within the second.
        nanoseconds: u32,
    },
    /// 64-bit extended relative time counter with 1-ns resolution
    /// (Figure 11-6).
    Ertc {
        /// Free-running 1-GHz counter value (`MSLW << 32 | LSLW`).
        ticks: u64,
    },
    /// Reserved time format (`11`); the raw 64-bit field is preserved.
    Reserved {
        /// Raw 64-bit time field.
        raw: u64,
    },
}

/// Parsed packet secondary header (§11.2.1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecondaryHeader {
    /// Decoded time field (§11.2.1.2a).
    pub time: SecondaryTime,
    /// Reserved 2-byte field; shall be zero-filled (§11.2.1.2b).
    pub reserved: u16,
    /// Stored 16-bit secondary-header checksum (§11.2.1.2c).
    pub checksum: u16,
}

impl SecondaryHeader {
    /// Compute the secondary-header checksum: the 16-bit arithmetic sum
    /// (mod 2^16) of the secondary header's 16-bit little-endian words
    /// preceding the checksum word (§11.2.1.2c).
    ///
    /// `buf` must hold at least [`SECONDARY_HEADER_LEN`] bytes starting at the
    /// secondary header.
    pub fn compute_checksum(buf: &[u8]) -> Result<u16> {
        let words = buf
            .get(0..SECONDARY_HEADER_LEN)
            .ok_or(Irig106Error::Truncated {
                context: "packet secondary header",
                needed: SECONDARY_HEADER_LEN,
                available: buf.len(),
            })?;
        let mut sum: u16 = 0;
        for pair in words[..SECONDARY_HEADER_LEN - 2].as_chunks::<2>().0 {
            sum = sum.wrapping_add(u16::from_le_bytes([pair[0], pair[1]]));
        }
        Ok(sum)
    }

    /// Parse and validate a secondary header from the start of `buf`, decoding
    /// the time field according to `format` (from the packet flags).
    ///
    /// Validates the secondary-header checksum (§11.2.1.2c). Returns a
    /// structured [`Irig106Error`] on malformed input; never panics.
    pub fn parse(buf: &[u8], format: SecondaryTimeFormat) -> Result<Self> {
        Self::parse_with(buf, format, true)
    }

    /// Parse a secondary header, optionally verifying its checksum (§11.2.1.2c).
    pub fn parse_with(
        buf: &[u8],
        format: SecondaryTimeFormat,
        verify_checksum: bool,
    ) -> Result<Self> {
        let lslw = le_u32(buf, 0, "secondary header time LSLW")?;
        let mslw = le_u32(buf, 4, "secondary header time MSLW")?;
        let raw = le_u64(buf, 0, "secondary header time")?;
        let reserved = le_u16(buf, 8, "secondary header reserved")?;
        let checksum = le_u16(buf, 10, "secondary header checksum")?;

        let time = match format {
            SecondaryTimeFormat::Chapter4BinaryWeighted => SecondaryTime::Chapter4 { raw },
            SecondaryTimeFormat::Ieee1588 => SecondaryTime::Ieee1588 {
                seconds: mslw,
                nanoseconds: lslw,
            },
            SecondaryTimeFormat::Ertc => SecondaryTime::Ertc { ticks: raw },
            SecondaryTimeFormat::Reserved => SecondaryTime::Reserved { raw },
        };

        if verify_checksum {
            let computed = Self::compute_checksum(buf)?;
            if computed != checksum {
                return Err(Irig106Error::BadChecksum {
                    kind: ChecksumKind::SecondaryHeader,
                    computed: u64::from(computed),
                    stored: u64::from(checksum),
                });
            }
        }

        Ok(SecondaryHeader {
            time,
            reserved,
            checksum,
        })
    }
}
