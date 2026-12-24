//! Bounds-safe little-endian primitives shared across the crate.
//!
//! Chapter 11 is little-endian throughout (§11.2.1). Every accessor returns a
//! [`Result`] keyed to [`Irig106Error::Truncated`] so callers never index out
//! of bounds on malformed input.

use crate::error::{Irig106Error, Result};

/// Read a little-endian `u16` at `offset`, or [`Irig106Error::Truncated`].
pub(crate) fn le_u16(buf: &[u8], offset: usize, context: &'static str) -> Result<u16> {
    let end = offset.checked_add(2).ok_or(Irig106Error::Truncated {
        context,
        needed: 2,
        available: 0,
    })?;
    let slice = buf.get(offset..end).ok_or(Irig106Error::Truncated {
        context,
        needed: 2,
        available: buf.len().saturating_sub(offset),
    })?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

/// Read a little-endian `u32` at `offset`, or [`Irig106Error::Truncated`].
pub(crate) fn le_u32(buf: &[u8], offset: usize, context: &'static str) -> Result<u32> {
    let end = offset.checked_add(4).ok_or(Irig106Error::Truncated {
        context,
        needed: 4,
        available: 0,
    })?;
    let slice = buf.get(offset..end).ok_or(Irig106Error::Truncated {
        context,
        needed: 4,
        available: buf.len().saturating_sub(offset),
    })?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Read a 48-bit little-endian value at `offset` into a `u64`.
///
/// Used for the 6-byte relative time counter (§11.2.1.1i).
pub(crate) fn le_u48(buf: &[u8], offset: usize, context: &'static str) -> Result<u64> {
    let end = offset.checked_add(6).ok_or(Irig106Error::Truncated {
        context,
        needed: 6,
        available: 0,
    })?;
    let slice = buf.get(offset..end).ok_or(Irig106Error::Truncated {
        context,
        needed: 6,
        available: buf.len().saturating_sub(offset),
    })?;
    Ok(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], 0, 0,
    ]))
}

/// Read a little-endian `u64` at `offset`, or [`Irig106Error::Truncated`].
pub(crate) fn le_u64(buf: &[u8], offset: usize, context: &'static str) -> Result<u64> {
    let end = offset.checked_add(8).ok_or(Irig106Error::Truncated {
        context,
        needed: 8,
        available: 0,
    })?;
    let slice = buf.get(offset..end).ok_or(Irig106Error::Truncated {
        context,
        needed: 8,
        available: buf.len().saturating_sub(offset),
    })?;
    Ok(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}
