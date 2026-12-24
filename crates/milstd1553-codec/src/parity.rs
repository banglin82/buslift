//! Odd parity computation and checking. MIL-STD-1553C §4.3.3.5.1.6.
//!
//! The last bit of every word provides parity over the preceding 16
//! information bits, and **odd** parity is used: the total number of logic
//! ones across the 16 information bits plus the parity bit must be odd.

/// Compute the odd-parity bit for a 16-bit information field (§4.3.3.5.1.6).
///
/// Returns the parity bit value that makes the total count of ones odd.
#[must_use]
pub const fn odd_parity_bit(info: u16) -> bool {
    // If the info field already has an odd number of ones, parity is 0;
    // otherwise parity is 1 to reach an odd total.
    info.count_ones().is_multiple_of(2)
}

/// Check that `info` plus `parity` satisfies odd parity (§4.3.3.5.1.6).
#[must_use]
pub const fn check_odd_parity(info: u16, parity: bool) -> bool {
    (info.count_ones() + parity as u32) % 2 == 1
}
