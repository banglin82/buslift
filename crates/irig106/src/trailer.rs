//! Packet trailer: optional filler plus an optional data checksum
//! (§11.2.1.4, Figures 11-2/11-3).
//!
//! The data checksum is the arithmetic sum of every byte (8-bit), 16-bit word
//! (16-bit), or 32-bit long word (32-bit) of the packet body *and* any added
//! filler — i.e. everything after the header(s) and before the checksum itself
//! (§11.2.1.4). The checksum width is selected by packet-flags bits 1-0.
//!
//! Both a `verify` path (for the reader) and a `compute` helper (so a writer
//! can reuse the exact arithmetic) are provided.

use crate::error::{ChecksumKind, Irig106Error, Result};
use crate::packet::ChecksumType;

/// A computed or stored data checksum, tagged by width (§11.2.1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataChecksum {
    /// No data checksum present.
    None,
    /// 8-bit arithmetic sum of the bytes (Figure 11-3).
    Eight(u8),
    /// 16-bit arithmetic sum of the 16-bit words.
    Sixteen(u16),
    /// 32-bit arithmetic sum of the 32-bit long words (Figure 11-2).
    ThirtyTwo(u32),
}

impl DataChecksum {
    /// Number of trailer bytes the stored checksum occupies.
    #[must_use]
    pub const fn len_bytes(self) -> usize {
        match self {
            DataChecksum::None => 0,
            DataChecksum::Eight(_) => 1,
            DataChecksum::Sixteen(_) => 2,
            DataChecksum::ThirtyTwo(_) => 4,
        }
    }

    /// The checksum value widened to a `u64` (zero for [`DataChecksum::None`]).
    #[must_use]
    pub fn value(self) -> u64 {
        match self {
            DataChecksum::None => 0,
            DataChecksum::Eight(v) => u64::from(v),
            DataChecksum::Sixteen(v) => u64::from(v),
            DataChecksum::ThirtyTwo(v) => u64::from(v),
        }
    }
}

/// 8-bit arithmetic sum (mod 2^8) of every byte in `data`.
fn sum8(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
}

/// 16-bit arithmetic sum (mod 2^16) of `data` read as little-endian 16-bit
/// words. A trailing odd byte is zero-extended so arbitrary input never panics.
fn sum16(data: &[u8]) -> u16 {
    let mut sum: u16 = 0;
    for chunk in data.chunks(2) {
        let lo = u16::from(chunk[0]);
        let hi = chunk.get(1).map_or(0, |&b| u16::from(b) << 8);
        sum = sum.wrapping_add(lo | hi);
    }
    sum
}

/// 32-bit arithmetic sum (mod 2^32) of `data` read as little-endian 32-bit long
/// words. A trailing partial word is zero-extended so input never panics.
fn sum32(data: &[u8]) -> u32 {
    let mut sum: u32 = 0;
    for chunk in data.chunks(4) {
        let mut word: u32 = 0;
        for (i, &b) in chunk.iter().enumerate() {
            word |= u32::from(b) << (8 * i);
        }
        sum = sum.wrapping_add(word);
    }
    sum
}

/// Compute the data checksum of `body_with_filler` for the given `kind`.
///
/// `body_with_filler` must be exactly the bytes covered by the checksum:
/// channel-specific data, intra-packet headers, data, and any filler — but not
/// the header(s) or the checksum itself (§11.2.1.4).
#[must_use]
pub fn compute_data_checksum(body_with_filler: &[u8], kind: ChecksumType) -> DataChecksum {
    match kind {
        ChecksumType::None => DataChecksum::None,
        ChecksumType::Eight => DataChecksum::Eight(sum8(body_with_filler)),
        ChecksumType::Sixteen => DataChecksum::Sixteen(sum16(body_with_filler)),
        ChecksumType::ThirtyTwo => DataChecksum::ThirtyTwo(sum32(body_with_filler)),
    }
}

/// Read the stored data checksum of width `kind` from the start of `trailer`.
///
/// `trailer` must begin at the stored checksum bytes. Returns
/// [`Irig106Error::Truncated`] if fewer than the required bytes are present.
pub fn read_data_checksum(trailer: &[u8], kind: ChecksumType) -> Result<DataChecksum> {
    let need = kind.len_bytes();
    let slice = trailer.get(0..need).ok_or(Irig106Error::Truncated {
        context: "data checksum",
        needed: need,
        available: trailer.len(),
    })?;
    Ok(match kind {
        ChecksumType::None => DataChecksum::None,
        ChecksumType::Eight => DataChecksum::Eight(slice[0]),
        ChecksumType::Sixteen => DataChecksum::Sixteen(u16::from_le_bytes([slice[0], slice[1]])),
        ChecksumType::ThirtyTwo => {
            DataChecksum::ThirtyTwo(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
        }
    })
}

/// Verify a packet's data checksum.
///
/// `body_with_filler` is the checksum-covered region (body + filler) and
/// `stored_trailer` begins at the stored checksum bytes. Returns
/// [`Irig106Error::BadChecksum`] on mismatch or [`Irig106Error::Truncated`] if
/// the stored checksum bytes are missing.
pub fn verify_data_checksum(
    body_with_filler: &[u8],
    stored_trailer: &[u8],
    kind: ChecksumType,
) -> Result<()> {
    if kind == ChecksumType::None {
        return Ok(());
    }
    let computed = compute_data_checksum(body_with_filler, kind);
    let stored = read_data_checksum(stored_trailer, kind)?;
    if computed.value() != stored.value() {
        return Err(Irig106Error::BadChecksum {
            kind: ChecksumKind::Data,
            computed: computed.value(),
            stored: stored.value(),
        });
    }
    Ok(())
}
